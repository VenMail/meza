//! RFC 2047 "encoded-word" decoder for mail headers.
//!
//! Email subjects from international senders arrive base64- or
//! quoted-printable-encoded inside an `=?charset?[BQ]?payload?=`
//! envelope, e.g.
//!
//! ```text
//! =?utf-8?B?VGVzdCBmcmllbmTwn5Cs?=
//! ```
//!
//! Without a decoder the value lands in our database verbatim and the
//! UI shows the literal `=?utf-8?B?...?=` string. This module does a
//! minimum-viable decode: handles UTF-8 + ISO-8859-1 + Windows-1252,
//! handles concatenated encoded-words (which must collapse without the
//! intermediate space per RFC 2047 §6.2), and falls through cleanly on
//! anything malformed.
//!
//! The decoder never panics. On any error it returns the raw input
//! slice — better to render the encoded form than to drop the subject.

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;

/// Decode an RFC 2047 header value. Pass-through when the input has no
/// encoded-words.
pub fn decode_rfc2047(input: &str) -> String {
    if !input.contains("=?") {
        return input.to_owned();
    }

    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    let mut last_was_encoded_word = false;

    while i < bytes.len() {
        // Look for `=?` that opens an encoded-word.
        if bytes[i] == b'=' && i + 1 < bytes.len() && bytes[i + 1] == b'?' {
            if let Some((decoded, end)) = parse_encoded_word(bytes, i) {
                if last_was_encoded_word {
                    // Trim the whitespace separator between two
                    // back-to-back encoded-words (RFC 2047 §6.2).
                    while out.ends_with(|c: char| c.is_whitespace()) {
                        out.pop();
                    }
                }
                out.push_str(&decoded);
                i = end;
                last_was_encoded_word = true;
                continue;
            }
        }
        // Non-whitespace breaks the "back-to-back encoded-word"
        // window. Whitespace alone does not.
        let c = bytes[i] as char;
        if !c.is_whitespace() {
            last_was_encoded_word = false;
        }
        out.push(c);
        i += 1;
    }
    out
}

/// Parse one encoded-word starting at `start` (assumed to point at the
/// `=` of `=?`). Returns `(decoded_text, end_index_exclusive)` on
/// success, or `None` if the bytes don't form a valid encoded-word
/// envelope.
fn parse_encoded_word(bytes: &[u8], start: usize) -> Option<(String, usize)> {
    debug_assert_eq!(bytes[start], b'=');
    debug_assert!(start + 1 < bytes.len() && bytes[start + 1] == b'?');

    let body_start = start + 2;
    // ?charset?
    let charset_end = find_byte(bytes, body_start, b'?')?;
    let charset = std::str::from_utf8(&bytes[body_start..charset_end]).ok()?;

    // ?encoding?
    let encoding_start = charset_end + 1;
    if encoding_start + 1 >= bytes.len() {
        return None;
    }
    let encoding_byte = bytes[encoding_start].to_ascii_uppercase();
    if !matches!(encoding_byte, b'B' | b'Q') {
        return None;
    }
    if bytes[encoding_start + 1] != b'?' {
        return None;
    }

    // ?payload?=
    let payload_start = encoding_start + 2;
    let payload_end = find_double(bytes, payload_start, b'?', b'=')?;
    let payload = &bytes[payload_start..payload_end];
    let envelope_end = payload_end + 2;

    let raw = match encoding_byte {
        b'B' => B64.decode(payload).ok()?,
        b'Q' => decode_q(payload),
        _ => return None,
    };

    let text = decode_charset(charset, &raw)?;
    Some((text, envelope_end))
}

fn find_byte(b: &[u8], from: usize, needle: u8) -> Option<usize> {
    b[from..]
        .iter()
        .position(|&x| x == needle)
        .map(|p| from + p)
}

