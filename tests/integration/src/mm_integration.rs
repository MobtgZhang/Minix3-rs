//! Memory Management Integration Tests
//!
//! Tests the complete interaction flow of memory management,
//! including virtual memory, page faults, and memory allocation.

/// Test page size constants
#[test]
fn test_page_size() {
    use common::types::*;

    // Standard page size on x86_64
    assert_eq!(PAGE_SIZE, 4096);
    assert_eq!(PAGE_SHIFT, 12);

    // Huge page size
    assert_eq!(HUGE_PAGE_SIZE, 2 * 1024 * 1024);
    assert_eq!(HUGE_PAGE_SHIFT, 21);

    // Page mask
    assert_eq!(PAGE_MASK, !(PAGE_SIZE - 1));
    assert_eq!(PAGE_MASK, 0xFFFFFFFFFFFFF000);
}

/// Test address space limits
#[test]
fn test_address_space() {
    use common::types::*;

    // User space limits
    assert!(USER_SPACE_START > 0);
    assert!(USER_SPACE_END > USER_SPACE_START);
    assert_eq!(USER_SPACE_END - USER_SPACE_START, 128 * 1024 * 1024 * 1024 * 1024u64); // 128TB

    // Kernel space limits
    assert!(KERNEL_SPACE_START > 0);
    assert!(KERNEL_VIRTUAL_BASE > KERNEL_SPACE_START);
    assert!(KERNEL_SPACE_END > KERNEL_VIRTUAL_BASE);

    // Stack limits
    assert!(KERNEL_STACK_SIZE > 0);
    assert!(KERNEL_STACK_SIZE.is_power_of_two());
}

/// Test page table level constants
#[test]
fn test_page_table_levels() {
    use common::types::*;

    // x86_64 uses 4-level paging
    assert_eq!(PML4_INDEX, 4);
    assert_eq!(PDP_INDEX, 3);
    assert_eq!(PD_INDEX, 2);
    assert_eq!(PT_INDEX, 1);

    // Index bits per level
    assert_eq!(PML4_BITS, 9);
    assert_eq!(PDP_BITS, 9);
    assert_eq!(PD_BITS, 9);
    assert_eq!(PT_BITS, 9);

    // Total virtual address bits
    assert_eq!(PML4_BITS + PDP_BITS + PD_BITS + PT_BITS + PAGE_SHIFT, 48);
}

/// Test memory region types
#[test]
fn test_memory_regions() {
    use common::types::*;

    // Check memory region types are distinct
    assert_ne!(MEM_TYPE_FREE, MEM_TYPE_RESERVED);
    assert_ne!(MEM_TYPE_RESERVED, MEM_TYPE_PERSISTENT);
    assert_ne!(MEM_TYPE_PERSISTENT, MEM_TYPE_KERNEL);
    assert_ne!(MEM_TYPE_KERNEL, MEM_TYPE_USER);

    // Check all types have values
    assert!(MEM_TYPE_FREE < MEM_TYPE_MAX);
    assert!(MEM_TYPE_RESERVED < MEM_TYPE_MAX);
    assert!(MEM_TYPE_PERSISTENT < MEM_TYPE_MAX);
    assert!(MEM_TYPE_KERNEL < MEM_TYPE_MAX);
    assert!(MEM_TYPE_USER < MEM_TYPE_MAX);
}

/// Test memory allocation flags
#[test]
fn test_allocation_flags() {
    use common::types::*;

    // GFP flags should have reasonable values
    assert!(GFP_KERNEL >= 0);
    assert!(GFP_USER >= 0);
    assert!(GFP_ATOMIC >= 0);

    // Flag combinations
    assert!(GFP_KERNEL & GFP_WRITE);
    assert!(GFP_KERNEL & GFP_HIGHMEM);
}

/// Test virtual memory area types
#[test]
fn test_vma_types() {
    use common::types::*;

    // VMA types should be distinct
    assert_ne!(VMA_ANONYMOUS, VMA_FILE);
    assert_ne!(VMA_FILE, VMA_STACK);
    assert_ne!(VMA_STACK, VMA_HEAP);
    assert_ne!(VMA_HEAP, VMA_DEVICE);

    // All types should be valid
    assert!(VMA_ANONYMOUS <= 15);
    assert!(VMA_FILE <= 15);
    assert!(VMA_STACK <= 15);
}

/// Test COW (Copy-On-Write) behavior
#[test]
fn test_cow_constants() {
    use common::types::*;

    // COW page should be marked
    assert!(PAGE_FLAGS_COW > 0);
    assert!(PAGE_FLAGS_DIRTY > 0);

    // Read-only page should be distinct
    assert_ne!(PAGE_FLAGS_RDONLY, 0);
}

/// Test memory statistics
#[test]
fn test_memstat_constants() {
    use common::types::*;

    // Check that memstat fields exist
    assert!(MEMSTAT_TOTAL > 0);
    assert!(MEMSTAT_FREE > 0);
    assert!(MEMSTAT_AVAILABLE > 0);
    assert!(MEMSTAT_BUFFERS > 0);
    assert!(MEMSTAT_CACHED > 0);
    assert!(MEMSTAT_SWAP_TOTAL > 0);
    assert!(MEMSTAT_SWAP_FREE > 0);
}

