/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! What a SolidWorks file says about its configurations and version.

use std::collections::BTreeMap;

use crate::Configuration;
use crate::Extracted;
use crate::SectionKind;
use crate::xt::find;

/// Fills in the configurations and document version from the sections.
pub(crate) fn describe(extracted: &mut Extracted) {
    extracted.document_version = extracted.sections.iter().find_map(|section| {
        let rest = section.name.strip_prefix("_MO_VERSION_")?;
        rest.split('/').next()?.parse().ok()
    });

    let mut configurations: BTreeMap<u32, Configuration> = BTreeMap::new();
    let mut add = |id: u32, name: Option<String>, active: Option<bool>| {
        let entry = configurations.entry(id).or_insert(Configuration {
            id,
            name: None,
            active: false,
        });
        if entry.name.is_none() {
            entry.name = name;
        }
        if let Some(active) = active {
            entry.active = active;
        }
    };
    let ids = extracted
        .sections
        .iter()
        .filter(|section| section.name.starts_with("Contents/"))
        .filter_map(|section| section.configuration);
    ids.for_each(|id| add(id, None, None));

    let data_of = |kind: SectionKind| {
        extracted
            .sections
            .iter()
            .find(|section| section.kind == kind)
            .and_then(|section| section.data.as_deref())
    };
    let listed = data_of(SectionKind::ConfigurationList)
        .map(listed_configurations)
        .unwrap_or_default();
    let headers = data_of(SectionKind::ConfigurationHeaders)
        .map(header_records)
        .unwrap_or_default();
    let listed_active = listed.iter().any(|listed| listed.active == Some(true));
    for listed in listed {
        add(listed.id, listed.name, listed.active);
    }
    // The header's flag is used only when the XML list says nothing, and only
    // when exactly one configuration has it.
    let flagged = headers
        .iter()
        .filter(|header| header.active == Some(true))
        .count();
    for header in headers {
        let active = (!listed_active && flagged == 1).then_some(header.active == Some(true));
        add(header.id, header.name, active);
    }
    extracted.configurations = configurations.into_values().collect();
}

struct Named {
    id: u32,
    name: Option<String>,
    active: Option<bool>,
}

/// The `<swConfiguration>` elements of `swXmlContents/Features`: `swID`,
/// `swName` and `swMostRecentConfiguration="YES"`.
fn listed_configurations(xml: &[u8]) -> Vec<Named> {
    let text = String::from_utf8_lossy(xml);
    text.split("<swConfiguration ")
        .skip(1)
        .filter_map(|element| {
            let element = element.split('>').next()?;
            let id = attribute(element, "swID")?.parse().ok()?;
            let active =
                attribute(element, "swMostRecentConfiguration").map(|value| value == "YES");
            Some(Named {
                id,
                name: attribute(element, "swName"),
                active,
            })
        })
        .collect()
}

fn attribute(element: &str, name: &str) -> Option<String> {
    let prefix = format!("{name}=\"");
    let value = element
        .strip_prefix(&prefix)
        .or_else(|| {
            element
                .split_once(&format!(" {prefix}"))
                .map(|(_, value)| value)
        })?
        .split('"')
        .next()?;
    Some(
        value
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&amp;", "&"),
    )
}

/// The `dmConfigHeader_c` records of `Contents/CMgrHdr2`, taken as: a u32
/// flag (0 or 1, 1 for the active configuration), the name, the
/// configuration id (u32), another u32, then a second name.
fn header_records(data: &[u8]) -> Vec<Named> {
    let strings = cstrings(data);
    strings
        .windows(2)
        .filter(|pair| pair[1].start == pair[0].end + 8 && !pair[0].text.is_empty())
        .filter_map(|pair| {
            let first = &pair[0];
            let id = u32_at(data, first.end)?;
            let flag = first.start.checked_sub(4).and_then(|at| u32_at(data, at))?;
            let active = match flag {
                0 => false,
                1 => true,
                _ => return None,
            };
            Some(Named {
                id,
                name: Some(first.text.clone()),
                active: Some(active),
            })
        })
        .collect()
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

/// A string stored as MFC writes a Unicode `CString`.
pub(crate) struct CString {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) text: String,
}

