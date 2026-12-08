/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Part 21 string escapes.

/// Decodes a string's contents (between its quotes, with `''` still doubled):
/// `''` is a quote, `\\` a backslash, `\X2\…\X0\` UTF-16 and `\X4\…\X0\` UTF-32
/// code units in hex, `\X\hh` one Latin-1 byte, and `\S\c` the character `c`
/// with its top bit set. Code-page directives (`\PA\`) are dropped. Each byte
/// that is not part of valid UTF-8 is read as Latin-1.
pub(crate) fn decode(raw: &[u8]) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut i = 0;
    let latin1 = |b: u8| char::from(b);
    while i < raw.len() {
        let rest = &raw[i..];
        if rest.starts_with(b"''") {
            out.push('\'');
            i += 2;
        } else if rest.starts_with(b"\\\\") {
            out.push('\\');
            i += 2;
        } else if rest.starts_with(b"\\X2\\") || rest.starts_with(b"\\X4\\") {
            let width = if rest[2] == b'2' { 4 } else { 8 };
            let body = &rest[4..];
            let end = find(body, b"\\X0\\").unwrap_or(body.len());
            let units: Vec<u32> = body[..end]
                .chunks(width)
                .filter_map(|c| u32::from_str_radix(core::str::from_utf8(c).ok()?, 16).ok())
                .collect();
            match width {
                4 => {
                    let units: Vec<u16> = units.iter().map(|&u| u as u16).collect();
                    out.extend(char::decode_utf16(units).map(|c| c.unwrap_or('\u{fffd}')));
                }
                _ => out.extend(
                    units
                        .iter()
                        .map(|&u| char::from_u32(u).unwrap_or('\u{fffd}')),
                ),
            }
            i += 4 + (end + 4).min(body.len());
        } else if rest.starts_with(b"\\X\\") && rest.len() >= 5 {
            match core::str::from_utf8(&rest[3..5])
                .ok()
                .and_then(|h| u8::from_str_radix(h, 16).ok())
            {
                Some(b) => out.push(latin1(b)),
                None => out.push('\u{fffd}'),
            }
            i += 5;
        } else if rest.starts_with(b"\\S\\''") {
            // A quote is doubled inside a string.
            out.push(latin1(b'\'' | 0x80));
            i += 5;
        } else if rest.starts_with(b"\\S\\") && rest.len() >= 4 {
            out.push(latin1(rest[3] | 0x80));
            i += 4;
        } else if rest.len() >= 4 && rest[0] == b'\\' && rest[1] == b'P' && rest[3] == b'\\' {
            i += 4;
        } else {
            // Copy up to the next escape or quote, as UTF-8 if it is.
            let len = rest
                .iter()
                .position(|&b| b == b'\\' || b == b'\'')
                .map_or(rest.len(), |p| p.max(1));
            let run = &rest[..len];
            for chunk in run.utf8_chunks() {
                out.push_str(chunk.valid());
                out.extend(chunk.invalid().iter().map(|&b| latin1(b)));
            }
            i += len;
        }
    }
    out
}

pub(crate) fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}