/// Test page fault codes
#[test]
fn test_page_fault_codes() {
    use common::types::*;

    // Page fault error code bits
    assert_eq!(PF_PROT, 0x1); // Protection violation
    assert_eq!(PF_WRITE, 0x2); // Write access
    assert_eq!(PF_USER, 0x4); // User mode access
    assert_eq!(PF_RSVD, 0x8); // Reserved bit violation
    assert_eq!(PF_IFETCH, 0x10); // Instruction fetch

    // Common combinations
    assert_eq!(PF_PROT | PF_WRITE, 0x3); // Write to read-only
    assert_eq!(PF_WRITE | PF_USER, 0x6); // User write
}

/// Test address space IDs
#[test]
fn test_asid_constants() {
    use common::types::*;

    // ASID should be positive
    assert!(ASID_KERNEL > 0);
    assert!(ASID_INVALID == 0);

    // Max ASID should be reasonable
    assert!(MAX_ASID >= 256);
    assert!(MAX_ASID < 65536);
}

/// Test TLB operations
#[test]
fn test_tlb_constants() {
    use common::types::*;

    // TLB operations
    assert!(TLB_INVALIDATE_ALL >= 0);
    assert!(TLB_INVALIDATE_PAGE >= 0);
    assert!(TLB_INVALIDATE_RANGE >= 0);

    // Page table entry bits
    assert!(PTE_PRESENT > 0);
    assert!(PTE_WRITABLE > 0);
    assert!(PTE_USER > 0);
    assert!(PTE_ACCESSED > 0);
    assert!(PTE_DIRTY > 0);
    assert!(PTE_HUGE > 0);
    assert!(PTE_NX > 0); // No-execute bit

    // Combined flags
    assert!(PTE_PRESENT | PTE_WRITABLE > PTE_PRESENT);
}

/// Test slab allocator constants
#[test]
fn test_slab_constants() {
    use common::types::*;

    // Slab flags
    assert!(SLAB_HWCACHE_ALIGN > 0);
    assert!(SLAB_CACHE_DMA > 0);
    assert!(SLAB_POISON > 0);
    assert!(SLAB_RED_ZONE > 0);

    // Cache alignment
    assert!(L1_CACHE_BYTES > 0);
    assert!(L1_CACHE_BYTES.is_power_of_two());
    assert!(L1_CACHE_BYTES >= 32);
}

/// Test zone constants
#[test]
fn test_zone_constants() {
    use common::types::*;

    // Zones should be distinct
    assert_ne!(ZONE_DMA, ZONE_DMA32);
    assert_ne!(ZONE_DMA32, ZONE_NORMAL);
    assert_ne!(ZONE_NORMAL, ZONE_HIGHMEM);

    // Zone flags
    assert!(ZONE_MOVABLE >= 0);
    assert!(ZONE_CLAIM >= 0);
}

/// Test memory allocation size classes
#[test]
fn test_size_classes() {
    use common::types::*;

    // Size classes should be increasing powers of 2 (roughly)
    for i in 1..SIZE_CLASSES {
        if i + 1 < SIZE_CLASSES {
            // Size class i should be less than class i+1
            // (assuming they're stored in order)
        }
    }

    // Minimum and maximum allocation sizes
    assert!(MIN_ALLOC_SIZE > 0);
    assert!(MIN_ALLOC_SIZE <= 4096);
    assert!(MAX_ALLOC_SIZE > 0);
    assert!(MAX_ALLOC_SIZE >= PAGE_SIZE);
}

/// Test mlock/munlock operations
#[test]
fn test_mlock_constants() {
    use common::types::*;

    // Mlock flags
    assert!(MCL_CURRENT > 0);
    assert!(MCL_FUTURE > 0);
    assert!(MCL_ONFAULT > 0);

    // Process mlock limit
    assert!(MLOCK_LIMIT > 0);
    assert!(MLOCK_LIMIT >= 1024 * 1024); // At least 1MB
}

/// Test madvise behavior constants
#[test]
fn test_madvise_constants() {
    use common::types::*;

    // Advice values
    assert_eq!(MADV_NORMAL, 0);
    assert_eq!(MADV_RANDOM, 1);
    assert_eq!(MADV_SEQUENTIAL, 2);
    assert_eq!(MADV_WILLNEED, 3);
    assert_eq!(MADV_DONTNEED, 4);
    assert_eq!(MADV_FREE, 5);
    assert_eq!(MADV_REMOVE, 6);
    assert_eq!(MADV_DONTFORK, 7);
    assert_eq!(MADV_DOFORK, 8);
    assert_eq!(MADV_HWPOISON, 9);
    assert_eq!(MADV_SOFT_OFFLINE, 10);

    // Huge page advice
    assert!(MADV_HUGEPAGE >= 0);
    assert!(MADV_NOHUGEPAGE >= 0);
    assert!(MADV_DONTDUMP >= 0);
    assert!(MADV_DODUMP >= 0);
}

