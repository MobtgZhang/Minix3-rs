pub const SECTOR_SIZE: usize = 2048;
pub const READ_BUFFER_SIZE: usize = SECTOR_SIZE * 2;

pub fn read_window(offset: u32, length: usize) -> (usize, usize, usize) {
    let start = offset as usize % SECTOR_SIZE;
    let length = length.min(READ_BUFFER_SIZE - start);
    let sector_bytes = if length == 0 {
        0
    } else {
        (start + length).next_multiple_of(SECTOR_SIZE)
    };
    (start, length, sector_bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unaligned_read_never_requests_a_third_sector() {
        assert_eq!(read_window(2049, 4096), (1, 4095, 4096));
        assert_eq!(read_window(2047, 4096), (2047, 2049, 4096));
        assert_eq!(read_window(2047, 1), (2047, 1, 2048));
        assert_eq!(read_window(2047, 2), (2047, 2, 4096));
        assert_eq!(read_window(2047, 0), (2047, 0, 0));
        assert_eq!(read_window(2048, 4096), (0, 4096, 4096));
    }
}
