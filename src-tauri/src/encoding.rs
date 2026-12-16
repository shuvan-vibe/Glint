use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum DetectedEncoding {
    #[serde(rename = "UTF-8 (BOM)")]
    Utf8Bom,
    #[serde(rename = "UTF-8")]
    Utf8,
    #[serde(rename = "Windows-1252")]
    Windows1252,
}

/// Exact WHATWG Windows-1252 mapping for bytes 0x80..=0x9F.
const WIN1252_80_9F: [char; 32] = [
    '\u{20AC}', '\u{0081}', '\u{201A}', '\u{0192}', '\u{201E}', '\u{2026}', '\u{2020}', '\u{2021}',
    '\u{02C6}', '\u{2030}', '\u{0160}', '\u{2039}', '\u{0152}', '\u{008D}', '\u{017D}', '\u{008F}',
    '\u{0090}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}', '\u{2013}', '\u{2014}',
    '\u{02DC}', '\u{2122}', '\u{0161}', '\u{203A}', '\u{0153}', '\u{009D}', '\u{017E}', '\u{0178}',
];

/// Detect UTF-8 BOM, valid UTF-8, or fall back to Windows-1252.
/// Returns `(encoding, bom_byte_length)`.
pub fn detect_encoding(sample: &[u8]) -> (DetectedEncoding, usize) {
    if sample.len() >= 3 && sample[0] == 0xEF && sample[1] == 0xBB && sample[2] == 0xBF {
        return (DetectedEncoding::Utf8Bom, 3);
    }

    if is_valid_utf8_prefix(sample) {
        (DetectedEncoding::Utf8, 0)
    } else {
        (DetectedEncoding::Windows1252, 0)
    }
}

/// Checks whether `bytes` is valid UTF-8, tolerating an incomplete multi-byte
/// sequence at the very end of a fixed-size read buffer.
fn is_valid_utf8_prefix(bytes: &[u8]) -> bool {
    match std::str::from_utf8(bytes) {
        Ok(_) => true,
        Err(err) => {
            // If error_len() is None, it means the buffer ended mid-character at the tail.
            err.error_len().is_none()
        }
    }
}

/// Decodes a byte slice according to `encoding`, falling back safely to Windows-1252
/// if a later chunk in a UTF-8 file contains non-UTF-8 bytes.
pub fn decode_bytes(bytes: &[u8], encoding: DetectedEncoding) -> String {
    match encoding {
        DetectedEncoding::Utf8 | DetectedEncoding::Utf8Bom => match std::str::from_utf8(bytes) {
            Ok(s) => s.to_owned(),
            Err(_) => decode_windows_1252(bytes),
        },
        DetectedEncoding::Windows1252 => decode_windows_1252(bytes),
    }
}

pub fn decode_windows_1252(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        if b < 0x80 || b >= 0xA0 {
            out.push(b as char);
        } else {
            out.push(WIN1252_80_9F[(b - 0x80) as usize]);
        }
    }
    out
}

/// Heuristic binary guard: detects NUL bytes in the first 8 KB of a file.
pub fn looks_binary(sample: &[u8]) -> bool {
    let inspect = &sample[..sample.len().min(8192)];
    inspect.contains(&0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_utf8_bom() {
        let data = b"\xEF\xBB\xBFhello,world";
        let (enc, bom) = detect_encoding(data);
        assert_eq!(enc, DetectedEncoding::Utf8Bom);
        assert_eq!(bom, 3);
        assert_eq!(decode_bytes(&data[bom..], enc), "hello,world");
    }

    #[test]
    fn detects_utf8_and_truncated_tail() {
        // 'é' is 0xC3 0xA9; truncate right after 0xC3 at buffer boundary
        let data = b"caf\xC3";
        let (enc, bom) = detect_encoding(data);
        assert_eq!(enc, DetectedEncoding::Utf8);
        assert_eq!(bom, 0);
    }

    #[test]
    fn falls_back_to_windows_1252() {
        // € (0x80), “ (0x93), é (0xE9), ” (0x94)
        let data = b"Price: \x8010 \x93caf\xE9\x94";
        let (enc, bom) = detect_encoding(data);
        assert_eq!(enc, DetectedEncoding::Windows1252);
        assert_eq!(bom, 0);
        assert_eq!(decode_bytes(data, enc), "Price: €10 “café”");
    }

    #[test]
    fn detects_binary_nul_bytes() {
        assert!(looks_binary(b"MZ\x90\x00\x03\x00"));
        assert!(!looks_binary(b"plain text\r\nline 2\t"));
    }
}