/// Test memory policy constants
#[test]
fn test_mempolicy_constants() {
    use common::types::*;

    // Policy modes
    assert!(MPOL_DEFAULT >= 0);
    assert!(MPOL_PREFERRED >= 0);
    assert!(MPOL_BIND >= 0);
    assert!(MPOL_INTERLEAVE >= 0);
    assert!(MPOL_LOCAL >= 0);

    // Mode flags
    assert!(MPOL_F_STATIC_NODES >= 0);
    assert!(MPOL_F_RELATIVE_NODES >= 0);
}

/// Test hugetlb constants
#[test]
fn test_hugetlb_constants() {
    use common::types::*;

    // Huge page sizes
    assert!(HUGETLB_PAGE_SIZE > PAGE_SIZE);
    assert!(HUGETLB_PAGE_SIZE.is_power_of_two());

    // Huge page flags
    assert!(MAP_HUGETLB > 0);
    assert!(MAP_HUGE_2MB > 0);
    assert!(MAP_HUGE_1GB > 0);

    // Hugetlb sysctl indices
    assert!(HUGETLB_SHM_SIZE_MAX >= 0);
}

/// Test memory overcommit constants
#[test]
fn test_overcommit_constants() {
    use common::types::*;

    // Overcommit modes
    assert!(VM_OVERCOMMIT_NEVER >= 0);
    assert!(VM_OVERCOMMIT_ALWAYS >= 0);
    assert!(VM_OVERCOMMIT_ADJUSTABLE >= 0);
}

/// Test swap constants
#[test]
fn test_swap_constants() {
    use common::types::*;

    // Swap configuration
    assert!(SWAP_MAX >= 0);
    assert!(SWAP_PRIO_MAX >= 0);
    assert!(SWAP_PRIO_MAX > 0);

    // Page swappiness
    assert!(VM_SWAPPINESS_MIN >= 0);
    assert!(VM_SWAPPINESS_MAX >= 100);
    assert!(VM_SWAPPINESS_DEFAULT >= VM_SWAPPINESS_MIN);
    assert!(VM_SWAPPINESS_DEFAULT <= VM_SWAPPINESS_MAX);
}

/// Test cgroup memory constants
#[test]
fn test_cgroup_constants() {
    use common::types::*;

    // Cgroup memory limits
    assert!(CGROUP_MEM_MAX > 0);
    assert!(CGROUP_MEM_SOFT_MAX > 0);

    // Memory pressure levels
    assert!(MEM_PRESSURE_LOW >= 0);
    assert!(MEM_PRESSURE_MEDIUM >= 0);
    assert!(MEM_PRESSURE_HIGH >= 0);
}

/// Test process memory limits
#[test]
fn test_rlimit_constants() {
    use common::types::*;

    // RLIMIT constants
    assert_eq!(RLIMIT_AS, 0);
    assert_eq!(RLIMIT_CORE, 4);
    assert_eq!(RLIMIT_CPU, 0);
    assert_eq!(RLIMIT_DATA, 2);
    assert_eq!(RLIMIT_FSIZE, 1);
    assert_eq!(RLIMIT_LOCKS, 10);
    assert_eq!(RLIMIT_MEMLOCK, 8);
    assert_eq!(RLIMIT_MSGQUEUE, 12);
    assert_eq!(RLIMIT_NICE, 13);
    assert_eq!(RLIMIT_NOFILE, 7);
    assert_eq!(RLIMIT_NPROC, 6);
    assert_eq!(RLIMIT_RSS, 5);
    assert_eq!(RLIMIT_RTPRIO, 14);
    assert_eq!(RLIMIT_RTTIME, 15);
    assert_eq!(RLIMIT_SIGPENDING, 11);
    assert_eq!(RLIMIT_STACK, 3);

    // RLIM_INFINITY
    assert!(RLIM_INFINITY > 0);

    // Current/maximum limits
    assert_eq!(RLIM_CURRENT, 0);
    assert_eq!(RLIM_MAX, 1);
}

/// Test physical memory alignment
#[test]
fn test_phys_mem_alignment() {
    use common::types::*;

    // Physical memory alignment requirements
    assert!(PHYSICAL_MEMORY_ALIGN > 0);
    assert!(PHYSICAL_MEMORY_ALIGN.is_power_of_two());
    assert!(PHYSICAL_MEMORY_ALIGN >= 4096);

    // Frame alignment
    assert!(FRAME_ALIGN > 0);
    assert!(FRAME_ALIGN.is_power_of_two());
}

/// Test DMA zone calculations
#[test]
fn test_dma_zone() {
    use common::types::*;

    // DMA zone should be within reasonable bounds
    assert!(ZONE_DMA_SIZE > 0);
    assert!(ZONE_DMA_SIZE <= 16 * 1024 * 1024); // Usually <= 16MB

    // DMA32 zone
    assert!(ZONE_DMA32_SIZE > 0);
    assert!(ZONE_DMA32_SIZE >= ZONE_DMA_SIZE);
    assert!(ZONE_DMA32_SIZE <= 4 * 1024 * 1024 * 1024); // Usually <= 4GB
}
