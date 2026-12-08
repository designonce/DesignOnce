/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The colours SolidWorks assigns to the part, its bodies, its features and its faces in the
//! display state of `ThirdPtyStore/VisualStates`.

use std::ops::Range;

use golf_xt_extract::Extracted;

use crate::archive::read_cstring;
use crate::archive::u16_at;
use crate::archive::u32_at;

const SECTION: &str = "ThirdPtyStore/VisualStates";

/// The start of a new-class declaration with schema 1: `ff ff 01 00`, then the u16 name length
/// and the name.
const CLASS_MARKER: [u8; 4] = [0xFF, 0xFF, 0x01, 0x00];

/// Longest class name read in a declaration.
const MAX_CLASS_NAME: usize = 128;

/// An appearance record: a u32 prelude, the feature id, the feature's time stamp, the u32 values
/// 1, 1 and 2, `07 80 01 00 00 00`, `09 80`, then the colour as u32 `0x00BBGGRR`.
const RECORD_LEN: usize = 36;
const RECORD_FEATURE: usize = 4;
const RECORD_STAMP: usize = 8;
const RECORD_SELECTORS: [(usize, u32); 3] = [(12, 1), (16, 1), (20, 2)];
const RECORD_PREFIX: usize = 24;
const RECORD_PREFIX_VALUE: [u8; 8] = [0x07, 0x80, 0x01, 0x00, 0x00, 0x00, 0x09, 0x80];
const RECORD_COLOUR: usize = 32;

/// The bodies of the property attribute that marks a part's appearance.
const PROPERTY_ATTRIBUTE: [&[u8]; 2] = [&[1, 0, 0, 0], &[1, 0, 0, 0, 0, 0]];

/// The classes before a part's `moVisualProperties_c`, nearest first, in each order seen.
const PART_SEQUENCES: [&[&str]; 3] = [
    &[
        "visStateVisualPropertiesAttribute_c",
        "moUnitComponent_c",
        "moCompHolder_c",
    ],
    &[
        "visStateVisualStateAttribute_c",
        "visStateVisualPropertiesAttribute_c",
        "moUnitComponent_c",
        "moCompHolder_c",
    ],
    &[
        "moCompHolder_c",
        "visStateVisualStateAttribute_c",
        "visStateVisualPropertiesAttribute_c",
        "moUnitComponent_c",
    ],
];

/// A colour assigned in the display state of the configuration `golf_xt_extract` names active.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Appearance {
    /// What the colour applies to.
    pub target: AppearanceTarget,
    /// Red, green and blue from 0 to 255.
    pub colour: [u8; 3],
}

/// What an [`Appearance`] colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppearanceTarget {
    /// Every face of the part.
    Part,
    /// The faces of the body whose `ATOM_ID_2001` attribute holds this one integer; `None` when
    /// the record's body could not be read.
    Body(Option<u32>),
    /// The faces whose `FACE_ID_2001` attribute holds this feature id and time stamp as its
    /// second and third integers.
    Feature {
        /// The id of the feature that made the faces.
        feature_id: u32,
        /// The time stamp that [`EntityAttributes::face_id`](crate::EntityAttributes::face_id)
        /// also reads.
        stamp: u32,
    },
    /// A face, by a reference this crate does not resolve.
    Face,
}

impl AppearanceTarget {
    /// Higher levels take precedence: part 1, body 2, feature 3, face 4.
    pub fn level(&self) -> u8 {
        match self {
            Self::Part => 1,
            Self::Body(_) => 2,
            Self::Feature { .. } => 3,
            Self::Face => 4,
        }
    }
}

/// The appearances of the display states whose key names the active configuration.
pub fn appearances(extracted: &Extracted) -> Vec<Appearance> {
    extracted
        .sections
        .iter()
        .filter(|s| s.name.eq_ignore_ascii_case(SECTION))
        .filter_map(|s| s.data.as_deref())
        .filter(|data| names_active_configuration(extracted, data))
        .flat_map(section_appearances)
        .collect()
}

struct Class<'a> {
    name: &'a str,
    content: Range<usize>,
}

