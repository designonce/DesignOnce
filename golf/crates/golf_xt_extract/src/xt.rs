/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use crate::Extracted;
use crate::Format;
use crate::Issue;
use crate::Section;
use crate::SectionEncoding;
use crate::SectionKind;
use crate::StreamKind;
use crate::XtStream;
use crate::section::Budget;

/// How an XT stream is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum XtEncoding {
    /// Text.
    Text,
    /// Big-endian binary, flagged `PS`.
    NeutralBinary,
    /// Binary in the writing machine's byte order, flagged `B`.
    BareBinary,
}

/// What a transmit stream holds, from its header line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum XtGuise {
    /// `TRANSMIT FILE created by ...`: one part.
    Part,
    /// `TRANSMIT FILE (partition) created by ...`.
    Partition,
    /// `TRANSMIT FILE (deltas) created by ...`.
    Deltas,
    /// Any other header line.
    Other,
}

/// What the start of an XT stream says about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct XtHeader {
    /// Whether the stream is text or binary, and its byte order.
    pub encoding: XtEncoding,
    /// What the header line says the stream holds.
    pub guise: XtGuise,
    /// The modeller version line, such as
    /// `: TRANSMIT FILE (partition) created by modeller version 2800209`.
    pub version_line: String,
    /// The number after `modeller version`, such as `2800209`.
    pub modeller_version: Option<String>,
    /// The schema name, such as `SCH_2800209_28002_13006`.
    pub schema: Option<String>,
}

pub(crate) const TEXT_PREAMBLE: &[u8] = b"**ABCDEFGHIJKLMNOPQRSTUVWXYZ";
pub(crate) const END_OF_HEADER: &[u8] = b"**END_OF_HEADER";
/// A header line longer than this is not taken as one.
const MAX_LINE: usize = 1024;

pub(crate) fn sniff(bytes: &[u8]) -> Option<XtEncoding> {
    header(bytes).map(|header| header.encoding).or_else(|| {
        // A text file whose preamble is present but whose header is damaged
        // is still text.
        bytes.starts_with(TEXT_PREAMBLE).then_some(XtEncoding::Text)
    })
}

/// Reads the header at the start of `bytes`, if they start with one.
pub(crate) fn header(bytes: &[u8]) -> Option<XtHeader> {
    let body = after_preamble(bytes)?;
    if let Some(rest) = body.strip_prefix(b"PS") {
        return binary_header(rest, XtEncoding::NeutralBinary, &[Endian::Big]);
    }
    if let Some(rest) = body.strip_prefix(b"B") {
        return binary_header(rest, XtEncoding::BareBinary, &[Endian::Little, Endian::Big]);
    }
    text_header(body)
}

/// The bytes after the optional text preamble, which starts with
/// `**ABCDEFGHIJKLMNOPQRSTUVWXYZ` and ends with the `**END_OF_HEADER` line.
/// Binary files may have it too.
fn after_preamble(bytes: &[u8]) -> Option<&[u8]> {
    if !bytes.starts_with(TEXT_PREAMBLE) {
        return Some(bytes);
    }
    let end = find(bytes, END_OF_HEADER)?;
    let line_end = bytes[end..].iter().position(|&b| b == b'\n')?;
    Some(&bytes[end + line_end + 1..])
}

#[derive(Clone, Copy)]
enum Endian {
    Big,
    Little,
}

impl Endian {
    fn u32(self, bytes: &[u8]) -> Option<usize> {
        let quad: [u8; 4] = bytes.get(..4)?.try_into().ok()?;
        usize::try_from(match self {
            Endian::Big => u32::from_be_bytes(quad),
            Endian::Little => u32::from_le_bytes(quad),
        })
        .ok()
    }
}

/// After the flag (`PS` or `B`), the modeller version line and the schema
/// name, each after a 4-byte length in the file's byte order. (The format
/// reference describes the flag as `PS\0\0` and a 2-byte length, which reads
/// the same bytes.)
fn binary_header(bytes: &[u8], encoding: XtEncoding, orders: &[Endian]) -> Option<XtHeader> {
    orders.iter().find_map(|&endian| {
        let line_len = endian.u32(bytes).filter(|&len| len <= MAX_LINE)?;
        let line =
            ascii(bytes.get(4..4 + line_len)?).filter(|line| line.contains("TRANSMIT FILE"))?;
        let rest = &bytes[4 + line_len..];
        let schema = endian
            .u32(rest)
            .filter(|&len| len <= MAX_LINE)
            .and_then(|len| rest.get(4..4 + len))
            .and_then(ascii)
            .filter(|schema| schema.starts_with("SCH_"));
        Some(described(encoding, line, schema))
    })
}

/// `T`, then the modeller version and schema name as `<length> <text>`, with
/// line breaks not counted.
fn text_header(body: &[u8]) -> Option<XtHeader> {
    let mut chars = body
        .iter()
        .copied()
        .filter(|&b| b != b'\n' && b != b'\r')
        .take(4 * MAX_LINE)
        .skip_while(|b| b.is_ascii_whitespace())
        .peekable();
    if chars.next() != Some(b'T') {
        return None;
    }
    let line = counted_text(&mut chars)
        .and_then(|text| ascii(&text))
        .filter(|line| line.contains("TRANSMIT FILE"))?;
    let schema = counted_text(&mut chars)
        .and_then(|text| ascii(&text))
        .filter(|schema| schema.starts_with("SCH_"));
    Some(described(XtEncoding::Text, line, schema))
}

