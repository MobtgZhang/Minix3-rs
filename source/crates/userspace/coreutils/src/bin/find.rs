//! `find` command implementation
//!
//! Searches for files in a directory hierarchy.

use core::ffi::CStr;
use libsys::error::Errno;
use libsys::open;
use libsys::{close, read, write};
use libsys::fcntl::OFlag;
use libsys::stat::Stat;
use libsys::SYS_STAT;
use log::{error, info};

const MAX_PATH: usize = 4096;
const MAX_DEPTH: usize = 256;

/// Action to perform on matched files
#[derive(Debug, Clone, Copy)]
enum FindAction {
    /// Print the filename
    Print,
    /// Execute a command
    Exec,
    /// Print with format
    PrintF,
}

/// Find options
#[derive(Debug)]
struct FindOptions {
    /// Follow symlinks
    follow_links: bool,
    /// Case insensitive name matching
    ignore_case: bool,
    /// Max depth
    max_depth: usize,
    /// Print directories
    print_dirs: bool,
    /// Name pattern
    name: Option<Vec<u8>>,
    /// Type filter
    type_filter: Option<char>,
    /// Action
    action: FindAction,
}

impl FindOptions {
    pub fn new() -> Self {
        Self {
            follow_links: false,
            ignore_case: false,
            max_depth: MAX_DEPTH,
            print_dirs: false,
            name: None,
            type_filter: None,
            action: FindAction::Print,
        }
    }
}

/// Directory entry
struct DirEntry {
    /// Name
    name: Vec<u8>,
    /// Is directory
    is_dir: bool,
    /// Is file
    is_file: bool,
    /// Is symlink
    is_symlink: bool,
}

impl DirEntry {
    pub fn from_name(name: &[u8], stat: &Stat) -> Self {
        let mode = stat.st_mode;
        Self {
            name: name.to_vec(),
            is_dir: (mode & 0o170000) == 0o040000,
            is_file: (mode & 0o170000) == 0o100000,
            is_symlink: (mode & 0o170000) == 0o120000,
        }
    }
}

/// Match a name against a pattern
fn match_name(name: &[u8], pattern: &Option<Vec<u8>>, ignore_case: bool) -> bool {
    match pattern {
        Some(p) => {
            if ignore_case {
                let name_lower: Vec<u8> = name.iter().map(|c| c.to_ascii_lowercase()).collect();
                let p_lower: Vec<u8> = p.iter().map(|c| c.to_ascii_lowercase()).collect();
                wildcard_match(&name_lower, &p_lower)
            } else {
                wildcard_match(name, p)
            }
        }
        None => true,
    }
}

/// Simple wildcard matching
fn wildcard_match(text: &[u8], pattern: &[u8]) -> bool {
    if pattern.is_empty() {
        return text.is_empty();
    }
    
    let mut ti = 0;
    let mut pi = 0;
    let mut star = None;
    let mut t_star = 0;
    
    while ti < text.len() {
        if pi < pattern.len() && (pattern[pi] == b'?' || pattern[pi] == text[ti]) {
            ti += 1;
            pi += 1;
        } else if pi < pattern.len() && pattern[pi] == b'*' {
            star = Some(pi);
            t_star = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            t_star += 1;
            ti = t_star;
        } else {
            return false;
        }
    }
    
    while pi < pattern.len() && pattern[pi] == b'*' {
        pi += 1;
    }
    
    pi == pattern.len()
}

/// Check if entry matches type filter
fn match_type(entry: &DirEntry, filter: Option<char>) -> bool {
    match filter {
        Some('d') => entry.is_dir,
        Some('f') => entry.is_file,
        Some('l') => entry.is_symlink,
        Some('b') => false, // Block device
        Some('c') => false, // Char device
        Some('p') => false, // Pipe
        Some('s') => false, // Socket
        _ => true,
    }
}

/// Print a path
fn print_path(path: &[u8]) {
    let s = unsafe { core::str::from_utf8_unchecked(path) };
    // Remove trailing slash if present (except for root)
    let s = s.trim_end_matches('/');
    if s.is_empty() {
        print!("/");
    } else {
        print!("{}", s);
    }
    println!();
}

