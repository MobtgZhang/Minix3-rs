//! Command-line argument parsing utilities

/// Parse key=value pair
pub fn parse_key_value(s: &[u8]) -> Option<(&[u8], &[u8])> {
    for (i, &c) in s.iter().enumerate() {
        if c == b'=' {
            return Some((&s[..i], &s[i + 1..]));
        }
    }
    None
}

/// Parse numeric value
pub fn parse_number(s: &[u8]) -> Option<u64> {
    let mut n: u64 = 0;
    for &c in s {
        if c < b'0' || c > b'9' {
            return None;
        }
        n = n * 10 + (c - b'0') as u64;
    }
    Some(n)
}

/// Skip whitespace
pub fn skip_whitespace(s: &[u8]) -> &[u8] {
    let mut i = 0;
    while i < s.len() && (s[i] == b' ' || s[i] == b'\t') {
        i += 1;
    }
    &s[i..]
}
