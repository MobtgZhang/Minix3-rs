//! Process virtual address space management.
//!
//! This module provides complete virtual memory management for user processes,
//! including:
//! - Address space allocation and management
//! - AVL tree-based memory region tracking (for efficient mmap/munmap)
//! - Page table manipulation for user processes
//! - Stack and heap management
//! - COW fork support



use alloc::boxed::Box;
use alloc::vec::Vec;

/// Maximum number of memory regions per process
pub const MAX_REGIONS: usize = 64;

/// Page size constant
pub const PAGE_SIZE: usize = 4096;

/// Memory region types
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegionType {
    Anonymous,
    FileBacked,
    Shared,
    Stack,
    Code,
    Data,
    Bss,
    Heap,
}

/// Extended memory region flags
#[derive(Debug, Clone, Copy, Default)]
pub struct RegionFlags {
    pub readable: bool,
    pub writable: bool,
    pub executable: bool,
    pub shared: bool,
    pub private: bool,
    pub cow: bool,
    pub fixed: bool,
    pub anonymous: bool,
}

impl RegionFlags {
    pub fn new(prot: u32) -> Self {
        Self {
            readable: (prot & 0x1) != 0,
            writable: (prot & 0x2) != 0,
            executable: (prot & 0x4) != 0,
            shared: false,
            private: true,
            cow: true,
            fixed: false,
            anonymous: true,
        }
    }

    pub fn from_mmap(prot: u32, flags: i32) -> Self {
        Self {
            readable: (prot & 0x1) != 0,
            writable: (prot & 0x2) != 0,
            executable: (prot & 0x4) != 0,
            shared: (flags & 0x10) != 0,
            private: (flags & 0x2) != 0 || (flags & 0x20) != 0,
            cow: (flags & 0x2) != 0 || (flags & 0x20) != 0,
            fixed: (flags & 0x10) != 0,
            anonymous: (flags & 0x20) != 0,
        }
    }

    pub fn to_prot(&self) -> u32 {
        let mut prot = 0u32;
        if self.readable { prot |= 0x1; }
        if self.writable { prot |= 0x2; }
        if self.executable { prot |= 0x4; }
        prot
    }

    pub fn is_writable(&self) -> bool {
        self.writable && self.private
    }
}

/// A memory region in the process address space
#[derive(Debug, Clone)]
pub struct MemoryRegion {
    pub base: usize,
    pub size: usize,
    pub region_type: RegionType,
    pub flags: RegionFlags,
    pub fd: i32,
    pub offset: u64,
    pub refcount: u32,
    pub id: i32,
}

impl MemoryRegion {
    pub fn end(&self) -> usize {
        self.base.saturating_add(self.size)
    }

    pub fn contains(&self, addr: usize) -> bool {
        addr >= self.base && addr < self.end()
    }

    pub fn overlaps(&self, start: usize, end: usize) -> bool {
        self.base < end && self.end() > start
    }
}

/// AVL tree node for region management
#[derive(Debug, Clone)]
struct AvlNode {
    region: MemoryRegion,
    height: isize,
    left: Option<Box<AvlNode>>,
    right: Option<Box<AvlNode>>,
}

impl AvlNode {
    fn new(region: MemoryRegion) -> Box<Self> {
        Box::new(Self {
            region,
            height: 1,
            left: None,
            right: None,
        })
    }
}

/// Virtual address space for a process
pub struct VmSpace {
    regions: [Option<MemoryRegion>; MAX_REGIONS],
    root: Option<Box<AvlNode>>,
    next_free: usize,
    pub brk: usize,
    pub initial_brk: usize,
    next_region_id: i32,
}

impl VmSpace {
    pub fn new() -> Self {
        Self {
            regions: [None, None, None, None, None, None, None, None,
                       None, None, None, None, None, None, None, None,
                       None, None, None, None, None, None, None, None,
                       None, None, None, None, None, None, None, None,
                       None, None, None, None, None, None, None, None,
                       None, None, None, None, None, None, None, None,
                       None, None, None, None, None, None, None, None,
                       None, None, None, None, None, None, None, None],
            root: None,
            next_free: 0,
            brk: 0,
            initial_brk: 0,
            next_region_id: 1,
        }
    }

    pub fn reset(&mut self) {
        for i in 0..MAX_REGIONS {
            self.regions[i] = None;
        }
        self.root = None;
        self.next_free = 0;
        self.brk = 0;
        self.initial_brk = 0;
        self.next_region_id = 1;
    }