/// Every `CString` in `data`: `ff fe ff`, a length in UTF-16 units (one
/// byte; `ff` then two bytes; `ffff` then four bytes), then the units.
pub(crate) fn cstrings(data: &[u8]) -> Vec<CString> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(found) = data
        .get(from..)
        .and_then(|rest| find(rest, &[0xff, 0xfe, 0xff]))
    {
        let start = from + found;
        from = start + 1;
        let Some((units, body)) = cstring_length(data, start + 3) else {
            continue;
        };
        let Some(end) = units.checked_mul(2).and_then(|len| body.checked_add(len)) else {
            continue;
        };
        let Some(raw) = data.get(body..end) else {
            continue;
        };
        let units: Vec<u16> = raw
            .chunks_exact(2)
            .map(|unit| u16::from_le_bytes([unit[0], unit[1]]))
            .collect();
        if let Ok(text) = String::from_utf16(&units) {
            out.push(CString { start, end, text });
            from = end;
        }
    }
    out
}

fn cstring_length(data: &[u8], at: usize) -> Option<(usize, usize)> {
    let short = *data.get(at)?;
    if short != 0xff {
        return Some((usize::from(short), at + 1));
    }
    let word = u16::from_le_bytes(data.get(at + 1..at + 3)?.try_into().ok()?);
    if word != 0xffff {
        return Some((usize::from(word), at + 3));
    }
    let long = u32_at(data, at + 3)?;
    Some((usize::try_from(long).ok()?, at + 7))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cstring(text: &str) -> Vec<u8> {
        let units: Vec<u16> = text.encode_utf16().collect();
        let mut out = vec![0xff, 0xfe, 0xff, units.len() as u8];
        out.extend(units.iter().flat_map(|unit| unit.to_le_bytes()));
        out
    }

    #[test]
    fn header_records_give_names_ids_and_flags() {
        let mut data = b"\xff\xff\x01\x00\x13\x00dmConfigMgrHeader_c\x02\x00".to_vec();
        data.extend(b"\xff\xff\x01\x00\x10\x00dmConfigHeader_c");
        data.extend(1u32.to_le_bytes());
        data.extend(cstring("Default"));
        data.extend(0u32.to_le_bytes());
        data.extend(1052u32.to_le_bytes());
        data.extend(cstring("Default"));
        data.extend(b"\xff\xff\xff\xff\x00\x00\x00\x00\x03\x80");
        data.extend(0u32.to_le_bytes());
        data.extend(cstring("Supports"));
        data.extend(2u32.to_le_bytes());
        data.extend(123u32.to_le_bytes());
        data.extend(cstring("Supports"));
        let records: Vec<(u32, Option<String>, Option<bool>)> = header_records(&data)
            .into_iter()
            .map(|named| (named.id, named.name, named.active))
            .collect();
        assert_eq!(
            records,
            [
                (0, Some("Default".to_string()), Some(true)),
                (2, Some("Supports".to_string()), Some(false)),
            ]
        );
    }

    #[test]
    fn listed_configurations_read_the_xml() {
        let xml = concat!(
            r#"<swConfigurationList swObjCount="2">"#,
            r#"<swConfiguration id="1" swName="A &amp; B" swID="0" "#,
            r#"swMostRecentConfiguration="NO"/>"#,
            r#"<swConfiguration swID="2" id="2" swName="Supports" "#,
            r#"swMostRecentConfiguration="YES"/>"#,
            "</swConfigurationList>"
        )
        .as_bytes();
        let listed: Vec<(u32, Option<String>, Option<bool>)> = listed_configurations(xml)
            .into_iter()
            .map(|named| (named.id, named.name, named.active))
            .collect();
        assert_eq!(
            listed,
            [
                (0, Some("A & B".to_string()), Some(false)),
                (2, Some("Supports".to_string()), Some(true)),
            ]
        );
    }
}