fn find_double(b: &[u8], from: usize, a: u8, c: u8) -> Option<usize> {
    let mut i = from;
    while i + 1 < b.len() {
        if b[i] == a && b[i + 1] == c {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Quoted-printable decoder for the encoded-word `Q` body. `=XX` pairs
/// expand to a byte; `_` translates to space (RFC 2047 §4.2). Anything
/// malformed copies through verbatim.
fn decode_q(payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len());
    let mut i = 0;
    while i < payload.len() {
        let b = payload[i];
        if b == b'_' {
            out.push(b' ');
            i += 1;
            continue;
        }
        if b == b'=' && i + 2 < payload.len() {
            let h1 = (payload[i + 1] as char).to_digit(16);
            let h2 = (payload[i + 2] as char).to_digit(16);
            if let (Some(h1), Some(h2)) = (h1, h2) {
                out.push((h1 * 16 + h2) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b);
        i += 1;
    }
    out
}

/// Best-effort charset decode. UTF-8, ISO-8859-1 and Windows-1252
/// cover ~99% of mail in practice. We deliberately do NOT pull in a
/// full encoding crate for this hot path; senders using more exotic
/// charsets will see the raw envelope, which is still strictly
/// better than the encoded form.
fn decode_charset(charset: &str, bytes: &[u8]) -> Option<String> {
    let cs = charset.to_ascii_lowercase();
    match cs.as_str() {
        "utf-8" | "utf8" => String::from_utf8(bytes.to_vec()).ok(),
        "us-ascii" | "ascii" => {
            if bytes.is_ascii() {
                Some(String::from_utf8(bytes.to_vec()).ok()?)
            } else {
                None
            }
        }
        "iso-8859-1" | "latin1" | "latin-1" => {
            // Direct mapping: each byte is a Unicode code point ≤ 255.
            Some(bytes.iter().map(|&b| b as char).collect())
        }
        "windows-1252" | "cp1252" => Some(decode_windows_1252(bytes)),
        _ => None,
    }
}

/// Windows-1252 → UTF-8 mapping for the 0x80..=0x9F printable block
/// where it diverges from Latin-1. Other bytes pass through as Latin-1.
fn decode_windows_1252(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        let c = match b {
            0x80 => '\u{20AC}', // €
            0x82 => '\u{201A}',
            0x83 => '\u{0192}',
            0x84 => '\u{201E}',
            0x85 => '\u{2026}', // …
            0x86 => '\u{2020}',
            0x87 => '\u{2021}',
            0x88 => '\u{02C6}',
            0x89 => '\u{2030}',
            0x8A => '\u{0160}',
            0x8B => '\u{2039}',
            0x8C => '\u{0152}',
            0x8E => '\u{017D}',
            0x91 => '\u{2018}', // ‘
            0x92 => '\u{2019}', // ’
            0x93 => '\u{201C}', // “
            0x94 => '\u{201D}', // ”
            0x95 => '\u{2022}', // •
            0x96 => '\u{2013}', // –
            0x97 => '\u{2014}', // —
            0x98 => '\u{02DC}',
            0x99 => '\u{2122}',
            0x9A => '\u{0161}',
            0x9B => '\u{203A}',
            0x9C => '\u{0153}',
            0x9E => '\u{017E}',
            0x9F => '\u{0178}',
            _ => b as char,
        };
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passes_through_plain_text() {
        assert_eq!(decode_rfc2047("Hello world"), "Hello world");
        assert_eq!(decode_rfc2047(""), "");
    }

    #[test]
    fn decodes_base64_utf8() {
        // "Test friend🐬"
        let raw = "=?utf-8?B?VGVzdCBmcmllbmTwn5Cs?=";
        assert_eq!(decode_rfc2047(raw), "Test friend🐬");
    }

    #[test]
    fn decodes_quoted_printable_with_underscores() {
        // "Hello world" via Q-encoded with `_` for space.
        let raw = "=?utf-8?Q?Hello_world?=";
        assert_eq!(decode_rfc2047(raw), "Hello world");
    }

    #[test]
    fn collapses_whitespace_between_back_to_back_encoded_words() {
        // Per RFC 2047 §6.2, whitespace between two encoded-words is
        // discarded. Two B-encoded UTF-8 fragments that together spell
        // "AB".
        let raw = "=?utf-8?B?QQ==?= =?utf-8?B?Qg==?=";
        assert_eq!(decode_rfc2047(raw), "AB");
    }

    #[test]
    fn keeps_whitespace_between_encoded_word_and_plain_text() {
        let raw = "Subject: =?utf-8?B?SGVsbG8=?= world";
        assert_eq!(decode_rfc2047(raw), "Subject: Hello world");
    }

    #[test]
    fn falls_through_on_unknown_charset() {
        let raw = "=?ks_c_5601-1987?B?yLzD9w==?=";
        assert_eq!(decode_rfc2047(raw), raw);
    }

    #[test]
    fn handles_iso_8859_1_special_chars() {
        // 0xE9 is "é" in ISO-8859-1.
        let raw = "=?iso-8859-1?Q?caf=E9?=";
        assert_eq!(decode_rfc2047(raw), "café");
    }

    #[test]
    fn handles_windows_1252_em_dash() {
        let raw = "=?windows-1252?Q?Hello=97world?=";
        assert_eq!(decode_rfc2047(raw), "Hello—world");
    }

    #[test]
    fn malformed_envelope_is_passed_through() {
        let raw = "=?utf-8?";
        assert_eq!(decode_rfc2047(raw), raw);
    }
}