    // ============================================================================
    // AVL Tree Operations
    // ============================================================================

    fn height(node: &Option<Box<AvlNode>>) -> isize {
        node.as_ref().map_or(0, |n| n.height)
    }

    fn update_height(node: &mut Box<AvlNode>) {
        node.height = 1 + Self::height(&node.left).max(Self::height(&node.right));
    }

    fn rotate_right(mut y: Box<AvlNode>) -> Box<AvlNode> {
        let mut x = y.left.take().unwrap();
        let t2 = x.right.take();

        x.right = Some(y);
        if let Some(ref mut y_node) = x.right {
            y_node.left = t2;
            Self::update_height(y_node);
        }
        Self::update_height(&mut x);

        x
    }

    fn rotate_left(mut x: Box<AvlNode>) -> Box<AvlNode> {
        let mut y = x.right.take().unwrap();
        let t2 = y.left.take();

        y.left = Some(x);
        if let Some(ref mut x_node) = y.left {
            x_node.right = t2;
            Self::update_height(x_node);
        }
        Self::update_height(&mut y);

        y
    }

    fn insert_avl(&mut self, region: MemoryRegion) -> Option<()> {
        let base = region.base;

        fn insert(node: &mut Option<Box<AvlNode>>, base: usize, region: MemoryRegion) -> Option<()> {
            if node.is_none() {
                *node = Some(AvlNode::new(region));
                return Some(());
            }

            let mut n = node.take().unwrap();

            if base < n.region.base {
                if insert(&mut n.left, base, region).is_none() {
                    *node = Some(n);
                    return None;
                }
            } else if base > n.region.base {
                if insert(&mut n.right, base, region).is_none() {
                    *node = Some(n);
                    return None;
                }
            } else {
                n.region = region;
            }

            VmSpace::update_height(&mut n);

            let balance = VmSpace::height(&n.left) - VmSpace::height(&n.right);

            if balance > 1 && base < n.left.as_ref().unwrap().region.base {
                *node = Some(VmSpace::rotate_right(n));
            } else if balance < -1 && base > n.right.as_ref().unwrap().region.base {
                *node = Some(VmSpace::rotate_left(n));
            } else if balance > 1 && base > n.left.as_ref().unwrap().region.base {
                n.left = Some(VmSpace::rotate_left(n.left.take().unwrap()));
                *node = Some(VmSpace::rotate_right(n));
            } else if balance < -1 && base < n.right.as_ref().unwrap().region.base {
                n.right = Some(VmSpace::rotate_right(n.right.take().unwrap()));
                *node = Some(VmSpace::rotate_left(n));
            } else {
                *node = Some(n);
            }

            Some(())
        }

        insert(&mut self.root, base, region)
    }

    fn find_avl(&self, addr: usize) -> Option<&MemoryRegion> {
        let mut current = &self.root;
        while let Some(ref node) = current {
            if addr < node.region.base {
                current = &node.left;
            } else if addr >= node.region.end() {
                current = &node.right;
            } else {
                return Some(&node.region);
            }
        }
        None
    }

    fn remove_avl(&mut self, base: usize) -> Option<MemoryRegion> {
        fn remove(node: &mut Option<Box<AvlNode>>, base: usize) -> Option<MemoryRegion> {
            if node.is_none() {
                return None;
            }

            let mut n = node.take().unwrap();
            let result: Option<MemoryRegion>;

            if base < n.region.base {
                result = remove(&mut n.left, base);
                VmSpace::update_height(&mut n);
            } else if base > n.region.base {
                result = remove(&mut n.right, base);
                VmSpace::update_height(&mut n);
            } else {
                result = Some(n.region.clone());

                if n.left.is_none() {
                    *node = n.right.take();
                } else if n.right.is_none() {
                    *node = n.left.take();
                } else {
                    fn min_node(node: &mut Option<Box<AvlNode>>) -> Box<AvlNode> {
                        if node.as_ref().unwrap().left.is_none() {
                            node.take().unwrap()
                        } else {
                            let mut n = node.as_mut().unwrap().left.take().unwrap();
                            let min = min_node(&mut n.left);
                            n.left = Some(min.clone());
                            VmSpace::update_height(&mut n);
                            n
                        }
                    }

                    let mut successor = min_node(&mut n.right);
                    successor.left = n.left.take();
                    successor.right = n.right.take();
                    VmSpace::update_height(&mut successor);
                    *node = Some(successor);
                    return result;
                }
            }

            if result.is_some() {
                // `n` was moved out of `node` above, so the rebalancing below
                // operates on it directly and it is stored back afterwards.
                let balance = VmSpace::height(&n.left) - VmSpace::height(&n.right);
                if balance > 1 {
                    if VmSpace::height(&n.left) >= VmSpace::height(&n.right) {
                        n = VmSpace::rotate_right(n);
                    } else {
                        let left = n.left.take().unwrap();
                        n.left = Some(VmSpace::rotate_left(left));
                        n = VmSpace::rotate_right(n);
                    }
                } else if balance < -1 {
                    if VmSpace::height(&n.right) >= VmSpace::height(&n.left) {
                        n = VmSpace::rotate_left(n);
                    } else {
                        let right = n.right.take().unwrap();
                        n.right = Some(VmSpace::rotate_right(right));
                        n = VmSpace::rotate_left(n);
                    }
                }
            }

            *node = Some(n);
            result
        }

        remove(&mut self.root, base)
    }

