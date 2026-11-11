//! In-kernel root filesystem: a cpio-newc initramfs unpacked into a
//! zero-copy, writable RAM filesystem.
//!
//! The bootloader loads `\EFI\MINIX\initramfs.cpio` into memory and hands
//! its address/size through `BootInfo.initrd_*`. This module parses the
//! newc archive and builds a flat node table:
//!
//! * Regular-file contents that live inside the initrd are referenced in
//!   place (no copy); the first write converts them to an owned buffer.
//! * Directories, `mkdir`, file create/append allocate heap nodes.
//!
//! This is the root filesystem for user mode: `open/read/write/getdents/
//! mkdir/unlink/chdir` all resolve through `lookup`.



use alloc::string::{String, ToString};
use alloc::vec::Vec;
use spin::Mutex;

/// One filesystem node (file or directory).
pub struct FsNode {
    /// Full path, normalized, no leading slash (e.g. `sbin/init`).
    pub path: String,
    pub is_dir: bool,
    /// Owning user id (0 = root).
    pub uid: u32,
    /// Owning group id (0 = root).
    pub gid: u32,
    /// Permission bits (uapi format: 0o644, 0o755, ...). Directories
    /// default to 0o755, files to 0o644; cpio entries carry their mode.
    pub mode: u32,
    pub data: NodeData,
}

/// File payload: a zero-copy reference into the initrd, or an owned buffer.
pub enum NodeData {
    /// Immutable bytes inside the initrd region (identity mapped).
    Initrd { ptr: u64, len: usize },
    /// Owned (writable) contents.
    Owned(Vec<u8>),
}

impl NodeData {
    pub fn len(&self) -> usize {
        match self {
            NodeData::Initrd { len, .. } => *len,
            NodeData::Owned(v) => v.len(),
        }
    }

    fn as_slice(&self) -> &[u8] {
        match self {
            NodeData::Initrd { ptr, len } => unsafe {
                core::slice::from_raw_parts(*ptr as *const u8, *len)
            },
            NodeData::Owned(v) => v,
        }
    }

    fn make_writable(&mut self) {
        if let NodeData::Initrd { ptr, len } = self {
            let bytes = unsafe { core::slice::from_raw_parts(*ptr as *const u8, *len) };
            *self = NodeData::Owned(bytes.to_vec());
        }
    }

    fn as_mut_slice(&mut self) -> &mut Vec<u8> {
        self.make_writable();
        match self {
            NodeData::Owned(v) => v,
            _ => unreachable!("make_writable converted"),
        }
    }
}

static ROOT: Mutex<Vec<FsNode>> = Mutex::new(Vec::new());
/// Physical address of the initrd (for bounds checks).
static INITRD_START: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
static INITRD_END: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// Normalize `path`: strip leading `/`/`./`, collapse `//` and resolve `.`.
pub fn normalize_path(path: &str) -> String {
    normalize(path)
}

fn normalize(path: &str) -> String {
    let mut out = String::new();
    let mut trailing = false;
    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                // Best-effort: pop last component.
                if let Some(pos) = out.rfind('/') {
                    out.truncate(pos);
                } else {
                    out.clear();
                }
            }
            s => {
                if trailing {
                    out.push('/');
                }
                out.push_str(s);
                trailing = true;
            }
        }
    }
    out
}

