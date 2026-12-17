/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use super::Binding;
use super::decimal;
use super::geometry::UNIT_PRECISION;
use super::geometry::Vector;
use super::geometry::dot;
use super::mm;
use super::number;
use super::vector;
use crate::Sketch;
use crate::archive::f64_at;
use crate::archive::new_class_tag;
use crate::archive::read_cstring;
use crate::archive::u16_at;
use crate::archive::u32_at;
use crate::check::LENGTH_MATCH;
use crate::sketch::entity_tail;

#[derive(Clone, Copy, Debug)]
pub(super) struct Frame {
    pub origin: Vector,
    pub x: Vector,
    pub y: Vector,
    pub normal: Vector,
}

// The frame maps model coordinates to sketch coordinates. Sketches on a
// face have a second transform between the first scale and the trailer.
impl Frame {
    pub fn read(bytes: &[u8]) -> Option<Self> {
        let scale = 1_f64.to_le_bytes();
        bytes
            .windows(8)
            .enumerate()
            .filter(|(_, w)| *w == scale)
            .find_map(|(i, _)| {
                let tail = bytes.get(i + 8..)?;
                if tail.first() != Some(&0) {
                    return None;
                }
                let at = if matches!(u32_at(tail, 3), Some(3 | 4))
                    && u32_at(tail, 7) == Some(u32::MAX)
                {
                    i
                } else if matches!(u32_at(tail, 1), Some(3 | 4))
                    && u32_at(tail, 5) == Some(u32::MAX)
                {
                    [36, 108].into_iter().find_map(|size| {
                        let first = i.checked_sub(size)?;
                        (bytes.get(first..first + 8) == Some(&scale)
                            && bytes.get(first + 11) == Some(&u8::from(size == 108)))
                        .then_some(first)
                    })?
                } else {
                    return None;
                };
                Self::at_scale(bytes, at)
            })
    }

    fn at_scale(bytes: &[u8], at: usize) -> Option<Self> {
        let t = at.checked_sub(24)?;
        let shift = [
            f64_at(bytes, t)?,
            f64_at(bytes, t + 8)?,
            f64_at(bytes, t + 16)?,
        ];
        if !shift.iter().all(|v| v.is_finite()) {
            return None;
        }
        let axes = at.checked_sub(97).filter(|&p| bytes[p] == 1).and_then(|p| {
            let axis = |i| {
                Some([
                    f64_at(bytes, p + 1 + i)?,
                    f64_at(bytes, p + 25 + i)?,
                    f64_at(bytes, p + 49 + i)?,
                ])
            };
            let axes = [axis(0)?, axis(8)?, axis(16)?];
            axes.iter()
                .enumerate()
                .all(|(k, &a)| {
                    (dot(a, a) - 1.).abs() <= UNIT_PRECISION
                        && axes[..k].iter().all(|&b| dot(a, b).abs() <= UNIT_PRECISION)
                })
                .then_some(axes)
        });
        let [x, y, normal] = match axes {
            Some(axes) => axes,
            None if *bytes.get(t.checked_sub(1)?)? == 0 => {
                [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]]
            }
            None => return None,
        };
        let origin = std::array::from_fn(|i| -dot([x[i], y[i], normal[i]], shift));
        Some(Self {
            origin,
            x,
            y,
            normal,
        })
    }

    fn plane(self) -> String {
        format!(
            "frame(origin={}, x={}, y={}, n={})",
            vector(self.origin, mm),
            vector(self.x, number),
            vector(self.y, number),
            vector(self.normal, number)
        )
    }
}

