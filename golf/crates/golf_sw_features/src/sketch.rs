/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Sketch entities in `sgSketch`.

use crate::Certainty;
use crate::archive::f64_at;
use crate::archive::i32_at;
use crate::archive::u16_at;

/// The block every sketch point and line record carries after its id.
const ENTITY: [u8; 17] = [
    0xFF, 0xFF, 0x1F, 0x00, 0x03, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x80,
    0xBF,
];

/// The double 1.0 that ends the entity's common fields.
const ONE: [u8; 8] = [0, 0, 0, 0, 0, 0, 0xF0, 0x3F];

// A projection can put a whole component reference between the weight and selector.
const SCALE_OFFSET: usize = 48;

/// Point flags seen in files.
const POINT_FLAGS: [u16; 11] = [
    0x06, 0x0A, 0x0E, 0x0F, 0x10, 0x12, 0x13, 0x16, 0x1A, 0x1E, 0x1F,
];

/// Largest coordinate accepted, in metres.
const MAX_COORDINATE: f64 = 1e4;

/// The points, lines and arcs of one sketch, in sketch coordinates (metres).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sketch {
    /// The points, in stream order; lines and arcs refer to them by index.
    pub points: Vec<SketchPoint>,
    /// The straight lines, in stream order.
    pub lines: Vec<SketchLine>,
    /// The arcs and circles, in stream order.
    pub arcs: Vec<SketchArc>,
    /// Offsets of entity records that are none of these (splines, others).
    pub other_entities: Vec<usize>,
    /// How sure the decoded layout is; [`Certainty::Likely`] for every sketch decoded.
    pub certainty: Option<Certainty>,
}

/// A point of a [`Sketch`].
#[derive(Clone, Debug, PartialEq)]
pub struct SketchPoint {
    /// The entity id; -1 for points that have none.
    pub id: i32,
    /// `0x1e` for most points, `0x1f` for the sketch origin, `0x0e` for some
    /// others; the bits are not decoded.
    pub flags: u16,
    /// The first coordinate in the sketch's plane, in metres.
    pub x: f64,
    /// The second coordinate in the sketch's plane, in metres.
    pub y: f64,
    /// Offset of the record's id in the stream.
    pub offset: usize,
}

/// A straight line of a [`Sketch`] between two of its points.
#[derive(Clone, Debug, PartialEq)]
pub struct SketchLine {
    /// The entity id.
    pub id: i32,
    /// The index of the start point in [`Sketch::points`].
    pub start: usize,
    /// The index of the end point in [`Sketch::points`].
    pub end: usize,
    /// Bit 3 of the record's selector u16 (head + 37) is set.
    pub construction: bool,
    /// The record's state u16 (head + 29) is not 0: a curve of the profile.
    pub in_profile: bool,
    /// Offset of the record's id in the stream.
    pub offset: usize,
}

/// An arc or circle: its end points and centre as indices into
/// [`Sketch::points`]. A full circle has `start == end`.
#[derive(Clone, Debug, PartialEq)]
pub struct SketchArc {
    /// The entity id.
    pub id: i32,
    /// The index of the start point.
    pub start: usize,
    /// The index of the end point.
    pub end: usize,
    /// The index of the centre point.
    pub center: usize,
    /// 1 when the arc runs counterclockwise from start to end, -1 clockwise.
    pub sense: i32,
    /// Whether it is construction geometry, as [`SketchLine::construction`] reads it.
    pub construction: bool,
    /// Whether it is a curve of the profile, as [`SketchLine::in_profile`] reads it.
    pub in_profile: bool,
    /// Offset of the record's id in the stream.
    pub offset: usize,
}

impl Sketch {
    /// Radii of the arcs of the profile, in metres.
    pub fn arc_radii(&self) -> Vec<f64> {
        self.arcs
            .iter()
            .filter(|a| a.in_profile)
            .filter_map(|a| {
                let c = self.points.get(a.center)?;
                let p = self.points.get(a.start)?;
                Some(((p.x - c.x).powi(2) + (p.y - c.y).powi(2)).sqrt())
            })
            .collect()
    }

    /// Lengths of the lines of the profile, in metres.
    pub fn line_lengths(&self) -> Vec<f64> {
        self.lines
            .iter()
            .filter(|l| l.in_profile)
            .filter_map(|l| {
                let a = self.points.get(l.start)?;
                let b = self.points.get(l.end)?;
                Some(((a.x - b.x).powi(2) + (a.y - b.y).powi(2)).sqrt())
            })
            .collect()
    }
}

