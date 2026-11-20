//! Memory testing utilities for VM testing
//!
//! Provides utilities for testing memory operations in the kernel.

/// Memory region descriptor
#[derive(Debug, Clone, Copy)]
pub struct MemoryRegion {
    /// Start address
    pub start: u64,
    /// Size in bytes
    pub size: u64,
    /// Memory type
    pub mem_type: MemoryType,
}

impl MemoryRegion {
    /// Get the end address (exclusive)
    pub fn end(&self) -> u64 {
        self.start + self.size
    }

    /// Check if an address is within this region
    pub fn contains(&self, addr: u64) -> bool {
        addr >= self.start && addr < self.end()
    }
}

/// Memory type enumeration
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryType {
    /// Available RAM
    Usable,
    /// Reserved memory
    Reserved,
    /// ACPI reclaimable memory
    AcpiReclaimable,
    /// ACPI NVS memory
    AcpiNvs,
    /// Bad memory
    BadMemory,
    /// Kernel code/data
    Kernel,
    /// Framebuffer
    Framebuffer,
    /// Unknown type
    Unknown,
}

/// Memory test patterns for validation
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TestPattern {
    /// All zeros
    Zeros,
    /// All ones (0xFF)
    Ones,
    /// Alternating bits (0xAA)
    AlternatingA,
    /// Alternating bits (0x55)
    AlternatingB,
    /// Walking ones
    WalkingOnes,
    /// Walking zeros
    WalkingZeros,
    /// Reproducible pseudo-random words
    Random,
}

impl TestPattern {
    /// Generate test data for a given pattern
    pub fn generate(self, index: usize) -> u64 {
        match self {
            Self::Zeros => 0,
            Self::Ones => u64::MAX,
            Self::AlternatingA => 0xAAAA_AAAA_AAAA_AAAA,
            Self::AlternatingB => 0x5555_5555_5555_5555,
            Self::WalkingOnes => 1u64.rotate_left((index % 64) as u32),
            Self::WalkingZeros => !1u64.rotate_left((index % 64) as u32),
            Self::Random => {
                let mut state = (index as u64).wrapping_add(0x9E37_79B9_7F4A_7C15);
                state = (state ^ (state >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
                state = (state ^ (state >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
                state ^ (state >> 31)
            }
        }
    }
}

/// Memory testing operations
pub struct MemoryTester;

impl MemoryTester {
    /// Check each word in an exclusively borrowed RAM buffer, restoring its value.
    /// Returns false when there are no words to test.
    pub fn test_region(words: &mut [u64], pattern: TestPattern) -> bool {
        !words.is_empty()
            && words
                .iter_mut()
                .enumerate()
                .all(|(index, word)| Self::check_word(word, pattern.generate(index)))
    }

    /// Check an exclusively borrowed word of RAM for stuck bits.
    pub fn test_address(word: &mut u64) -> bool {
        Self::check_word(word, TestPattern::AlternatingA.generate(0))
    }

    fn check_word(word: &mut u64, pattern: u64) -> bool {
        let addr = core::ptr::from_mut(word);
        unsafe {
            let original = addr.read_volatile();
            addr.write_volatile(pattern);
            let matches_pattern = addr.read_volatile() == pattern;
            addr.write_volatile(!pattern);
            let matches_complement = addr.read_volatile() == !pattern;
            addr.write_volatile(original);
            matches_pattern && matches_complement
        }
    }

    /// Find available memory regions from multiboot info
    pub fn get_memory_map() -> Vec<MemoryRegion> {
        // In actual implementation, this would parse the multiboot
        // memory map or EFI memory map
        Vec::new()
    }

    /// Calculate total available memory
    pub fn total_memory() -> u64 {
        Self::get_memory_map()
            .iter()
            .filter(|r| r.mem_type == MemoryType::Usable)
            .map(|r| r.size)
            .sum()
    }
}

/// Memory dump utilities
pub struct MemoryDumper;

impl MemoryDumper {
    /// Dump memory in hex format (16 bytes per line)
    pub fn dump_hex(addr: u64, size: usize) -> Vec<u8> {
        let mut output = Vec::new();

        for chunk in (0..size).step_by(16) {
            // Address prefix
            let line_addr = addr + chunk as u64;
            output.extend_from_slice(format!("{:016x}: ", line_addr).as_bytes());

            // Hex bytes
            for i in 0..16 {
                if chunk + i < size {
                    let byte = unsafe { *(addr as *const u8).add(chunk + i) };
                    output.extend_from_slice(format!("{:02x} ", byte).as_bytes());
                } else {
                    output.extend_from_slice(b"   ");
                }
                if i == 7 {
                    output.push(b' ');
                }
            }

            // ASCII representation
            output.push(b'|');
            for i in 0..16 {
                if chunk + i < size {
                    let byte = unsafe { *(addr as *const u8).add(chunk + i) };
                    let c = if byte >= 0x20 && byte <= 0x7e {
                        byte
                    } else {
                        b'.'
                    };
                    output.push(c);
                }
            }
            output.push(b'|');
            output.push(b'\n');
        }

        output
    }
}

/// Page table utilities for testing
pub struct PageTableTester;

impl PageTableTester {
    /// Page size constants
    pub const PAGE_SIZE: u64 = 4096;
    pub const HUGE_PAGE_SIZE: u64 = 2 * 1024 * 1024;

    /// Check if an address is page-aligned
    pub fn is_aligned(addr: u64) -> bool {
        addr % Self::PAGE_SIZE == 0
    }

    /// Align address to page boundary
    pub fn align_down(addr: u64) -> u64 {
        addr & !(Self::PAGE_SIZE - 1)
    }

    /// Get the number of pages for a size
    pub fn pages_for_size(size: u64) -> u64 {
        (size + Self::PAGE_SIZE - 1) / Self::PAGE_SIZE
    }
}

#[cfg(test)]
mod tests {
    use super::{MemoryTester, TestPattern};

    #[test]
    fn generated_words_follow_the_selected_pattern() {
        assert_eq!(TestPattern::Zeros.generate(2), 0);
        assert_eq!(TestPattern::Ones.generate(0), u64::MAX);
        assert_eq!(TestPattern::AlternatingA.generate(0), 0xAAAA_AAAA_AAAA_AAAA);
        assert_eq!(TestPattern::AlternatingB.generate(0), 0x5555_5555_5555_5555);
        assert_eq!(TestPattern::WalkingOnes.generate(63), 1 << 63);
        assert_eq!(TestPattern::WalkingOnes.generate(64), 1);
        assert_eq!(TestPattern::WalkingZeros.generate(2), !4);
        assert_ne!(
            TestPattern::Random.generate(0),
            TestPattern::Random.generate(1)
        );
    }

    #[test]
    fn probing_requires_memory_and_preserves_its_contents() {
        let original = [0x1234, 0x9999, u64::MAX];
        let mut words = original;
        assert!(!MemoryTester::test_region(&mut [], TestPattern::Zeros));
        assert!(MemoryTester::test_region(
            &mut words,
            TestPattern::WalkingOnes
        ));
        assert!(MemoryTester::test_address(&mut words[1]));
        assert_eq!(words, original);
    }
}