// An ellipse has the arc layout with four point indices in place
// of the -2 sentinels. Other curve types also use this slot. Check
// both diameters and both endpoints before accepting the indices.
fn ellipse(
    s: &Sketch,
    bytes: &[u8],
    version: Option<u32>,
    point: &impl Fn(usize) -> Option<String>,
) -> Option<(bool, bool, String)> {
    if f64_at(bytes, 48)? != 1. {
        return None;
    }
    let (48, at) = entity_tail(bytes, version)? else {
        return None;
    };
    let tail = bytes.get(at..)?;
    if f64_at(tail, 8)? != -1. || u16_at(tail, 18)? != 0 {
        return None;
    }
    let sense = match u16_at(tail, 16)? {
        1 => "ccw",
        0xffff => "cw",
        _ => return None,
    };
    let index = |offset| u16_at(tail, offset).map(usize::from);
    let (a, b, center) = (index(0)?, index(2)?, index(20)?);
    let (x, y) = (index(22)?, index(24)?);
    let c = s.points.get(center)?;
    let delta = |i: usize| {
        let p = s.points.get(i)?;
        Some([p.x - c.x, p.y - c.y, 0.])
    };
    let diameter = |i, j| {
        let u = delta(i)?;
        let v = delta(j)?;
        let radius = libm::hypot(u[0], u[1]);
        (radius > LENGTH_MATCH && libm::hypot(u[0] + v[0], u[1] + v[1]) <= LENGTH_MATCH)
            .then_some((u, radius))
    };
    let (u, rx) = diameter(x, index(26)?)?;
    let (v, ry) = diameter(y, index(28)?)?;
    if dot(u, v).abs() > UNIT_PRECISION * rx * ry {
        return None;
    }
    for i in [a, b] {
        let p = delta(i)?;
        let scale = libm::hypot(dot(u, p) / (rx * rx), dot(v, p) / (ry * ry));
        if (scale - 1.).abs() * rx.max(ry) > LENGTH_MATCH {
            return None;
        }
    }
    let axes = format!(
        "center={}, axis_ends=[{}, {}]",
        point(center)?,
        point(x)?,
        point(y)?
    );
    let curve = if a == b {
        format!("ellipse({axes})")
    } else {
        format!(
            "elliptic_arc({}, {}, {axes}, {sense})",
            point(a)?,
            point(b)?
        )
    };
    Some((u16_at(bytes, 37)? & 8 != 0, u16_at(bytes, 29)? != 0, curve))
}

// A text entity has equal point indices followed by a moDimText_c
// and a utCharFormat_c. Read a single literal run and its local anchor.
// Multiple formats and outlines converted to curves have no such run.
fn sketch_text(b: &[u8], tail: usize) -> Option<String> {
    let object = |at, class| match u16_at(b, at)? {
        0xffff => {
            let (_, name, end) = new_class_tag(b, at)?;
            (name == class).then_some(end)
        }
        0x8001..=0xfffe => Some(at + 2),
        0x7fff if u32_at(b, at + 2)? > 0x8000_0000 => Some(at + 6),
        _ => None,
    };
    if u16_at(b, tail)? != u16_at(b, tail + 2)? || f64_at(b, tail + 8)? != -1. {
        return None;
    }
    let (text, at) = read_cstring(b, object(tail + 16, "moDimText_c")?)?;
    let [x, y, z] = super::geometry::read_vector(b, at)?;
    if u32_at(b, at + 24)? != 1 || z != 0. {
        return None;
    }
    let (font, at) = read_cstring(b, object(at + 28, "utCharFormat_c")?)?;
    let height = f64_at(b, at)?;
    if text.is_empty() || font.is_empty() || !height.is_finite() || height <= 0. {
        return None;
    }
    Some(format!(
        "text({text:?}, font={font:?}, height={}, at=({}, {}))",
        mm(height),
        mm(x),
        mm(y)
    ))
}

pub(super) struct Profile {
    pub frame: Option<Frame>,
    pub positions: Vec<Vector>,
}

// The first of ProfilePoint.options is 1 on the drill locations.
// A positioning sketch can also contain reference points and curves.
fn locations(feature: &super::Feature<'_>, bytes: &[u8], sketch: &Sketch) -> Vec<usize> {
    sketch
        .points
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            let at = p.offset.checked_sub(feature.record.offset)? + 4;
            let entity = bytes.get(at..)?;
            let (_, tail) = entity_tail(entity, feature.version)?;
            (p.id > 0 && p.flags != 0x1f && u16_at(entity, tail + 18)? == 1).then_some(i)
        })
        .collect()
}