/// Every new-class declaration of schema 1, with the bytes up to the next one.
fn classes(data: &[u8]) -> Vec<Class<'_>> {
    let declared: Vec<(usize, &str)> = data
        .windows(CLASS_MARKER.len())
        .enumerate()
        .filter(|&(_, w)| w == CLASS_MARKER)
        .filter_map(|(at, _)| {
            let len = usize::from(u16_at(data, at + 4)?);
            if !(1..=MAX_CLASS_NAME).contains(&len) {
                return None;
            }
            let name = data.get(at + 6..at + 6 + len)?;
            name.iter()
                .all(|&b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                .then(|| std::str::from_utf8(name).ok())
                .flatten()
                .map(|name| (at, name))
        })
        .collect();
    declared
        .iter()
        .enumerate()
        .map(|(i, &(at, name))| Class {
            name,
            content: at + 6 + name.len()..declared.get(i + 1).map_or(data.len(), |next| next.0),
        })
        .collect()
}

/// Whether the section's one state key is `<configuration>_<display state>` (the configuration
/// name may be in angle brackets) for exactly one configuration, and that one is active.
fn names_active_configuration(extracted: &Extracted, data: &[u8]) -> bool {
    let keys: Vec<String> = classes(data)
        .iter()
        .filter(|c| c.name == "visStateKeyData_c")
        .flat_map(|c| {
            c.content
                .clone()
                .filter_map(|at| read_cstring(data, at).map(|(text, _)| text))
        })
        .filter(|key| !key.is_empty())
        .collect();
    let [key] = keys.as_slice() else {
        return false;
    };
    let names = |name: &str| {
        [format!("{name}_"), format!("<{name}>_")]
            .iter()
            .any(|prefix| {
                key.strip_prefix(prefix.as_str())
                    .is_some_and(|state| !state.is_empty())
            })
    };
    let matching: Vec<_> = extracted
        .configurations
        .iter()
        .filter(|c| c.name.as_deref().is_some_and(names))
        .collect();
    matches!(matching.as_slice(), [only] if only.active)
}

fn section_appearances(data: &[u8]) -> Vec<Appearance> {
    let classes = classes(data);
    let mut out = Vec::new();
    for (index, class) in classes.iter().enumerate() {
        if class.name == "moVisualProperties_c"
            && let Some(colour) = part_definition(data, &classes[..index], class)
        {
            out.push(Appearance {
                target: AppearanceTarget::Part,
                colour,
            });
        }
        let target_at = |at: usize| match class.name {
            "moCompHolder_c" => Some(AppearanceTarget::Part),
            "moCompSolidBody_c" => Some(AppearanceTarget::Body(body_identity(
                data,
                class.content.start,
            ))),
            "moCompFeature_c" => Some(AppearanceTarget::Feature {
                feature_id: u32_at(data, at + RECORD_FEATURE)?,
                stamp: u32_at(data, at + RECORD_STAMP)?,
            }),
            "moCompFace_c" => Some(AppearanceTarget::Face),
            name if name.ends_with("SurfIdRep_c") => Some(AppearanceTarget::Face),
            _ => None,
        };
        let last = class.content.end.saturating_sub(RECORD_LEN - 1);
        out.extend((class.content.start..last).filter_map(|at| {
            let colour = record_colour(data, at)?;
            Some(Appearance {
                target: target_at(at)?,
                colour,
            })
        }));
    }
    out
}

/// The colour of the appearance record at `at`.
fn record_colour(data: &[u8], at: usize) -> Option<[u8; 3]> {
    let record = data.get(at..at.checked_add(RECORD_LEN)?)?;
    let selectors = RECORD_SELECTORS
        .iter()
        .all(|&(offset, value)| u32_at(record, offset) == Some(value));
    (selectors && record[RECORD_PREFIX..RECORD_COLOUR] == RECORD_PREFIX_VALUE)
        .then(|| packed_colour(u32_at(record, RECORD_COLOUR)?))
        .flatten()
}

/// `0x00BBGGRR`; `None` when the high byte is set.
fn packed_colour(packed: u32) -> Option<[u8; 3]> {
    let [r, g, b, high] = packed.to_le_bytes();
    (high == 0).then_some([r, g, b])
}