/// `<decimal length> <that many bytes>`.
fn counted_text(chars: &mut std::iter::Peekable<impl Iterator<Item = u8>>) -> Option<Vec<u8>> {
    let mut len = 0usize;
    let mut digits = 0;
    while let Some(digit) = chars.next_if(u8::is_ascii_digit) {
        len = len
            .checked_mul(10)?
            .checked_add(usize::from(digit - b'0'))?;
        digits += 1;
    }
    if digits == 0 || len > MAX_LINE || chars.next() != Some(b' ') {
        return None;
    }
    let text: Vec<u8> = chars.take(len).collect();
    (text.len() == len).then_some(text)
}

fn described(encoding: XtEncoding, line: String, schema: Option<String>) -> XtHeader {
    let guise = if line.contains("TRANSMIT FILE (partition)") {
        XtGuise::Partition
    } else if line.contains("TRANSMIT FILE (deltas)") {
        XtGuise::Deltas
    } else if line.contains("TRANSMIT FILE created") {
        XtGuise::Part
    } else {
        XtGuise::Other
    };
    let modeller_version = line
        .split_once("modeller version")
        .and_then(|(_, after)| after.split_whitespace().next().map(str::to_string));
    XtHeader {
        encoding,
        guise,
        version_line: line,
        modeller_version,
        schema,
    }
}

fn ascii(bytes: &[u8]) -> Option<String> {
    bytes
        .iter()
        .all(|&b| b == b' ' || b.is_ascii_graphic())
        .then(|| String::from_utf8_lossy(bytes).into_owned())
}

pub(crate) fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// A plain XT file as one section holding one stream.
pub(crate) fn extract_file(format: Format, bytes: &[u8], budget: &mut Budget) -> Extracted {
    let mut extracted = Extracted::new(format);
    let size = bytes.len() as u64;
    let data = match budget.reserve(size) {
        Ok(_) => Some(bytes.to_vec()),
        Err(kind) => {
            extracted.issues.push(Issue {
                section: Some(FILE_SECTION.to_string()),
                kind,
            });
            None
        }
    };
    if let Some(header) = header(bytes) {
        extracted.streams.push(XtStream {
            name: FILE_SECTION.to_string(),
            section: 0,
            offset: 0,
            kind: StreamKind::File,
            configuration: None,
            header,
            size,
            length_known: true,
            data: data.clone(),
        });
    }
    extracted.sections.push(Section {
        name: FILE_SECTION.to_string(),
        kind: SectionKind::Other,
        configuration: None,
        encoding: SectionEncoding::Stored,
        offset: Some(0),
        stored_size: size,
        size,
        data,
    });
    extracted
}

/// The name of the one section and stream of a plain XT file.
pub(crate) const FILE_SECTION: &str = "file";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neutral_binary_header() {
        let line = b": TRANSMIT FILE (partition) created by modeller version 2800209";
        let schema = b"SCH_2800209_28002_13006";
        let mut bytes = b"PS\0\0".to_vec();
        bytes.extend((line.len() as u16).to_be_bytes());
        bytes.extend(line);
        bytes.extend((schema.len() as u32).to_be_bytes());
        bytes.extend(schema);
        bytes.extend([0, 0, 0, 0]);
        let header = header(&bytes).expect("a neutral binary header");
        assert_eq!(header.encoding, XtEncoding::NeutralBinary);
        assert_eq!(header.guise, XtGuise::Partition);
        assert_eq!(header.modeller_version.as_deref(), Some("2800209"));
        assert_eq!(header.schema.as_deref(), Some("SCH_2800209_28002_13006"));
    }

    #[test]
    fn text_header_with_preamble_and_broken_lines() {
        let text = b"**ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz***********\n\
**PART1;MC=x;\n**PART2;SCH=SCH_1200000_12006;USFLD_SIZE=0;\n**PART3;\n\
**END_OF_HEADER*****************************************************************\n\
T51 : TRANSMIT FILE created by modeller version 120000\n017 SCH_1200000_120060 1 2\n";
        let header = header(text).expect("a text header");
        assert_eq!(header.encoding, XtEncoding::Text);
        assert_eq!(header.guise, XtGuise::Part);
        assert_eq!(header.modeller_version.as_deref(), Some("1200000"));
        assert_eq!(header.schema.as_deref(), Some("SCH_1200000_12006"));
    }

    #[test]
    fn bare_binary_header_after_a_text_preamble() {
        let line = b": TRANSMIT FILE created by modeller version 3800185";
        let schema = b"SCH_3700000_36001";
        let mut bytes = b"**ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz****\n\
**END_OF_HEADER*****\nB"
            .to_vec();
        bytes.extend((line.len() as u32).to_le_bytes());
        bytes.extend(line);
        bytes.extend((schema.len() as u32).to_le_bytes());
        bytes.extend(schema);
        let header = header(&bytes).expect("a bare binary header");
        assert_eq!(header.encoding, XtEncoding::BareBinary);
        assert_eq!(header.guise, XtGuise::Part);
        assert_eq!(header.modeller_version.as_deref(), Some("3800185"));
        assert_eq!(header.schema.as_deref(), Some("SCH_3700000_36001"));
        assert_eq!(super::sniff(&bytes), Some(XtEncoding::BareBinary));
    }

    #[test]
    fn other_bytes_have_no_header() {
        for bytes in [
            &b""[..],
            b"PS\0\0",
            b"PS\0\0\xff\xff",
            b"T",
            b"T99999999999999999999 x",
            b"B\x05\0abc",
        ] {
            assert_eq!(header(bytes), None, "{bytes:?}");
        }
    }
}
