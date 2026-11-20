//! Streaming gzip framing over raw DEFLATE.

extern crate alloc;

use alloc::boxed::Box;
use crc32fast::Hasher;
use miniz_oxide::deflate::{core::CompressorOxide, stream::deflate};
use miniz_oxide::inflate::stream::{inflate, InflateState};
use miniz_oxide::{DataFormat, MZFlush, MZStatus};

const CHUNK: usize = 4096;
const HEADER: [u8; 10] = [0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 3];
const TRUNCATED: &str = "unexpected end of gzip stream";

pub type CodecResult<T> = Result<T, &'static str>;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Sizes {
    pub compressed: u64,
    pub uncompressed: u64,
}

pub fn compress(
    level: u8,
    mut read: impl FnMut(&mut [u8]) -> CodecResult<usize>,
    mut write: impl FnMut(&[u8]) -> CodecResult<()>,
) -> CodecResult<Sizes> {
    let mut state = Box::<CompressorOxide>::default();
    state.set_format_and_level(DataFormat::Raw, level);
    let mut input = [0; CHUNK];
    let mut output = [0; CHUNK];
    let mut hash = Hasher::new();
    let mut sizes = Sizes::default();
    let mut header = HEADER;
    header[8] = match level {
        1 => 4,
        9 => 2,
        _ => 0,
    };
    write(&header)?;
    sizes.compressed += header.len() as u64;

    loop {
        let count = read(&mut input)?;
        let mut bytes = input.get(..count).ok_or("invalid input length")?;
        let flush = if count == 0 {
            MZFlush::Finish
        } else {
            MZFlush::None
        };
        hash.update(bytes);
        sizes.uncompressed += count as u64;
        loop {
            let result = deflate(&mut state, bytes, &mut output, flush);
            let status = result.status.map_err(|_| "DEFLATE compression failed")?;
            write(&output[..result.bytes_written])?;
            sizes.compressed += result.bytes_written as u64;
            bytes = &bytes[result.bytes_consumed..];
            if status == MZStatus::StreamEnd {
                let mut trailer = [0; 8];
                trailer[..4].copy_from_slice(&hash.finalize().to_le_bytes());
                trailer[4..].copy_from_slice(&(sizes.uncompressed as u32).to_le_bytes());
                write(&trailer)?;
                sizes.compressed += trailer.len() as u64;
                return Ok(sizes);
            }
            if bytes.is_empty() && flush == MZFlush::None {
                break;
            }
            if result.bytes_consumed == 0 && result.bytes_written == 0 {
                return Err("DEFLATE compression made no progress");
            }
        }
    }
}

struct Input<R> {
    read: R,
    bytes: [u8; CHUNK],
    start: usize,
    end: usize,
    consumed: u64,
}

impl<R: FnMut(&mut [u8]) -> CodecResult<usize>> Input<R> {
    fn available(&mut self) -> CodecResult<&[u8]> {
        if self.start == self.end {
            self.end = (self.read)(&mut self.bytes)?;
            self.start = 0;
        }
        self.bytes
            .get(self.start..self.end)
            .ok_or("invalid input length")
    }

    fn advance(&mut self, count: usize) {
        self.start += count;
        self.consumed += count as u64;
    }

    fn byte(&mut self) -> CodecResult<u8> {
        let byte = *self.available()?.first().ok_or(TRUNCATED)?;
        self.advance(1);
        Ok(byte)
    }

    fn array<const SIZE: usize>(&mut self) -> CodecResult<[u8; SIZE]> {
        let mut bytes = [0; SIZE];
        for byte in &mut bytes {
            *byte = self.byte()?;
        }
        Ok(bytes)
    }

    fn header(&mut self) -> CodecResult<()> {
        let header = self.array::<10>()?;
        let flags = header[3];
        if header[..3] != HEADER[..3] || flags & 0xe0 != 0 {
            return Err("invalid gzip header");
        }
        let mut hash = Hasher::new();
        hash.update(&header);
        if flags & 4 != 0 {
            let length = self.array::<2>()?;
            hash.update(&length);
            for _ in 0..u16::from_le_bytes(length) {
                hash.update(&[self.byte()?]);
            }
        }
        for flag in [8, 16] {
            if flags & flag != 0 {
                loop {
                    let byte = self.byte()?;
                    hash.update(&[byte]);
                    if byte == 0 {
                        break;
                    }
                }
            }
        }
        if flags & 2 != 0 && u16::from_le_bytes(self.array()?) != hash.finalize() as u16 {
            return Err("gzip header checksum mismatch");
        }
        Ok(())
    }
}