/// Parse a cpio-newc archive at `addr` (len bytes) into the root fs.
pub fn init_from_initrd(addr: u64, len: usize) -> Result<usize, ()> {
    INITRD_START.store(addr, core::sync::atomic::Ordering::Relaxed);
    INITRD_END.store(addr + len as u64, core::sync::atomic::Ordering::Relaxed);

    let data = unsafe { core::slice::from_raw_parts(addr as *const u8, len) };
    let mut count = 0usize;
    let mut pos = 0usize;

    {
        let mut root = ROOT.lock();
        // Implicit root directory.
        root.push(FsNode {
            path: String::new(),
            is_dir: true,
            uid: 0,
            gid: 0,
            mode: 0o755,
            data: NodeData::Owned(Vec::new()),
        });

        while pos + 110 <= data.len() {
            let hdr = &data[pos..pos + 110];
            if &hdr[0..6] != b"070701" && &hdr[0..6] != b"070702" {
                break;
            }
            let field = |i: usize| -> usize {
                usize::from_str_radix(core::str::from_utf8(&hdr[6 + i * 8..6 + (i + 1) * 8]).unwrap_or("0"), 16).unwrap_or(0)
            };
            let mode = field(1);
            let uid = field(2);
            let gid = field(3);
            let filesize = field(6);
            let namesize = field(11);

            let name_end = pos + 110 + namesize;
            if name_end > data.len() {
                break;
            }
            let name = core::str::from_utf8(&data[pos + 110..name_end - 1]).unwrap_or("");
            // 4-byte alignment after the header+name.
            let mut data_off = name_end;
            data_off = (data_off + 3) & !3;

            if name == "TRAILER!!!" {
                break;
            }

            // Skip non-regular, non-directory entries (symlinks, devices).
            let ftype = mode & 0o170000;
            if ftype == 0o040000 || ftype == 0o100000 {
                let norm = normalize(name);
                let is_dir = ftype == 0o040000;
                if !root.iter().any(|n| n.path == norm) {
                    let node_data = if is_dir {
                        NodeData::Owned(Vec::new())
                    } else if data_off + filesize <= data.len() {
                        NodeData::Initrd {
                            ptr: addr + data_off as u64,
                            len: filesize,
                        }
                    } else {
                        NodeData::Owned(Vec::new())
                    };
                    // Permission bits from the cpio header; fall back to
                    // the uapi defaults when the archive carries none.
                    let perm = (mode & 0o777) as u32;
                    let node_mode = if perm != 0 {
                        perm
                    } else if is_dir {
                        0o755
                    } else {
                        0o644
                    };
                    root.push(FsNode {
                        path: norm,
                        is_dir,
                        uid: uid as u32,
                        gid: gid as u32,
                        mode: node_mode,
                        data: node_data,
                    });
                    count += 1;
                }
            }

            // Advance past the file data (4-byte aligned).
            pos = (data_off + filesize + 3) & !3;
        }
    }

    // Ensure essential account files exist with default users:
    //   root   / root    (uid 0, super-user)
    //   zhang  / zhang    (uid 1000, standard administrator)
    {
        let mut root = ROOT.lock();
        let has_passwd = root.iter().any(|n| n.path == "etc/passwd");
        let has_shadow = root.iter().any(|n| n.path == "etc/shadow");
        if !has_passwd {
            root.push(FsNode {
                path: "etc/passwd".into(),
                is_dir: false,
                uid: 0,
                gid: 0,
                mode: 0o644,
                data: NodeData::Owned(
                    b"root:x:0:0:root:/root:/sbin/ush\nzhang:x:1000:1000:zhang:/home/zhang:/sbin/ush\n"
                        .to_vec(),
                ),
            });
        }
        if !has_shadow {
            root.push(FsNode {
                path: "etc/shadow".into(),
                is_dir: false,
                uid: 0,
                gid: 0,
                mode: 0o600,
                data: NodeData::Owned(
                    b"root:root:0:0:99999:7:::\nzhang:zhang:1000:1000:99999:7:::\n"
                        .to_vec(),
                ),
            });
        }
        if !root.iter().any(|n| n.path == "root") {
            root.push(FsNode {
                path: "root".into(),
                is_dir: true,
                uid: 0,
                gid: 0,
                mode: 0o750,
                data: NodeData::Owned(Vec::new()),
            });
        }
        if !root.iter().any(|n| n.path == "home") {
            root.push(FsNode {
                path: "home".into(),
                is_dir: true,
                uid: 0,
                gid: 0,
                mode: 0o755,
                data: NodeData::Owned(Vec::new()),
            });
        }
        if !root.iter().any(|n| n.path == "home/zhang") {
            root.push(FsNode {
                path: "home/zhang".into(),
                is_dir: true,
                uid: 1000,
                gid: 1000,
                mode: 0o750,
                data: NodeData::Owned(Vec::new()),
            });
        }
    }

    Ok(count)
}

/// Look up a node index by path. Returns the index into the node table.
pub fn lookup(path: &str) -> Option<usize> {
    let norm = normalize(path);
    let root = ROOT.lock();
    root.iter().position(|n| n.path == norm)
}

/// Whether `path` names a directory.
pub fn is_dir(path: &str) -> bool {
    lookup(path).map(|i| ROOT.lock()[i].is_dir).unwrap_or(false)
}

