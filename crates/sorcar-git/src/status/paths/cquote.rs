//! Decoder for paths quoted by Git's C-style path quoting.

/// Decode a Git C-quoted path, including octal UTF-8 byte escapes.
///
/// Unquoted paths pass through unchanged. Invalid escaped UTF-8 is represented with replacement
/// characters because this API exposes paths as Rust strings.
pub fn decode_git_c_quoted_path(value: &str) -> String {
    let bytes = value.as_bytes();
    if bytes.len() < 2 || bytes[0] != b'"' || bytes[bytes.len() - 1] != b'"' {
        return value.to_owned();
    }
    let mut decoded = Vec::new();
    let mut i = 1;
    while i + 1 < bytes.len() {
        let byte = bytes[i];
        i += 1;
        if byte != b'\\' {
            decoded.push(byte);
            continue;
        }
        if i + 1 > bytes.len() {
            break;
        }
        let escaped = bytes[i];
        i += 1;
        match escaped {
            b'a' => decoded.push(7),
            b'b' => decoded.push(8),
            b'f' => decoded.push(12),
            b'n' => decoded.push(b'\n'),
            b'r' => decoded.push(b'\r'),
            b't' => decoded.push(b'\t'),
            b'v' => decoded.push(11),
            b'\\' | b'"' => decoded.push(escaped),
            b'0'..=b'7' => {
                let mut digits = vec![escaped];
                while i + 1 < bytes.len() && digits.len() < 3 && (b'0'..=b'7').contains(&bytes[i]) {
                    digits.push(bytes[i]);
                    i += 1;
                }
                let mut octets = Vec::new();
                loop {
                    let number = std::str::from_utf8(&digits)
                        .ok()
                        .and_then(|s| u8::from_str_radix(s, 8).ok())
                        .unwrap_or(0);
                    octets.push(number);
                    if i + 2 >= bytes.len()
                        || bytes[i] != b'\\'
                        || !(b'0'..=b'7').contains(&bytes[i + 1])
                    {
                        break;
                    }
                    i += 1;
                    digits.clear();
                    digits.push(bytes[i]);
                    i += 1;
                    while i + 1 < bytes.len()
                        && digits.len() < 3
                        && (b'0'..=b'7').contains(&bytes[i])
                    {
                        digits.push(bytes[i]);
                        i += 1;
                    }
                }
                decoded.extend(octets);
            }
            other => decoded.push(other),
        }
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn git_001_decodes_quoted_control_and_escape_characters() {
        assert_eq!(
            decode_git_c_quoted_path("\"tab\\tline\\nquote\\\"\\\\end\""),
            "tab\tline\nquote\"\\end"
        );
    }

    #[test]
    fn git_001_decodes_octal_utf8_sequences() {
        assert_eq!(
            decode_git_c_quoted_path("\"\\303\\251 dir/\\303\\274.txt\""),
            "é dir/ü.txt"
        );
    }

    #[test]
    fn git_001_preserves_utf8_inside_quoted_paths() {
        assert_eq!(decode_git_c_quoted_path("\"é dir/ü.txt\""), "é dir/ü.txt");
    }
}
