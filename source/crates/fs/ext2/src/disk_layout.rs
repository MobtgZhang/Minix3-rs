pub const SECTOR_SIZE: usize = 512;
pub const SUPERBLOCK_OFFSET: usize = 1024;
pub const SUPERBLOCK_SIZE: usize = 1024;
pub const GROUP_DESCRIPTOR_SIZE: usize = 32;

pub fn group_count(blocks: u32, first_data_block: u32, blocks_per_group: u32) -> u32 {
    if blocks_per_group == 0 {
        return 0;
    }
    blocks
        .saturating_sub(first_data_block)
        .div_ceil(blocks_per_group)
}

pub fn group_descriptor_location(block_size: usize, index: usize) -> (u32, usize) {
    let table_start = if block_size == 1024 {
        2 * block_size
    } else {
        block_size
    };
    let descriptor = table_start + index * GROUP_DESCRIPTOR_SIZE;
    ((descriptor / SECTOR_SIZE) as u32, descriptor % SECTOR_SIZE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ext2_metadata_locations_account_for_block_size_and_sector_boundaries() {
        assert_eq!(SUPERBLOCK_OFFSET / SECTOR_SIZE, 2);
        assert_eq!(SUPERBLOCK_SIZE / SECTOR_SIZE, 2);
        for (block_size, first_sector) in [(1024, 4), (2048, 4), (4096, 8)] {
            assert_eq!(group_descriptor_location(block_size, 0), (first_sector, 0));
            assert_eq!(
                group_descriptor_location(block_size, 15),
                (first_sector, 480)
            );
            assert_eq!(
                group_descriptor_location(block_size, 16),
                (first_sector + 1, 0)
            );
            assert_eq!(
                group_descriptor_location(block_size, 63),
                (first_sector + 3, 480)
            );
        }
    }

    #[test]
    fn ext2_group_count_excludes_the_boot_block_and_avoids_overflow() {
        assert_eq!(group_count(8193, 1, 8192), 1);
        assert_eq!(group_count(8194, 1, 8192), 2);
        assert_eq!(group_count(u32::MAX, 0, 8192), 524288);
        assert_eq!(group_count(8193, 1, 0), 0);
    }
}