/// Read up to `buf.len()` bytes from `path` at `offset`.
/// Returns the number of bytes read.
pub fn read(path: &str, offset: u64, buf: &mut [u8]) -> usize {
    let idx = match lookup(path) {
        Some(i) => i,
        None => return 0,
    };
    let root = ROOT.lock();
    let node = &root[idx];
    if node.is_dir {
        return 0;
    }
    let data = node.data.as_slice();
    let off = offset as usize;
    if off >= data.len() {
        return 0;
    }
    let end = (off + buf.len()).min(data.len());
    buf[..end - off].copy_from_slice(&data[off..end]);
    end - off
}

/// File size by path.
pub fn file_size(path: &str) -> Option<u64> {
    let idx = lookup(path)?;
    let root = ROOT.lock();
    let node = &root[idx];
    if node.is_dir {
        None
    } else {
        Some(node.data.len() as u64)
    }
}

/// Read the whole file into `out`. Returns false if missing.
pub fn read_all(path: &str, out: &mut Vec<u8>) -> bool {
    let idx = match lookup(path) {
        Some(i) => i,
        None => return false,
    };
    let root = ROOT.lock();
    if root[idx].is_dir {
        return false;
    }
    out.extend_from_slice(root[idx].data.as_slice());
    true
}

/// Write `bytes` at `offset` into an existing file (creating it if needed).
/// Returns bytes written.
pub fn write(path: &str, offset: u64, bytes: &[u8]) -> usize {
    let norm = normalize(path);
    {
        let mut root = ROOT.lock();
        if let Some(idx) = root.iter().position(|n| n.path == norm) {
            if root[idx].is_dir {
                return 0;
            }
            let data = root[idx].data.as_mut_slice();
            let off = offset as usize;
            if off + bytes.len() > data.len() {
                data.resize(off + bytes.len(), 0);
            }
            data[off..off + bytes.len()].copy_from_slice(bytes);
            return bytes.len();
        }
        // Create the file (and any missing parent directories).
        let mut parent = String::new();
        if let Some(pos) = norm.rfind('/') {
            parent = norm[..pos].to_string();
        }
        if !parent.is_empty() && !root.iter().any(|n| n.path == parent) {
            mkdir_internal(&mut root, &parent);
        }
        let mut v = alloc::vec![0u8; offset as usize + bytes.len()];
        let off = offset as usize;
        v[off..off + bytes.len()].copy_from_slice(bytes);
        root.push(FsNode {
            path: norm.clone(),
            is_dir: false,
            uid: 0,
            gid: 0,
            mode: 0o644,
            data: NodeData::Owned(v),
        });
        return bytes.len();
    }
}

/// Create a directory (and parents). Returns false if it exists.
pub fn mkdir(path: &str) -> bool {
    let norm = normalize(path);
    let mut root = ROOT.lock();
    if root.iter().any(|n| n.path == norm) {
        return false;
    }
    mkdir_internal(&mut root, &norm);
    true
}

fn mkdir_internal(root: &mut Vec<FsNode>, norm: &str) {
    // Create parents first.
    if let Some(pos) = norm.rfind('/') {
        let parent = &norm[..pos];
        if !parent.is_empty() && !root.iter().any(|n| n.path == parent) {
            mkdir_internal(root, parent);
        }
    }
    root.push(FsNode {
        path: norm.to_string(),
        is_dir: true,
        uid: 0,
        gid: 0,
        mode: 0o755,
        data: NodeData::Owned(Vec::new()),
    });
}

/// Truncate or extend a file to `len` bytes.
pub fn truncate(path: &str, len: u64) -> bool {
    let norm = normalize(path);
    let mut root = ROOT.lock();
    if let Some(idx) = root.iter().position(|n| n.path == norm) {
        if root[idx].is_dir {
            return false;
        }
        root[idx].data.as_mut_slice(); // ensure owned? need resize
        // Replace with resized owned data
        let mut data = root[idx].data.as_slice().to_vec();
        data.resize(len as usize, 0);
        root[idx].data = NodeData::Owned(data);
        return true;
    }
    false
}

/// Unlink a file (or remove an empty directory).
pub fn unlink(path: &str) -> bool {
    let norm = normalize(path);
    let mut root = ROOT.lock();
    let idx = match root.iter().position(|n| n.path == norm) {
        Some(i) => i,
        None => return false,
    };
    if root[idx].is_dir {
        // Refuse if it still has children.
        let prefix = alloc::format!("{}/", norm);
        if root.iter().any(|n| n.path.starts_with(&prefix)) {
            return false;
        }
    }
    root.remove(idx);
    true
}

