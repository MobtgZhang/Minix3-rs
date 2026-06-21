//! Memory Management Performance Benchmarks
//!
//! Measures the performance of memory management operations.

#![cfg(bench)]
#![feature(test)]

extern crate test;

/// Measure page table lookup performance
#[cfg(test)]
mod page_table_bench {
    use test::Bencher;

    /// Benchmark: page table entry access
    #[bench]
    fn bench_pt_lookup(b: &mut Bencher) {
        const PTE_SIZE: usize = 8;
        const PT_ENTRIES: usize = 512;

        // Simulate a page table in memory
        let pt = vec![0u64; PT_ENTRIES];

        b.iter(|| {
            let mut sum = 0u64;
            for i in 0..PT_ENTRIES {
                sum = sum.wrapping_add(pt[i] & 0xFFF); // Extract flags
            }
            test::black_box(sum)
        });
    }

    /// Benchmark: virtual address to physical address translation (software)
    #[bench]
    fn bench_va_to_pa(b: &mut Bencher) {
        const PAGE_SHIFT: u32 = 12;
        const PML4_BITS: u32 = 9;
        const PDP_BITS: u32 = 9;
        const PD_BITS: u32 = 9;
        const PT_BITS: u32 = 9;

        // Simulated page tables (simplified)
        let mut pml4 = vec![0u64; 512];
        let mut pdp = vec![0u64; 512];
        let mut pd = vec![0u64; 512];
        let mut pt = vec![0u64; 512];

        // Fill with valid entries
        for i in 0..512 {
            pt[i] = (0x1000 + i) as u64 | 1; // Physical page frame | present bit
            if i % 2 == 0 {
                pd[i] = ((&pt as *const _ as u64) + i * 8) | 1;
            }
            if i % 4 == 0 {
                pdp[i] = ((&pd as *const _ as u64) + i * 8) | 1;
            }
            if i % 8 == 0 {
                pml4[i] = ((&pdp as *const _ as u64) + i * 8) | 1;
            }
        }

        let pml4_base = &pml4 as *const _ as u64;
        let pdp_base = &pdp as *const _ as u64;
        let pd_base = &pd as *const _ as u64;
        let pt_base = &pt as *const _ as u64;

        b.iter(|| {
            let mut sum = 0u64;
            for va in (0x0000_1000..0xFFFF_F000).step_by(4096).take(100) {
                // Extract indices
                let ptl4_idx = ((va >> (PAGE_SHIFT + PDP_BITS + PD_BITS + PT_BITS)) & 0x1FF) as usize;
                let pdp_idx = ((va >> (PAGE_SHIFT + PDP_BITS + PD_BITS)) & 0x1FF) as usize;
                let pd_idx = ((va >> (PAGE_SHIFT + PDP_BITS)) & 0x1FF) as usize;
                let pt_idx = ((va >> PAGE_SHIFT) & 0x1FF) as usize;

                // Walk page table (simplified)
                let pml4_entry = unsafe { *(pml4_base as *const u64).add(ptl4_idx) };
                if pml4_entry & 1 == 0 { continue; }

                let pdp_entry = unsafe { *(pdp_base as *const u64).add(pdp_idx) };
                if pdp_entry & 1 == 0 { continue; }

                let pd_entry = unsafe { *(pd_base as *const u64).add(pd_idx) };
                if pd_entry & 1 == 0 { continue; }

                let pt_entry = unsafe { *(pt_base as *const u64).add(pt_idx) };
                if pt_entry & 1 == 0 { continue; }

                let offset = va & 0xFFF;
                let pa = (pt_entry & !0xFFF) | offset;
                sum = sum.wrapping_add(pa);
            }
            test::black_box(sum)
        });
    }
}

/// Measure memory allocation performance
#[cfg(test)]
mod allocation_bench {
    use test::Bencher;

    /// Benchmark: small allocation (simulated)
    #[bench]
    fn bench_alloc_small(b: &mut Bencher) {
        const SIZE: usize = 64;
        const ALLOCS: usize = 1000;

        b.iter(|| {
            // Simulate allocation by just touching memory
            let mut sum = 0usize;
            for i in 0..ALLOCS {
                // Allocate on stack and immediately free
                let buf = [0u8; SIZE];
                sum = sum.wrapping_add(buf[0] as usize);
                sum = sum.wrapping_add(buf[SIZE - 1] as usize);
            }
            test::black_box(sum)
        });
    }