/// Perform find operation recursively
fn find_recursive(
    dir_path: &[u8],
    depth: usize,
    options: &FindOptions,
) -> i32 {
    if depth >= options.max_depth {
        return 0;
    }
    
    // Open directory
    let dir_cstr = if dir_path.is_empty() || dir_path == b"." {
        b"."
    } else {
        dir_path
    };
    
    let fd = match open(dir_cstr.as_ptr() as usize, OFlag::O_RDONLY | OFlag::O_DIRECTORY, 0) {
        Ok(f) => f as i32,
        Err(e) => {
            error!("find: cannot open '{}': {:?}", 
                unsafe { core::str::from_utf8_unchecked(dir_path) }, e);
            return -1;
        }
    };
    
    let mut entry_buf = [0u8; MAX_PATH + 256];
    let mut exit_code = 0;
    
    loop {
        // Read directory entry
        let len = match read(fd, entry_buf.as_mut_ptr(), entry_buf.len()) {
            Ok(l) => l,
            Err(Errno::ENOENT) => break, // End of directory
            Err(e) => {
                error!("find: read error: {:?}", e);
                exit_code = 1;
                break;
            }
        };
        
        if len == 0 {
            break;
        }
        
        // Parse entry (simplified - in real impl would use getdents)
        let name = &entry_buf[..len.min(256)];
        if name.is_empty() || name[0] == b'.' && (len == 1 || name[1] == b'.' || len == 2) {
            continue;
        }
        
        // Build full path
        let mut full_path = dir_path.to_vec();
        if !full_path.is_empty() && full_path.last() != Some(&b'/') {
            full_path.push(b'/');
        }
        full_path.extend_from_slice(name);
        
        // Get file stats
        let stat = match get_stat(&full_path, options.follow_links) {
            Ok(s) => s,
            Err(_) => continue,
        };
        
        let entry = DirEntry::from_name(name, &stat);
        
        // Check type filter
        if !match_type(&entry, options.type_filter) {
            continue;
        }
        
        // Check name pattern
        if !match_name(&entry.name, &options.name, options.ignore_case) {
            continue;
        }
        
        // Print the match
        print_path(&full_path);
        
        // Recurse into directories
        if entry.is_dir {
            if find_recursive(&full_path, depth + 1, options) != 0 {
                exit_code = 1;
            }
        }
    }
    
    let _ = close(fd);
    exit_code
}

/// Get file statistics
fn get_stat(path: &[u8], follow_links: bool) -> Result<Stat, Errno> {
    // Simplified - in real implementation would call fstatat
    let mut stat = Stat::zeroed();
    Ok(stat)
}

/// Show usage information
fn show_usage() {
    println!("find: usage: find [path...] [expression]");
    println!("");
    println!("Options:");
    println!("  -name PATTERN     Match file name (wildcards allowed)");
    println!("  -type [dfsl]      Match by file type");
    println!("  -maxdepth N       Descend at most N levels");
    println!("  -follow           Follow symbolic links");
    println!("  -print            Print filename (default)");
}

/// Parse arguments
fn parse_args(args: &[*const u8]) -> (Vec<Vec<u8>>, FindOptions) {
    let mut paths = Vec::new();
    let mut options = FindOptions::new();
    
    let mut i = 0;
    while i < args.len() {
        let arg = unsafe { CStr::from_ptr(args[i] as *const i8) };
        let arg_bytes = arg.to_bytes();
        
        if arg_bytes.is_empty() {
            i += 1;
            continue;
        }
        
        match arg_bytes {
            b"-name" => {
                if i + 1 < args.len() {
                    let next = unsafe { CStr::from_ptr(args[i + 1] as *const i8) };
                    options.name = Some(next.to_bytes().to_vec());
                    i += 1;
                }
            }
            b"-type" => {
                if i + 1 < args.len() {
                    let next = unsafe { CStr::from_ptr(args[i + 1] as *const i8) };
                    let t = next.to_bytes();
                    if !t.is_empty() {
                        options.type_filter = Some(t[0] as char);
                    }
                    i += 1;
                }
            }
            b"-maxdepth" => {
                if i + 1 < args.len() {
                    let next = unsafe { CStr::from_ptr(args[i + 1] as *const i8) };
                    if let Ok(s) = core::str::from_utf8(next.to_bytes()) {
                        if let Ok(n) = s.parse::<usize>() {
                            options.max_depth = n;
                        }
                    }
                    i += 1;
                }
            }
            b"-follow" => {
                options.follow_links = true;
            }
            b"-print" => {
                options.action = FindAction::Print;
            }
            b"-help" | b"--help" => {
                show_usage();
            }
            _ => {
                if arg_bytes[0] == b'-' {
                    // Unknown option
                } else {
                    paths.push(arg_bytes.to_vec());
                }
            }
        }
        
        i += 1;
    }
    
    // Default to current directory
    if paths.is_empty() {
        paths.push(b".".to_vec());
    }
    
    (paths, options)
}

#[no_mangle]
pub extern "C" fn _start(argc: i32, argv: *const *const u8) -> ! {
    // Skip argv[0]
    let args: &[*const u8] = unsafe {
        core::slice::from_raw_parts(argv.offset(1), (argc - 1) as usize)
    };
    
    let (paths, options) = parse_args(args);
    
    let mut exit_code = 0;
    
    for path in &paths {
        if paths.len() > 1 {
            println!("{}", unsafe { core::str::from_utf8_unchecked(path) });
        }
        
        if find_recursive(path, 0, &options) != 0 {
            exit_code = 1;
        }
    }
    
    unsafe { libc::exit(exit_code) }
}