/// List the children of a directory: returns (name, is_dir, size) triples
/// for entries whose parent directory is `dir` ("" = root).
pub fn readdir(dir: &str, out: &mut alloc::vec::Vec<(String, bool, u64)>) {
    let norm = normalize(dir);
    let root = ROOT.lock();
    let prefix = if norm.is_empty() {
        String::new()
    } else {
        alloc::format!("{}/", norm)
    };
    for node in root.iter() {
        if node.path == norm {
            continue;
        }
        if !node.path.starts_with(&prefix) {
            continue;
        }
        let rest = &node.path[prefix.len()..];
        // Only direct children.
        if rest.contains('/') {
            continue;
        }
        let size = if node.is_dir { 0 } else { node.data.len() as u64 };
        out.push((rest.to_string(), node.is_dir, size));
    }
}

/// Snapshot of fs stats for the console.
pub fn stats() -> (usize, usize) {
    let root = ROOT.lock();
    let files = root.iter().filter(|n| !n.is_dir).count();
    (root.len(), files)
}

// ─── stat / chmod / rename / link ────────────────────────────────────────────

/// File metadata: (is_dir, size, uid, gid, mode).
#[derive(Clone, Copy)]
pub struct StatInfo {
    pub is_dir: bool,
    pub size: u64,
    pub uid: u32,
    pub gid: u32,
    pub mode: u32,
}

/// stat(2): metadata for `path`. Returns None when missing.
pub fn stat(path: &str) -> Option<StatInfo> {
    let idx = lookup(path)?;
    let root = ROOT.lock();
    let node = &root[idx];
    Some(StatInfo {
        is_dir: node.is_dir,
        size: if node.is_dir { 0 } else { node.data.len() as u64 },
        uid: node.uid,
        gid: node.gid,
        mode: node.mode,
    })
}

/// chmod(2): set permission bits. Returns false when missing.
pub fn chmod(path: &str, mode: u32) -> bool {
    let idx = match lookup(path) {
        Some(i) => i,
        None => return false,
    };
    ROOT.lock()[idx].mode = mode & 0o7777;
    true
}

/// chown(2): set owner user/group id. Returns false when missing.
pub fn chown(path: &str, uid: u32, gid: u32) -> bool {
    let idx = match lookup(path) {
        Some(i) => i,
        None => return false,
    };
    let mut root = ROOT.lock();
    root[idx].uid = uid;
    root[idx].gid = gid;
    true
}

/// rename(2): move a node and repath every entry under it. Returns false
/// when the source is missing or the destination exists.
pub fn rename(old: &str, new: &str) -> bool {
    let oldn = normalize(old);
    let newn = normalize(new);
    if oldn.is_empty() || newn.is_empty() {
        return false;
    }
    let mut root = ROOT.lock();
    if !root.iter().any(|n| n.path == oldn) {
        return false;
    }
    if root.iter().any(|n| n.path == newn) {
        return false;
    }
    // Prefix match "old" exactly or "old/..." so children move too.
    let old_prefix = alloc::format!("{}/", oldn);
    let renamed: Vec<String> = root
        .iter()
        .filter(|n| n.path == oldn || n.path.starts_with(&old_prefix))
        .map(|n| n.path.clone())
        .collect();
    for old_path in renamed {
        let suffix = &old_path[oldn.len()..]; // "" or "/child/..."
        let new_path = alloc::format!("{}{}", newn, suffix);
        if let Some(idx) = root.iter().position(|n| n.path == old_path) {
            root[idx].path = new_path;
        }
    }
    true
}

/// link(2): create `new` as a copy of `old`'s contents (the flat RAM fs
/// has no inode table, so hard links materialise as copies). Directories
/// are refused.
pub fn link(old: &str, new: &str) -> bool {
    let oldn = normalize(old);
    let newn = normalize(new);
    if oldn.is_empty() || newn.is_empty() {
        return false;
    }
    let mut root = ROOT.lock();
    let src = match root.iter().position(|n| n.path == oldn) {
        Some(i) => i,
        None => return false,
    };
    if root[src].is_dir {
        return false;
    }
    if root.iter().any(|n| n.path == newn) {
        return false;
    }
    let bytes = root[src].data.as_slice().to_vec();
    let mode = root[src].mode;
    let uid = root[src].uid;
    let gid = root[src].gid;
    root.push(FsNode {
        path: newn,
        is_dir: false,
        uid,
        gid,
        mode,
        data: NodeData::Owned(bytes),
    });
    true
}