    // ============================================================================
    // Slot-based operations
    // ============================================================================

    fn find_free_slot(&self) -> Option<usize> {
        for i in 0..MAX_REGIONS {
            if self.regions[i].is_none() {
                return Some(i);
            }
        }
        None
    }

    pub fn find_region(&self, addr: usize) -> Option<&MemoryRegion> {
        if let Some(r) = self.find_avl(addr) {
            return Some(r);
        }
        for region in &self.regions {
            if let Some(r) = region {
                if addr >= r.base && addr < r.base + r.size {
                    return Some(r);
                }
            }
        }
        None
    }

    fn find_avl_mut(&mut self, addr: usize) -> Option<&mut MemoryRegion> {
        // SAFETY: `current` always points at a live `Option<Box<AvlNode>>`
        // owned by this tree, and only one mutable borrow of each node is
        // handed out at a time.
        let mut current: *mut Option<Box<AvlNode>> = &mut self.root;
        unsafe {
            while let Some(ref mut node) = *current {
                if addr < node.region.base {
                    current = &mut node.left;
                } else if addr >= node.region.end() {
                    current = &mut node.right;
                } else {
                    return Some(&mut node.region);
                }
            }
        }
        None
    }

    pub fn find_region_by_base(&self, base: usize) -> Option<&MemoryRegion> {
        if let Some(r) = self.find_avl(base) {
            return Some(r);
        }
        for region in &self.regions {
            if let Some(r) = region {
                if r.base == base {
                    return Some(r);
                }
            }
        }
        None
    }

    pub fn find_region_by_base_mut(&mut self, base: usize) -> Option<&mut MemoryRegion> {
        if self.find_avl(base).is_some() {
            return self.find_avl_mut(base);
        }
        for region in self.regions.iter_mut() {
            if let Some(r) = region {
                if r.base == base {
                    return Some(r);
                }
            }
        }
        None
    }

    pub fn add_region(&mut self, mut region: MemoryRegion) -> Option<usize> {
        if self.insert_avl(region.clone()).is_none() {
            return None;
        }
        let idx = self.find_free_slot()?;
        region.id = self.next_region_id;
        self.next_region_id += 1;
        self.regions[idx] = Some(region);
        Some(idx)
    }

    pub fn remove_region(&mut self, base: usize) -> bool {
        let _ = self.remove_avl(base);
        for i in 0..MAX_REGIONS {
            if let Some(ref r) = self.regions[i] {
                if r.base == base {
                    self.regions[i] = None;
                    return true;
                }
            }
        }
        true
    }

    pub fn unmap(&mut self, addr: usize, size: usize) -> bool {
        let end = addr.saturating_add(size);
        let mut to_remove: Vec<usize> = Vec::new();

        fn collect_overlapping(node: &Option<Box<AvlNode>>, start: usize, end: usize, results: &mut Vec<usize>) {
            if let Some(ref n) = node {
                if n.region.base < end && n.region.end() > start {
                    results.push(n.region.base);
                }
                if start <= n.region.base {
                    collect_overlapping(&n.left, start, end, results);
                }
                if end >= n.region.end() {
                    collect_overlapping(&n.right, start, end, results);
                }
            }
        }

        collect_overlapping(&self.root, addr, end, &mut to_remove);

        let mut removed = false;
        for base in to_remove {
            self.remove_region(base);
            removed = true;
        }
        removed
    }