pub(super) fn sketch(
    op: &mut Binding,
    feature: &super::Feature<'_>,
    consumer: Option<(&str, &super::Feature<'_>)>,
    walls: Option<&[super::Face<'_>]>,
) -> Profile {
    let bytes = feature.bytes();
    let frame = if feature.record.class_name.as_deref() == Some("mo3DProfileFeature_c") {
        None
    } else {
        Frame::read(&bytes)
    };
    let section = matches!(consumer, Some(("section", _)));
    if section {
        op.value(
            "coordinates",
            Some("(radius, depth_along_drill)".into()),
            "inferred from Hole Wizard",
        );
    } else {
        op.decoded("plane", frame.map(Frame::plane));
    }
    let sketch = feature.record.sketch.as_ref();
    let mut result = Profile {
        frame,
        positions: Vec::new(),
    };
    if let Some(s) = sketch {
        let drill = (matches!(consumer, Some(("hole", _)))).then(|| locations(feature, &bytes, s));
        if let (Some(frame), Some(indices)) = (frame, &drill) {
            result.positions = indices
                .iter()
                .map(|&i| {
                    let p = &s.points[i];
                    std::array::from_fn(|j| frame.origin[j] + p.x * frame.x[j] + p.y * frame.y[j])
                })
                .collect();
        }
        curves(
            op,
            feature,
            &bytes,
            drill.as_deref(),
            s,
            section || walls.is_some() && consumer.is_some_and(|(_, f)| !super::extrude::thin(f)),
        );
    }
    if let (Some(frame), Some(faces)) = (frame, walls) {
        super::walls::check(op, frame, sketch, faces);
    } else if sketch.is_none() {
        op.todo("profile");
    }
    result
}

fn curves(
    op: &mut Binding,
    feature: &super::Feature<'_>,
    bytes: &[u8],
    drill: Option<&[usize]>,
    s: &Sketch,
    closed_profile: bool,
) {
    // At six decimal places the far end of a long arc can miss
    // the next curve by more than Golf's modelling tolerance.
    let point = |i: usize| {
        let p = s.points.get(i)?;
        Some(format!(
            "({}, {})",
            decimal(p.x * 1000., 10),
            decimal(p.y * 1000., 10)
        ))
    };
    let mut profile = Vec::new();
    let mut construction = Vec::new();
    let mut missing = 0;
    let mut open = Vec::new();
    let separate = if closed_profile {
        open_lines(s)
    } else {
        BTreeSet::new()
    };
    let lines = s.lines.iter().enumerate().filter_map(|(index, l)| {
        let curve = point(l.start)
            .zip(point(l.end))
            .map(|(a, b)| format!("line({a}, {b})"));
        if separate.contains(&index) {
            open.extend(curve);
            return None;
        }
        Some((l.construction, l.in_profile, curve))
    });
    let arcs = s.arcs.iter().map(|a| {
        let curve = (|| {
            let c = point(a.center)?;
            if a.start == a.end {
                let p = s.points.get(a.start)?;
                let q = s.points.get(a.center)?;
                return Some(format!(
                    "circle({c}, r={})",
                    decimal(libm::hypot(p.x - q.x, p.y - q.y) * 1000., 10)
                ));
            }
            let center = s.points.get(a.center)?;
            let angle = |i: usize| {
                let p = s.points.get(i)?;
                Some(libm::atan2(p.y - center.y, p.x - center.x))
            };
            let sign = f64::from(a.sense);
            let sweep =
                (sign * (angle(a.end)? - angle(a.start)?)).rem_euclid(std::f64::consts::TAU) * sign;
            let degrees = decimal(sweep.to_degrees(), 10);
            Some(format!(
                "arc({}, {}, center={c}, sweep={degrees})",
                point(a.start)?,
                point(a.end)?
            ))
        })();
        (a.construction, a.in_profile, curve)
    });
    let others = s.other_entities.iter().filter_map(|&offset| {
        let Some(b) = offset
            .checked_sub(feature.record.offset)
            .and_then(|i| bytes.get(i..))
        else {
            return Some((false, false, None));
        };
        if let Some((_, tail)) = entity_tail(b, feature.version) {
            if let Some(text) = sketch_text(b, tail) {
                return Some((false, true, Some(text)));
            }
            // Inactive lines can refer to point slots the sketch no longer stores.
            if u16_at(b, 29) == Some(0)
                && u32_at(b, tail + 4) == Some(0)
                && f64_at(b, tail + 8) == Some(-1.)
                && u16_at(b, tail + 16) == Some(0)
            {
                return None;
            }
        }
        Some(
            ellipse(s, b, feature.version, &point)
                .map(|(aux, active, curve)| (aux, active, Some(curve)))
                .unwrap_or((false, false, None)),
        )
    });
    for (auxiliary, active, curve) in lines.chain(arcs).chain(others) {
        match curve {
            None => missing += 1,
            Some(value) if auxiliary => construction.push(value),
            Some(value) if active => profile.push(value),
            Some(_) => {}
        }
    }
    if !open.is_empty() {
        op.value(
            "open_lines",
            Some(format!("[{}]", open.join(", "))),
            "inferred from endpoints",
        );
    }
    if let Some(indices) = drill {
        let points = indices.iter().filter_map(|&i| point(i)).collect::<Vec<_>>();
        op.decoded(
            "points",
            (!points.is_empty()).then(|| format!("[{}]", points.join(", "))),
        );
    } else if profile.is_empty() {
        let points = s
            .points
            .iter()
            .enumerate()
            .filter(|(_, p)| p.id > 0 && p.flags != 0x1f)
            .filter_map(|(i, _)| point(i))
            .collect::<Vec<_>>();
        if !points.is_empty() {
            op.decoded("points", Some(format!("[{}]", points.join(", "))));
        }
    }
    if !construction.is_empty() {
        op.decoded(
            "construction",
            Some(format!("[{}]", construction.join(", "))),
        );
    }
    if !profile.is_empty() || drill.is_none() {
        op.decoded(
            "profile",
            (!profile.is_empty()).then(|| format!("[{}]", profile.join(", "))),
        );
    }
    if missing != 0 {
        op.todo("other_curves")
    }
}

// Peel lines from free endpoints. A line that belongs to a loop
// can never have a free endpoint. Keep the original profile unless
// at least one closed contour remains and every retained end pairs.
fn open_lines(s: &Sketch) -> BTreeSet<usize> {
    if !s.other_entities.is_empty() {
        return BTreeSet::new();
    }
    let mut incident = BTreeMap::<usize, Vec<Option<usize>>>::new();
    for (i, line) in s
        .lines
        .iter()
        .enumerate()
        .filter(|(_, l)| l.in_profile && !l.construction)
    {
        for end in [line.start, line.end] {
            incident.entry(end).or_default().push(Some(i));
        }
    }
    for arc in s.arcs.iter().filter(|a| a.in_profile && !a.construction) {
        for end in [arc.start, arc.end] {
            incident.entry(end).or_default().push(None);
        }
    }
    let mut free = incident
        .values()
        .filter_map(|ends| match ends.as_slice() {
            [Some(i)] => Some(*i),
            _ => None,
        })
        .collect::<Vec<_>>();
    let mut open = BTreeSet::new();
    while let Some(i) = free.pop() {
        if !open.insert(i) {
            continue;
        }
        let line = &s.lines[i];
        for end in [line.start, line.end] {
            if let Some(ends) = incident.get_mut(&end) {
                ends.retain(|&edge| edge != Some(i));
                if let [Some(next)] = ends.as_slice() {
                    free.push(*next);
                }
            }
        }
    }
    if incident.values().all(|v| v.is_empty() || v.len() == 2)
        && incident.values().any(|v| !v.is_empty())
    {
        open
    } else {
        BTreeSet::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SketchLine;

    #[test]
    fn separate_only_tails_that_leave_closed_contours() {
        let line = |(start, end)| SketchLine {
            id: 1,
            start,
            end,
            construction: false,
            in_profile: true,
            offset: 0,
        };
        let mut s = Sketch {
            lines: [(0, 1), (1, 2), (2, 0), (2, 3), (3, 4), (5, 6)]
                .map(line)
                .to_vec(),
            ..Sketch::default()
        };
        assert_eq!(open_lines(&s), BTreeSet::from([3, 4, 5]));
        s.lines.remove(0);
        assert!(open_lines(&s).is_empty());
    }
}