    /// Benchmark: medium allocation (simulated)
    #[bench]
    fn bench_alloc_medium(b: &mut Bencher) {
        const SIZE: usize = 4096;
        const ALLOCS: usize = 100;

        b.iter(|| {
            let mut sum = 0usize;
            for _ in 0..ALLOCS {
                let buf = [0u8; SIZE];
                sum = sum.wrapping_add(buf[0] as usize);
                sum = sum.wrapping_add(buf[SIZE - 1] as usize);
            }
            test::black_box(sum)
        });
    }

    /// Benchmark: memory copy (memcpy simulation)
    #[bench]
    fn bench_memcpy_1k(b: &mut Bencher) {
        const SIZE: usize = 1024;

        let src = vec![0xABu8; SIZE];

        b.iter(|| {
            let mut dst = vec![0u8; SIZE];
            for i in 0..SIZE {
                dst[i] = src[i];
            }
            test::black_box(dst[0]);
        });
    }

    /// Benchmark: memory copy (4KB page size)
    #[bench]
    fn bench_memcpy_4k(b: &mut Bencher) {
        const SIZE: usize = 4096;

        let src = vec![0xCDu8; SIZE];

        b.iter(|| {
            let mut dst = vec![0u8; SIZE];
            for i in 0..SIZE {
                dst[i] = src[i];
            }
            test::black_box(dst[0]);
        });
    }

    /// Benchmark: memory set (memset simulation)
    #[bench]
    fn bench_memset_4k(b: &mut Bencher) {
        const SIZE: usize = 4096;

        b.iter(|| {
            let mut buf = vec![0u8; SIZE];
            for i in 0..SIZE {
                buf[i] = 0x42;
            }
            test::black_box(buf[0]);
        });
    }
}

/// Measure TLB performance
#[cfg(test)]
mod tlb_bench {
    use test::Bencher;

    /// Benchmark: TLB hit scenario (same page accessed repeatedly)
    #[bench]
    fn bench_tlb_hit(b: &mut Bencher) {
        const ITERATIONS: usize = 100000;

        // Static page - should stay in TLB
        static PAGE: [u64; 512] = [0; 512];

        b.iter(|| {
            let mut sum = 0u64;
            for _ in 0..ITERATIONS {
                sum = sum.wrapping_add(PAGE[0]);
                sum = sum.wrapping_add(PAGE[255]);
                sum = sum.wrapping_add(PAGE[511]);
            }
            test::black_box(sum)
        });
    }

    /// Benchmark: TLB miss scenario (different pages)
    #[bench]
    fn bench_tlb_miss(b: &mut Bencher) {
        const PAGES: usize = 64;
        const ITERATIONS: usize = 100;

        // Create multiple pages
        let mut pages = Vec::with_capacity(PAGES);
        for i in 0..PAGES {
            let mut page = Vec::with_capacity(4096);
            page.resize(4096, (i & 0xFF) as u8);
            pages.push(page);
        }

        b.iter(|| {
            let mut sum = 0u64;
            for _ in 0..ITERATIONS {
                for page in &pages {
                    sum = sum.wrapping_add(page[0] as u64);
                }
            }
            test::black_box(sum)
        });
    }
}

/// Measure page fault handling overhead
#[cfg(test)]
mod page_fault_bench {
    use test::Bencher;

    /// Benchmark: page fault handler entry overhead
    #[bench]
    fn bench_pf_entry(b: &mut Bencher) {
        // Simulate page fault handler entry
        b.iter(|| {
            // Save registers
            let rax: u64;
            let rbx: u64;
            let rcx: u64;
            let rdx: u64;
            let rsi: u64;
            let rdi: u64;
            let rbp: u64;
            let r8: u64;
            let r9: u64;
            let r10: u64;
            let r11: u64;
            let r12: u64;
            let r13: u64;
            let r14: u64;
            let r15: u64;

            unsafe {
                core::arch::asm!(
                    "mov rax, rax",
                    "mov rbx, rbx",
                    "mov rcx, rcx",
                    "mov rdx, rdx",
                    "mov rsi, rsi",
                    "mov rdi, rdi",
                    "mov rbp, rbp",
                    "mov r8, r8",
                    "mov r9, r9",
                    "mov r10, r10",
                    "mov r11, r11",
                    "mov r12, r12",
                    "mov r13, r13",
                    "mov r14, r14",
                    "mov r15, r15",
                    out("rax") rax,
                    out("rbx") rbx,
                    out("rcx") rcx,
                    out("rdx") rdx,
                    out("rsi") rsi,
                    out("rdi") rdi,
                    out("rbp") rbp,
                    out("r8") r8,
                    out("r9") r9,
                    out("r10") r10,
                    out("r11") r11,
                    out("r12") r12,
                    out("r13") r13,
                    out("r14") r14,
                    out("r15") r15,
                );
            }

            let sum = rax + rbx + rcx + rdx + rsi + rdi + rbp + r8 + r9 + r10 + r11 + r12 + r13 + r14 + r15;
            test::black_box(sum)
        });
    }

