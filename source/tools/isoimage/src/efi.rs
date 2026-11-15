//! Reject a wrong-architecture or non-UEFI loader before replacing images.
use std::io;

pub fn validate(bytes: &[u8], arch: &str) -> io::Result<()> {
    let invalid = || {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "expected an EFI application for the selected architecture",
        )
    };
    let word = |offset: usize| -> Option<u16> {
        Some(u16::from_le_bytes(
            bytes.get(offset..offset.checked_add(2)?)?.try_into().ok()?,
        ))
    };
    let machine = match arch {
        "x86_64" => 0x8664,
        "aarch64" => 0xaa64,
        "riscv64" => 0x5064,
        "loongarch64" => 0x6264,
        _ => return Err(invalid()),
    };
    if bytes.get(..2) != Some(b"MZ") {
        return Err(invalid());
    }
    let pe = bytes
        .get(0x3c..0x40)
        .and_then(|data| data.try_into().ok())
        .map(u32::from_le_bytes)
        .ok_or_else(invalid)? as usize;
    let optional = pe.checked_add(24).ok_or_else(invalid)?;
    let optional_size = word(pe.checked_add(20).ok_or_else(invalid)?).ok_or_else(invalid)? as usize;
    let end = optional.checked_add(optional_size).ok_or_else(invalid)?;
    if optional_size < 70 || end > bytes.len()
        || bytes.get(pe..pe.checked_add(4).ok_or_else(invalid)?) != Some(b"PE\0\0")
        || word(pe + 4) != Some(machine)
        || word(optional) != Some(0x20b) // PE32+ (all four targets are 64-bit).
        || word(optional + 68) != Some(10)
    // EFI_APPLICATION subsystem.
    {
        return Err(invalid());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(machine: u16) -> Vec<u8> {
        let mut bytes = vec![0; 256];
        bytes[..2].copy_from_slice(b"MZ");
        bytes[0x3c..0x40].copy_from_slice(&64u32.to_le_bytes());
        bytes[64..68].copy_from_slice(b"PE\0\0");
        bytes[68..70].copy_from_slice(&machine.to_le_bytes());
        bytes[84..86].copy_from_slice(&112u16.to_le_bytes());
        bytes[88..90].copy_from_slice(&0x20bu16.to_le_bytes());
        bytes[156..158].copy_from_slice(&10u16.to_le_bytes());
        bytes
    }

    #[test]
    fn architecture_and_subsystem_must_match() {
        for (arch, machine) in [
            ("x86_64", 0x8664),
            ("aarch64", 0xaa64),
            ("riscv64", 0x5064),
            ("loongarch64", 0x6264),
        ] {
            assert!(validate(&header(machine), arch).is_ok());
        }
        assert!(validate(&header(0x8664), "aarch64").is_err());
        let mut image = header(0x8664);
        image[156..158].copy_from_slice(&3u16.to_le_bytes());
        assert!(validate(&image, "x86_64").is_err());
    }

    #[test]
    fn truncated_and_overflowing_headers_are_rejected() {
        let image = header(0x8664);
        for size in 0..200 {
            assert!(validate(&image[..size], "x86_64").is_err());
        }
        let mut image = image;
        image[0x3c..0x40].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(validate(&image, "x86_64").is_err());
    }
}
