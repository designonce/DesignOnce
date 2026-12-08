/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Schemas other than the base that files use without embedding them.
//!
//! Each is the list of node types whose definition differs from `SCH_13006`,
//! in the reference's schema file format: a node line
//! `<code> <NAME>; <description>; 1 <field count> <variable 1/0>`, then a line
//! `<name>; <type>; <transmit 1/0> <class> <element count>` per field. Lines
//! starting with `#` are comments.

use std::borrow::Cow;
use std::sync::OnceLock;

use crate::schema::FieldDef;
use crate::schema::FieldType;
use crate::schema::NodeDef;

/// Schema numbers with their text, in the format above.
const SCHEMAS: &[(u32, &str)] = &[
    (9008, include_str!("schemas/sch_9008.txt")),
    (10004, include_str!("schemas/sch_10004.txt")),
    (11004, include_str!("schemas/sch_11004.txt")),
    (12006, include_str!("schemas/sch_12006.txt")),
    (14000, include_str!("schemas/sch_14000.txt")),
    (15102, include_str!("schemas/sch_15102.txt")),
    (16004, include_str!("schemas/sch_16004.txt")),
    (16100, include_str!("schemas/sch_16100.txt")),
    (17106, include_str!("schemas/sch_17106.txt")),
    (18106, include_str!("schemas/sch_18106.txt")),
    (19008, include_str!("schemas/sch_19008.txt")),
    (20000, include_str!("schemas/sch_20000.txt")),
    (25001, include_str!("schemas/sch_25001.txt")),
    (26105, include_str!("schemas/sch_26105.txt")),
    (28002, include_str!("schemas/sch_28002.txt")),
    (28101, include_str!("schemas/sch_28101.txt")),
    (30000, include_str!("schemas/sch_30000.txt")),
    (30100, include_str!("schemas/sch_30100.txt")),
    (31001, include_str!("schemas/sch_31001.txt")),
    (31100, include_str!("schemas/sch_31100.txt")),
    (32001, include_str!("schemas/sch_32001.txt")),
    (33103, include_str!("schemas/sch_33103.txt")),
    (34001, include_str!("schemas/sch_34001.txt")),
    (34101, include_str!("schemas/sch_34101.txt")),
    (35002, include_str!("schemas/sch_35002.txt")),
    (35102, include_str!("schemas/sch_35102.txt")),
    (36001, include_str!("schemas/sch_36001.txt")),
    (37102, include_str!("schemas/sch_37102.txt")),
    (38101, include_str!("schemas/sch_38101.txt")),
];

/// The node types of a schema that differ from `SCH_13006`, for a schema number files use
/// without an embedded description.
pub(crate) fn schema(number: u32) -> Option<&'static [NodeDef]> {
    static PARSED: OnceLock<Vec<(u32, Vec<NodeDef>)>> = OnceLock::new();
    PARSED
        .get_or_init(|| {
            SCHEMAS
                .iter()
                .map(|&(number, text)| (number, parse(text).unwrap_or_default()))
                .collect()
        })
        .iter()
        .find(|(known, _)| *known == number)
        .map(|(_, defs)| defs.as_slice())
}

/// Node types of the base schema `SCH_13006` that the XT Format Reference does not document, which
/// partition and deltas files use unchanged from the base.
pub(crate) fn undocumented_base(code: u16) -> Option<&'static NodeDef> {
    static PARSED: OnceLock<Vec<NodeDef>> = OnceLock::new();
    PARSED
        .get_or_init(|| {
            parse(include_str!("schemas/sch_13006_undocumented.txt")).unwrap_or_default()
        })
        .iter()
        .find(|def| def.code == code)
}

/// Node types the July 2022 reference documents, for files without an embedded schema whose
/// known schema lacks them.
pub(crate) fn documented(code: u16) -> Option<&'static NodeDef> {
    static PARSED: OnceLock<Vec<NodeDef>> = OnceLock::new();
    PARSED
        .get_or_init(|| parse(include_str!("schemas/sch_documented.txt")).unwrap_or_default())
        .iter()
        .find(|def| def.code == code)
}