    /// Benchmark: page table walk (simulated)
    #[bench]
    fn bench_pt_walk(b: &mut Bencher) {
        const PAGE_SHIFT: u32 = 12;

        b.iter(|| {
            let mut sum = 0u64;
            for va in (0x400000..0x4001000).step_by(4096) {
                // Extract page offset
                let offset = va & ((1 << PAGE_SHIFT) - 1);
                sum = sum.wrapping_add(offset);
            }
            test::black_box(sum)
        });
    }
}

/// Measure memory barrier overhead
#[cfg(test)]
mod barrier_bench {
    use test::Bencher;

    /// Benchmark: LFENCE instruction
    #[bench]
    fn bench_lfence(b: &mut Bencher) {
        b.iter(|| {
            unsafe {
                core::arch::asm!("lfence", options(nostack));
            }
            test::black_box(0u64)
        });
    }

    /// Benchmark: SFENCE instruction
    #[bench]
    fn bench_sfence(b: &mut Bencher) {
        b.iter(|| {
            unsafe {
                core::arch::asm!("sfence", options(nostack));
            }
            test::black_box(0u64)
        });
    }

    /// Benchmark: MFENCE instruction
    #[bench]
    fn bench_mfence(b: &mut Bencher) {
        b.iter(|| {
            unsafe {
                core::arch::asm!("mfence", options(nostack));
            }
            test::black_box(0u64)
        });
    }
}

/// Measure cache performance
#[cfg(test)]
mod cache_bench {
    use test::Bencher;

    /// Benchmark: sequential memory access (cache friendly)
    #[bench]
    fn bench_seq_access(b: &mut Bencher) {
        const SIZE: usize = 64 * 1024; // 64KB
        const ITERATIONS: usize = 100;

        let data: Vec<u64> = (0..SIZE / 8).map(|i| i as u64).collect();

        b.iter(|| {
            let mut sum = 0u64;
            for _ in 0..ITERATIONS {
                for i in 0..data.len() {
                    sum = sum.wrapping_add(data[i]);
                }
            }
            test::black_box(sum)
        });
    }

    /// Benchmark: random memory access (cache unfriendly)
    #[bench]
    fn bench_rand_access(b: &mut Bencher) {
        const SIZE: usize = 64 * 1024; // 64KB
        const ITERATIONS: usize = 10;

        let mut data: Vec<u64> = (0..SIZE / 8).map(|i| i as u64).collect();
        // Simple pseudo-random index generator
        let mut seed = 12345u64;

        b.iter(|| {
            let mut sum = 0u64;
            for _ in 0..ITERATIONS {
                for _ in 0..data.len() {
                    seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
                    let idx = (seed % (data.len() as u64)) as usize;
                    sum = sum.wrapping_add(data[idx]);
                }
            }
            test::black_box(sum)
        });
    }

    /// Benchmark: stride access
    #[bench]
    fn bench_stride_access(b: &mut Bencher) {
        const SIZE: usize = 64 * 1024; // 64KB
        const STRIDE: usize = 64; // Cache line stride
        const ITERATIONS: usize = 100;

        let data: Vec<u64> = (0..SIZE / 8).map(|i| i as u64).collect();

        b.iter(|| {
            let mut sum = 0u64;
            for _ in 0..ITERATIONS {
                for i in (0..data.len()).step_by(STRIDE / 8) {
                    sum = sum.wrapping_add(data[i]);
                }
            }
            test::black_box(sum)
        });
    }
}