    pub fn get_regions(&self) -> impl Iterator<Item = &MemoryRegion> {
        let mut results: Vec<&MemoryRegion> = Vec::new();

        fn inorder<'a>(node: &'a Option<Box<AvlNode>>, results: &mut Vec<&'a MemoryRegion>) {
            if let Some(ref n) = node {
                inorder(&n.left, results);
                results.push(&n.region);
                inorder(&n.right, results);
            }
        }

        inorder(&self.root, &mut results);
        for region in &self.regions {
            if let Some(r) = region {
                if !results.iter().any(|x| x.base == r.base) {
                    results.push(r);
                }
            }
        }
        results.into_iter()
    }

    /// Run `f` over every memory region tracked by this address space.
    ///
    /// A closure is used instead of an iterator because handing out several
    /// `&mut MemoryRegion` at once while holding `&mut self` cannot be
    /// expressed safely.
    pub fn for_each_region_mut<F>(&mut self, mut f: F)
    where
        F: FnMut(&mut MemoryRegion),
    {
        for index in 0..MAX_REGIONS {
            if let Some(region) = self.regions[index].as_mut() {
                f(region);
            }
        }
    }

    // ============================================================================
    // Memory mapping operations
    // ============================================================================

    pub fn mmap_fixed(&mut self, addr: usize, size: usize, prot: u32, region_type: RegionType) -> Option<usize> {
        let size = Self::align_up(size);
        let addr = addr & !0xFFF;

        if self.find_region(addr).is_some() {
            return None;
        }

        let flags = RegionFlags::from_mmap(prot, 0x10);

        let region = MemoryRegion {
            base: addr,
            size,
            region_type,
            flags,
            fd: -1,
            offset: 0,
            refcount: 1,
            id: 0,
        };

        self.add_region(region)?;
        Some(addr)
    }

    pub fn mmap_anon(&mut self, size: usize, prot: u32, flags: i32) -> Option<usize> {
        let size = Self::align_up(size);

        let base = if (flags & 0x10) != 0 {
            let addr = Self::get_user_base();
            if self.find_region(addr).is_some() {
                return None;
            }
            addr
        } else {
            self.find_free_gap(size)?
        };

        let region_flags = RegionFlags::from_mmap(prot, flags);

        let region = MemoryRegion {
            base,
            size,
            region_type: RegionType::Anonymous,
            flags: region_flags,
            fd: -1,
            offset: 0,
            refcount: 1,
            id: 0,
        };

        self.add_region(region)?;
        Some(base)
    }

    fn find_free_gap(&self, size: usize) -> Option<usize> {
        let mut current = Self::get_user_base();
        let top = Self::get_user_top();

        let mut sorted: Vec<&MemoryRegion> = self.get_regions().collect();
        sorted.sort_by_key(|r| r.base);

        for region in sorted {
            if region.region_type == RegionType::Stack {
                continue;
            }
            let gap_start = Self::align_up(current);
            let gap_end = region.base;
            if gap_end > gap_start && gap_end - gap_start >= size && gap_start + size <= top {
                return Some(gap_start);
            }
            current = Self::align_up(region.end());
        }

        let stack_base = Self::get_stack_base();
        if stack_base > current {
            let gap_start = Self::align_up(current);
            if stack_base - gap_start >= size && gap_start + size <= top {
                return Some(gap_start);
            }
        }
        None
    }

    pub fn mprotect(&mut self, addr: usize, size: usize, prot: u32) -> bool {
        let size = Self::align_up(size);
        let addr = addr & !0xFFF;
        let end = addr + size;

        self.for_each_region_mut(|region| {
            let region_end = region.base + region.size;
            if region.base < end && region_end > addr {
                region.flags = RegionFlags::from_mmap(prot, 0);
            }
        });
        true
    }

    pub fn merge_adjacent(&mut self) -> bool {
        let mut changed = true;
        while changed {
            changed = false;
            let regions: Vec<MemoryRegion> = self.get_regions().cloned().collect();

            for i in 0..regions.len() {
                for j in (i + 1)..regions.len() {
                    let r1 = &regions[i];
                    let r2 = &regions[j];
                    if r1.end() == r2.base
                        && r1.region_type == r2.region_type
                        && r1.flags.readable == r2.flags.readable
                        && r1.flags.writable == r2.flags.writable
                        && r1.fd == r2.fd
                    {
                        if let Some(mr1) = self.find_region_by_base_mut(r1.base) {
                            let new_size = mr1.size + r2.size;
                            mr1.size = new_size;
                            self.remove_region(r2.base);
                            changed = true;
                        }
                    }
                }
            }
        }
        true
    }

    pub fn copy_regions_from(&mut self, parent: &VmSpace) -> bool {
        self.reset();
        for region in parent.get_regions() {
            let mut new_flags = region.flags;
            new_flags.cow = true;
            new_flags.shared = false;

            let new_region = MemoryRegion {
                base: region.base,
                size: region.size,
                region_type: region.region_type,
                flags: new_flags,
                fd: region.fd,
                offset: region.offset,
                refcount: 1,
                id: 0,
            };

            if self.add_region(new_region).is_none() {
                return false;
            }
        }
        true
    }

    pub fn set_brk(&mut self, new_brk: usize) -> bool {
        let heap_base = self.find_heap_base();

        if new_brk < heap_base {
            return false;
        }

        let max_brk = Self::get_user_top() - 0x1000;
        if new_brk > max_brk {
            return false;
        }

        let mut found = false;
        for region in &mut self.regions {
            if let Some(ref mut r) = region {
                if r.region_type == RegionType::Anonymous && r.base <= heap_base {
                    r.size = new_brk - r.base;
                    found = true;
                    break;
                }
            }
        }

        if !found {
            let region = MemoryRegion {
                base: heap_base,
                size: new_brk - heap_base,
                region_type: RegionType::Anonymous,
                flags: RegionFlags::new(0x3),
                fd: -1,
                offset: 0,
                refcount: 1,
                id: 0,
            };
            self.add_region(region);
        }

        self.brk = new_brk;
        true
    }

    pub fn get_brk(&self) -> usize {
        self.brk
    }

    pub fn init_for_exec(&mut self, _entry: usize, code_size: usize) {
        self.reset();
        let initial_brk = Self::align_up(_entry + code_size + 0x1000);
        self.brk = initial_brk;
        self.initial_brk = initial_brk;
    }

    pub fn get_user_base() -> usize {
        #[cfg(any(target_arch = "x86_64", target_arch = "aarch64", target_arch = "riscv64", target_arch = "loongarch64"))]
        return 0x40000000;

        #[cfg(target_arch = "x86")]
        return 0x08000000;
    }

    pub fn get_user_top() -> usize {
        #[cfg(any(target_arch = "x86_64", target_arch = "aarch64", target_arch = "riscv64", target_arch = "loongarch64"))]
        return 0x00007FFF_FFFF_F000;

        #[cfg(target_arch = "x86")]
        return 0xBFFF_FFFF;
    }

    pub fn get_stack_top() -> usize {
        Self::get_user_top() - 0x1000
    }

    pub fn get_stack_base() -> usize {
        let top = Self::get_stack_top();
        top - Self::align_up(8 * 1024 * 1024)
    }

    fn find_heap_base(&self) -> usize {
        let mut highest = 0usize;
        for region in &self.regions {
            if let Some(r) = region {
                let end = r.base + r.size;
                if end > highest && r.region_type != RegionType::Stack {
                    highest = end;
                }
            }
        }
        Self::align_up(highest)
    }

    fn align_up(addr: usize) -> usize {
        (addr + 4095) & !4095
    }

    pub fn dump(&self) {
        common::info!("VmSpace regions:");
        for region in &self.regions {
            if let Some(r) = region {
                common::info!(
                    "  [{:#010x}, {:#010x}) {:?} r={} w={} x={}",
                    r.base, r.base + r.size, r.region_type,
                    r.flags.readable, r.flags.writable, r.flags.executable
                );
            }
        }
        common::info!("  brk: {:#010x}", self.brk);
    }
}

impl Default for VmSpace {
    fn default() -> Self {
        Self::new()
    }
}

/// User space allocation
pub fn alloc_user_range(size: usize, _align: usize) -> Option<usize> {
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64", target_arch = "riscv64", target_arch = "loongarch64"))]
    static mut NEXT: usize = 0x0000_4000_0000_0000;
    #[cfg(target_arch = "x86")]
    static mut NEXT: usize = 0x4000_0000;

    unsafe {
        let base = NEXT;
        NEXT = NEXT.saturating_add(size);
        if NEXT > VmSpace::get_user_top() {
            return None;
        }
        Some(base)
    }
}

pub fn user_base() -> usize {
    VmSpace::get_user_base()
}

pub fn user_top() -> usize {
    VmSpace::get_user_top()
}
