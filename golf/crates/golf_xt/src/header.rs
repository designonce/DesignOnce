/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use crate::error::Issue;
use crate::error::IssueKind;
use crate::value::latin1_fallback;

/// How the node data is encoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Encoding {
    /// Flag `T`.
    Text,
    /// Flag `PS\0\0`: big-endian, IEEE doubles.
    NeutralBinary,
    /// Flag `B`: in the byte order of the machine that wrote it, detected from the data.
    BareBinary,
}

/// What the modeller version string says was transmitted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Guise {
    /// `TRANSMIT FILE created by ...`: one or more parts.
    Part,
    /// `TRANSMIT FILE (partition) created by ...`.
    Partition,
    /// A version string naming deltas.
    Deltas,
    /// Any other version string.
    Other,
}

/// The file's headers: the text keyword block, when present, and the flag sequence with the
/// modeller and schema strings that start the node data.
#[derive(Clone, Debug, PartialEq)]
pub struct Header {
    /// The text keyword header, `None` when the file starts with the node data.
    pub keywords: Option<Keywords>,
    /// How the node data is encoded.
    pub encoding: Encoding,
    /// The modeller version string as written, e.g.
    /// `: TRANSMIT FILE created by modeller version 3101290`.
    pub version_line: String,
    /// What the modeller version string says the file holds.
    pub guise: Guise,
    /// The number after `modeller version`, e.g. 3101290 for Parasolid 31.1.290.
    pub modeller_version: Option<u64>,
    /// The number after `minimum version`, when the string has one.
    pub minimum_version: Option<u64>,
    /// The schema name as written, e.g. `SCH_3101290_31100_13006`.
    pub schema: String,
    /// The numbers in [`schema`](Self::schema); `None` when it does not have the form
    /// [`SchemaName::parse`] reads.
    pub schema_name: Option<SchemaName>,
    /// The number of node types in the writer's schema, present when the schema is embedded.
    pub node_type_count: Option<u16>,
    /// The number of integers of user field after every node.
    pub user_field_size: u32,
}

/// The numbers in a schema name `SCH_<modeller>_<schema>[_<base>]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SchemaName {
    /// The version of the modeller that wrote the file, such as 3101290 for 31.1.290.
    pub modeller: u64,
    /// The schema number, such as 31100.
    pub schema: u32,
    /// The base schema the embedded schema differs from: present when the file embeds its
    /// schema.
    pub base: Option<u32>,
}

impl SchemaName {
    /// Reads `SCH_` followed by two or three numbers separated by `_`; `None` for any other text.
    pub fn parse(name: &str) -> Option<Self> {
        let mut parts = name.strip_prefix("SCH_")?.split('_');
        let modeller = parts.next()?.parse().ok()?;
        let schema = parts.next()?.parse().ok()?;
        let base = match parts.next() {
            Some(base) => Some(base.parse().ok()?),
            None => None,
        };
        parts.next().is_none().then_some(Self {
            modeller,
            schema,
            base,
        })
    }
}

/// The keyword-value pairs of the three parts of the text header, unescaped, in file order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Keywords {
    /// The pairs after `**PART1;`.
    pub part1: Vec<(String, String)>,
    /// The pairs after `**PART2;`.
    pub part2: Vec<(String, String)>,
    /// The pairs after `**PART3;`.
    pub part3: Vec<(String, String)>,
}

impl Keywords {
    /// The first value of a keyword in any part.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.part1
            .iter()
            .chain(&self.part2)
            .chain(&self.part3)
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

/// Reads the keyword block from the bytes before `**END_OF_HEADER`.
pub(crate) fn keywords(block: &[u8], issues: &mut Vec<Issue>) -> Keywords {
    let text: Vec<u8> = block
        .iter()
        .copied()
        .filter(|&byte| byte != b'\n' && byte != b'\r')
        .collect();
    let find = |marker: &[u8]| {
        text.windows(marker.len())
            .position(|window| window == marker)
    };
    let markers = [&b"**PART1;"[..], b"**PART2;", b"**PART3;"];
    let starts: Vec<Option<usize>> = markers.iter().map(|marker| find(marker)).collect();
    let part = |which: usize| -> Vec<(String, Option<String>)> {
        let Some(start) = starts.get(which).copied().flatten() else {
            return Vec::new();
        };
        let start = start + markers.get(which).map_or(0, |marker| marker.len());
        let end = starts
            .iter()
            .skip(which + 1)
            .flatten()
            .copied()
            .find(|&end| end >= start)
            .unwrap_or(text.len());
        pairs(text.get(start..end).unwrap_or_default())
    };
    let parsed = [part(0), part(1), part(2)];
    let [part1, part2, part3] = parsed.map(|pairs| {
        pairs
            .into_iter()
            .filter_map(|(key, value)| match value {
                Some(value) => Some((key, value)),
                None => {
                    issues.push(Issue {
                        kind: IssueKind::HeaderKeyword,
                        index: None,
                        message: format!("header keyword {key:?} has no '='"),
                    });
                    None
                }
            })
            .collect()
    });
    Keywords {
        part1,
        part2,
        part3,
    }
}

/// Splits `NAME=VALUE;` items at unescaped semicolons and unescapes the values. A run of `*`
/// ends the items, as before the next part's marker.
fn pairs(text: &[u8]) -> Vec<(String, Option<String>)> {
    let mut items = Vec::new();
    let mut current = Vec::new();
    let mut bytes = text.iter().copied();
    while let Some(byte) = bytes.next() {
        match byte {
            b'^' => match bytes.next() {
                Some(b'n') => current.push(b'\n'),
                Some(b'_') => current.push(b' '),
                Some(other) => current.push(other),
                None => current.push(b'^'),
            },
            b';' => items.push(std::mem::take(&mut current)),
            _ => current.push(byte),
        }
    }
    if current.iter().any(|&byte| byte != b'*' && byte != b' ') {
        items.push(current);
    }
    items
        .into_iter()
        .filter(|item| !item.is_empty())
        .map(|item| {
            let text = latin1_fallback(&item).into_owned();
            match text.split_once('=') {
                Some((key, value)) => (key.trim().to_string(), Some(value.to_string())),
                None => (text, None),
            }
        })
        .collect()
}

/// Reads the guise and version numbers from a modeller version string.
pub(crate) fn version_line(line: &str) -> (Guise, Option<u64>, Option<u64>) {
    let number_after = |marker: &str| {
        let at = line.find(marker)? + marker.len();
        let digits: String = line
            .get(at..)?
            .trim_start()
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        digits.parse().ok()
    };
    let guise = if !line.contains("TRANSMIT FILE") {
        Guise::Other
    } else if line.contains("(partition)") {
        Guise::Partition
    } else if line.contains("delta") {
        Guise::Deltas
    } else if line.contains("TRANSMIT FILE created") {
        Guise::Part
    } else {
        Guise::Other
    };
    (
        guise,
        number_after("modeller version"),
        number_after("minimum version"),
    )
}