// Returns the offsets of the scale and the start of the entity-specific fields.
pub(crate) fn entity_tail(entity: &[u8], version: Option<u32>) -> Option<(usize, usize)> {
    let bytes = entity.get(SCALE_OFFSET..)?;
    let shift = if version.is_some_and(|v| v >= 11000) {
        8
    } else {
        0
    };
    // Projected points can contain several unit vectors. The scale
    // must be followed by a point or curve tail, within this entity.
    bytes.windows(ONE.len()).enumerate().find_map(|(i, b)| {
        if b != ONE {
            return None;
        }
        let tail = i + ONE.len() + shift;
        // An embedded transform can end with 1, 0, -1. It
        // would describe a line from point zero to itself.
        let curve = f64_at(bytes, tail + 8) == Some(-1.)
            && (u16_at(bytes, tail) != u16_at(bytes, tail + 2)
                || u16_at(bytes, tail + 16) != Some(0));
        let point = u16_at(bytes, tail).is_some_and(|f| POINT_FLAGS.contains(&f));
        (point || curve).then_some((SCALE_OFFSET + i, SCALE_OFFSET + tail))
    })
}

/// Decodes the entity records in `data[start..end]`. `version` is the
/// document version; from 11000 on, 8 more bytes come before the point flags
/// and line indices. Returns `None` when the range holds no entity record.
pub fn decode(data: &[u8], start: usize, end: usize, version: Option<u32>) -> Option<Sketch> {
    let end = end.min(data.len());
    let range = data.get(start..end)?;
    // Older entities keep their flags when the document is saved in a newer release.
    let records: Vec<usize> = range
        .windows(ENTITY.len())
        .enumerate()
        .filter(|(_, b)| {
            b[..2] == ENTITY[..2]
                && matches!(b[2..5], [7 | 31, 0, 1] | [31, 0, 3])
                && b[5..] == ENTITY[5..]
        })
        .map(|(i, _)| start + i)
        .collect();
    if records.is_empty() {
        return None;
    }
    let mut sketch = Sketch {
        certainty: Some(Certainty::Likely),
        ..Sketch::default()
    };
    for (index, &at) in records.iter().enumerate() {
        let id = at
            .checked_sub(4)
            .and_then(|p| i32_at(data, p))
            .unwrap_or(-1);
        let next = records.get(index + 1).copied().unwrap_or(end);
        let Some((one, tail)) = entity_tail(&data[at..next], version) else {
            sketch.other_entities.push(at);
            continue;
        };
        let tail = at + tail;
        let data = &data[..next];
        let curve_tail = f64_at(data, tail + 8) == Some(-1.0);
        let flags = u16_at(data, tail).filter(|_| !curve_tail);
        let point = flags.filter(|f| POINT_FLAGS.contains(f)).and_then(|f| {
            let x = f64_at(data, tail + 2)?;
            let y = f64_at(data, tail + 10)?;
            (x.abs() < MAX_COORDINATE && y.abs() < MAX_COORDINATE).then_some((f, x, y))
        });
        if let (Some((flags, x, y)), true) =
            (point, sketch.lines.is_empty() && sketch.arcs.is_empty())
        {
            sketch.points.push(SketchPoint {
                id,
                flags,
                x,
                y,
                offset: at.saturating_sub(4),
            });
            continue;
        }
        let n = sketch.points.len();
        let head = |k: usize| u16_at(data, at + k);
        // The selector moves when an object stands at +35 (a projected record).
        let selector = u16_at(data, at + one - 11);
        let construction = selector.is_some_and(|s| s & 8 != 0);
        let in_profile = head(29).is_some_and(|s| s != 0);
        let curve = (|| {
            let a = usize::from(u16_at(data, tail)?);
            let b = usize::from(u16_at(data, tail + 2)?);
            if a >= n || b >= n || !curve_tail {
                return None;
            }
            let kind = u16_at(data, tail + 16)?;
            let arc = data.get(tail + 22..tail + 26) == Some(&[0xFE, 0xFF, 0xFF, 0xFF][..]);
            match kind {
                0 if a != b => Some((a, b, None)),
                1 | 0xFFFF if arc => {
                    let center = usize::from(u16_at(data, tail + 20)?);
                    let sense = if kind == 1 { 1 } else { -1 };
                    (center < n).then_some((a, b, Some((center, sense))))
                }
                _ => None,
            }
        })();
        let offset = at.saturating_sub(4);
        match curve {
            Some((start, end, None)) => sketch.lines.push(SketchLine {
                id,
                start,
                end,
                construction,
                in_profile,
                offset,
            }),
            Some((start, end, Some((center, sense)))) => sketch.arcs.push(SketchArc {
                id,
                start,
                end,
                center,
                sense,
                construction,
                in_profile,
                offset,
            }),
            None => sketch.other_entities.push(at),
        }
    }
    Some(sketch)
}