pub fn decompress(
    read: impl FnMut(&mut [u8]) -> CodecResult<usize>,
    mut write: impl FnMut(&[u8]) -> CodecResult<()>,
) -> CodecResult<Sizes> {
    let mut input = Input {
        read,
        bytes: [0; CHUNK],
        start: 0,
        end: 0,
        consumed: 0,
    };
    let mut state = InflateState::new_boxed(DataFormat::Raw);
    let mut output = [0; CHUNK];
    let mut sizes = Sizes::default();
    loop {
        input.header()?;
        let mut hash = Hasher::new();
        let mut member_size = 0u64;
        loop {
            let bytes = input.available()?;
            let flush = if bytes.is_empty() {
                MZFlush::Finish
            } else {
                MZFlush::None
            };
            let result = inflate(&mut state, bytes, &mut output, flush);
            let status = result.status.map_err(|_| {
                if flush == MZFlush::Finish {
                    TRUNCATED
                } else {
                    "invalid DEFLATE data"
                }
            })?;
            input.advance(result.bytes_consumed);
            let decoded = &output[..result.bytes_written];
            hash.update(decoded);
            write(decoded)?;
            member_size += decoded.len() as u64;
            if status == MZStatus::StreamEnd {
                break;
            }
            if result.bytes_consumed == 0 && result.bytes_written == 0 {
                return Err(TRUNCATED);
            }
        }
        let crc = u32::from_le_bytes(input.array()?);
        let size = u32::from_le_bytes(input.array()?);
        if crc != hash.finalize() || size != member_size as u32 {
            return Err("gzip data checksum or size mismatch");
        }
        sizes.uncompressed += member_size;
        if input.available()?.is_empty() {
            sizes.compressed = input.consumed;
            return Ok(sizes);
        }
        state.reset(DataFormat::Raw);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::{vec, vec::Vec};

    const EXTERNAL: &[u8] = &[
        31, 139, 8, 0, 0, 0, 0, 0, 2, 3, 75, 173, 40, 73, 45, 202, 75, 204, 81, 72, 175, 202, 44,
        80, 72, 203, 172, 40, 41, 45, 74, 229, 2, 0, 58, 18, 2, 41, 22, 0, 0, 0,
    ];
    const TEXT: &[u8] = b"external gzip fixture\n";

    fn reader(
        mut input: &[u8],
        fragment: usize,
    ) -> impl FnMut(&mut [u8]) -> CodecResult<usize> + '_ {
        move |buffer| {
            let count = input.len().min(buffer.len()).min(fragment);
            buffer[..count].copy_from_slice(&input[..count]);
            input = &input[count..];
            Ok(count)
        }
    }

    fn encode(input: &[u8], level: u8) -> Vec<u8> {
        let mut encoded = Vec::new();
        let sizes = compress(level, reader(input, CHUNK), |bytes| {
            encoded.extend_from_slice(bytes);
            Ok(())
        })
        .unwrap();
        assert_eq!(sizes.compressed, encoded.len() as u64);
        assert_eq!(sizes.uncompressed, input.len() as u64);
        encoded
    }

    fn decode(input: &[u8], fragment: usize) -> CodecResult<Vec<u8>> {
        let mut decoded = Vec::new();
        let sizes = decompress(reader(input, fragment), |bytes| {
            decoded.extend_from_slice(bytes);
            Ok(())
        })?;
        assert_eq!(sizes.compressed, input.len() as u64);
        assert_eq!(sizes.uncompressed, decoded.len() as u64);
        Ok(decoded)
    }

    #[test]
    fn decodes_external_and_concatenated_members() {
        assert_eq!(decode(EXTERNAL, 1).unwrap(), TEXT);
        let concatenated = [EXTERNAL, &encode(b"", 6), EXTERNAL].concat();
        assert_eq!(decode(&concatenated, 7).unwrap(), [TEXT, TEXT].concat());
    }

    #[test]
    fn validates_optional_fields_and_header_checksum() {
        let mut archive = EXTERNAL[..10].to_vec();
        archive[3] = 31;
        archive.extend_from_slice(b"\x03\x00abcname\0comment\0");
        let crc = crc32fast::hash(&archive) as u16;
        archive.extend_from_slice(&crc.to_le_bytes());
        archive.extend_from_slice(&EXTERNAL[10..]);
        assert_eq!(decode(&archive, 3).unwrap(), TEXT);
        archive[4] ^= 1;
        assert_eq!(
            decode(&archive, CHUNK),
            Err("gzip header checksum mismatch")
        );
    }

    #[test]
    fn rejects_corrupt_and_incomplete_members() {
        for end in 0..EXTERNAL.len() {
            assert!(decode(&EXTERNAL[..end], 5).is_err());
        }
        for index in [EXTERNAL.len() - 8, EXTERNAL.len() - 4] {
            let mut corrupted = EXTERNAL.to_vec();
            corrupted[index] ^= 0xff;
            assert_eq!(
                decode(&corrupted, CHUNK),
                Err("gzip data checksum or size mismatch")
            );
        }
    }

    #[test]
    fn encodes_empty_compressible_and_incompressible_streams() {
        assert_eq!(decode(&encode(b"", 6), CHUNK).unwrap(), b"");
        let repeated = vec![b'z'; 100_000];
        let compressed = encode(&repeated, 9);
        assert!(compressed.len() < repeated.len() / 10);
        assert_eq!(decode(&compressed, 11).unwrap(), repeated);

        let mut state = 11u32;
        let random: Vec<_> = (0..95_678)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                state as u8
            })
            .collect();
        assert_eq!(decode(&encode(&random, 1), 117).unwrap(), random);
    }
}