/// The colour of a part's visual properties: a `moVisualProperties_c` after one of
/// [`PART_SEQUENCES`] whose property attribute is one of [`PROPERTY_ATTRIBUTE`].
fn part_definition(data: &[u8], before: &[Class<'_>], class: &Class<'_>) -> Option<[u8; 3]> {
    let previous: Vec<&str> = before.iter().rev().take(4).map(|c| c.name).collect();
    if !PART_SEQUENCES.iter().any(|s| previous.starts_with(s)) {
        return None;
    }
    let attribute = before
        .iter()
        .rev()
        .find(|c| c.name == "visStateVisualPropertiesAttribute_c")?;
    if !PROPERTY_ATTRIBUTE.contains(&data.get(attribute.content.clone())?) {
        return None;
    }
    visual_properties(data, class.content.start)
}

/// The first colour of visual properties at `at`: the colour, a u32, a second colour, then the
/// display name and the material name as framed strings.
fn visual_properties(data: &[u8], at: usize) -> Option<[u8; 3]> {
    let colour = packed_colour(u32_at(data, at)?)?;
    let (_, display_end) = read_cstring(data, at + 12)?;
    read_cstring(data, display_end)?;
    Some(colour)
}

/// The body identity at the start of a `moCompSolidBody_c`: a class tag with the high bit set,
/// seven zero bytes, then the identity twice as u32.
fn body_identity(data: &[u8], at: usize) -> Option<u32> {
    let tag = u16_at(data, at)?;
    let zeros = data.get(at + 2..at + 9)?.iter().all(|&b| b == 0);
    let identity = u32_at(data, at + 9)?;
    (tag > 0x8000
        && tag != u16::MAX
        && zeros
        && identity != 0
        && identity != u32::MAX
        && u32_at(data, at + 13) == Some(identity))
    .then_some(identity)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn declare(out: &mut Vec<u8>, name: &str) {
        out.extend(CLASS_MARKER);
        out.extend(
            u16::try_from(name.len())
                .expect("a short name")
                .to_le_bytes(),
        );
        out.extend(name.as_bytes());
    }

    fn cstring(out: &mut Vec<u8>, text: &str) {
        out.extend([0xFF, 0xFE, 0xFF]);
        out.push(u8::try_from(text.len()).expect("a short text"));
        out.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    }

    fn record(out: &mut Vec<u8>, feature_id: u32, stamp: u32, packed: u32) {
        out.extend([0; 4]);
        out.extend(feature_id.to_le_bytes());
        out.extend(stamp.to_le_bytes());
        for (_, value) in RECORD_SELECTORS {
            out.extend(value.to_le_bytes());
        }
        out.extend(RECORD_PREFIX_VALUE);
        out.extend(packed.to_le_bytes());
    }

    /// A display state of the part with a part colour, a body colour and a feature colour.
    fn section() -> Vec<u8> {
        let mut out = Vec::new();
        declare(&mut out, "visStateKeyData_c");
        cstring(&mut out, "Default_<Display State-1>");
        declare(&mut out, "moCompHolder_c");
        out.extend([0; 8]);
        declare(&mut out, "moUnitComponent_c");
        out.extend([0; 8]);
        declare(&mut out, "visStateVisualPropertiesAttribute_c");
        out.extend([1, 0, 0, 0]);
        declare(&mut out, "moVisualProperties_c");
        out.extend(0x0020_4080_u32.to_le_bytes());
        out.extend([0; 4]);
        out.extend(0x0020_4080_u32.to_le_bytes());
        cstring(&mut out, "");
        cstring(&mut out, "red plastic");
        declare(&mut out, "moCompSolidBody_c");
        out.extend(0x8005_u16.to_le_bytes());
        out.extend([0; 7]);
        out.extend(77_u32.to_le_bytes());
        out.extend(77_u32.to_le_bytes());
        record(&mut out, 0, 0, 0x0000_FF00);
        declare(&mut out, "moCompFeature_c");
        out.extend([0; 3]);
        record(&mut out, 12, 345, 0x00FF_0000);
        out
    }

    #[test]
    fn a_display_state_gives_part_body_and_feature_colours() {
        let found = section_appearances(&section());
        assert_eq!(
            found,
            [
                Appearance {
                    target: AppearanceTarget::Part,
                    colour: [0x80, 0x40, 0x20],
                },
                Appearance {
                    target: AppearanceTarget::Body(Some(77)),
                    colour: [0, 0xFF, 0],
                },
                Appearance {
                    target: AppearanceTarget::Feature {
                        feature_id: 12,
                        stamp: 345,
                    },
                    colour: [0, 0, 0xFF],
                },
            ]
        );
    }

    #[test]
    fn visual_properties_without_the_part_sequence_colour_nothing() {
        let mut data = Vec::new();
        declare(&mut data, "moUnitComponent_c");
        declare(&mut data, "visStateVisualPropertiesAttribute_c");
        data.extend([1, 0, 0, 0]);
        declare(&mut data, "moVisualProperties_c");
        data.extend(0x0020_4080_u32.to_le_bytes());
        data.extend([0; 8]);
        cstring(&mut data, "");
        cstring(&mut data, "");
        assert_eq!(section_appearances(&data), []);
    }
}