/// The schema numbers, other than the base, for which the crate has definitions to read files
/// that do not embed their schema.
pub fn known_schemas() -> impl Iterator<Item = u32> {
    SCHEMAS.iter().map(|&(number, _)| number)
}

/// A line of schema text that could not be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BadLine {
    pub line: usize,
    pub text: String,
}

/// Reads schema text in the format of this module's documentation.
pub(crate) fn parse(text: &str) -> Result<Vec<NodeDef>, BadLine> {
    let mut defs = Vec::new();
    let mut lines = text
        .lines()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty() && !line.starts_with('#'));
    while let Some((at, line)) = lines.next() {
        let bad = |at: usize, line: &str| BadLine {
            line: at + 1,
            text: line.to_string(),
        };
        let (code, name, description, count) = node_line(line).ok_or_else(|| bad(at, line))?;
        let fields = (0..count)
            .map(|_| {
                let (at, line) = lines.next().ok_or_else(|| bad(at, line))?;
                field_line(line).ok_or_else(|| bad(at, line))
            })
            .collect::<Result<Vec<_>, _>>()?;
        defs.push(NodeDef {
            code,
            name: Cow::Owned(name.to_string()),
            description: Cow::Owned(description.to_string()),
            fields: Cow::Owned(fields),
        });
    }
    Ok(defs)
}

/// `<code> <NAME>; <description>; 1 <field count> <variable>`
fn node_line(line: &str) -> Option<(u16, &str, &str, usize)> {
    let mut parts = line.split(';');
    let (code, name) = parts.next()?.trim().split_once(' ')?;
    let description = parts.next()?.trim();
    let mut numbers = parts.next()?.split_whitespace();
    let _transmit = numbers.next()?;
    let count = numbers.next()?.parse().ok()?;
    Some((code.parse().ok()?, name.trim(), description, count))
}

/// `<name>; <type>; <transmit> <class> <element count>`
fn field_line(line: &str) -> Option<FieldDef> {
    let mut parts = line.split(';');
    let name = parts.next()?.trim();
    let ty = match parts.next()?.trim().as_bytes() {
        [code] => FieldType::from_code(*code)?,
        _ => return None,
    };
    let mut numbers = parts.next()?.split_whitespace();
    let transmit = match numbers.next()? {
        "1" => true,
        "0" => false,
        _ => return None,
    };
    let class = numbers.next()?.parse().ok()?;
    let n_elts = numbers.next()?.parse().ok()?;
    Some(FieldDef {
        name: Cow::Owned(name.to_string()),
        ty,
        class,
        n_elts,
        transmit,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_known_schema_parses_with_unique_sorted_codes() {
        for &(number, text) in SCHEMAS {
            let defs = parse(text).unwrap_or_else(|bad| panic!("schema {number}: {bad:?}"));
            assert!(
                defs.windows(2).all(|pair| pair[0].code < pair[1].code),
                "schema {number}'s node types are not in increasing order"
            );
        }
    }

    #[test]
    fn the_part_list_is_documented_for_schemas_that_lack_it() {
        let def = documented(176).expect("PART_XMT_BLOCK is documented");
        assert_eq!(def.name, "PART_XMT_BLOCK");
        assert!(def.is_variable());
        assert_eq!(def.position("entries"), Some(5));
        assert!(schema(32001).is_some_and(|defs| defs.iter().all(|d| d.code != 176)));
    }

    #[test]
    fn parse_reads_the_reference_format() {
        let defs =
            parse("# a comment\n29 POINT; Point; 1 2 0\nnode_id; d; 1 0 0\nnext; p; 1 29 0\n")
                .expect("the reference's own example format reads");
        assert_eq!(defs.len(), 1);
        assert_eq!(defs[0].code, 29);
        assert_eq!(defs[0].fields[1].class, 29);
        assert_eq!(defs[0].fields[1].ty, FieldType::Pointer);
    }
}
