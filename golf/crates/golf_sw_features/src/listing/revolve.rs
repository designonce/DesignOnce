/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::f64::consts::TAU;

use golf_xt::NodeRef;

use super::Binding;
use super::Feature;
use super::geometry::Axis;
use super::geometry::Face;
use super::geometry::UNIT_PRECISION;
use super::geometry::cross;
use super::geometry::dot;
use super::geometry::read_vector;
use super::geometry::sub;
use super::mm;
use super::vector;
use crate::archive::u16_at;
use crate::archive::u32_at;

struct Revolution {
    axis: Option<Axis>,
    end: &'static str,
}

impl Revolution {
    fn read(bytes: &[u8]) -> Option<Self> {
        // The axis precedes the moRevEndSpec_c tag. Its two default
        // distances (metres) follow the two end conditions and flags.
        let default = 0.01_f64.to_le_bytes();
        bytes.windows(44).enumerate().find_map(|(i, b)| {
            if b[28..36] != default
                || b[36..] != default
                || b[4..12] != [0; 8]
                || b[16..28] != [0; 12]
            {
                return None;
            }
            let end = match (u32_at(b, 0)?, u32_at(b, 12)?) {
                (1, 0) => "blind",
                (1, 6) => "mid_plane",
                (0, 0) => "two_sided",
                _ => return None,
            };
            let tag = if bytes[..i].ends_with(b"\xff\xff\x01\0\x0e\0moRevEndSpec_c") {
                20
            } else if i >= 6
                && u16_at(bytes, i - 6) == Some(0x7fff)
                && u32_at(bytes, i - 4)? > 0x8000_0000
            {
                6
            } else if matches!(u16_at(bytes, i.checked_sub(2)?), Some(0x8001..=0xfffe)) {
                2
            } else {
                return None;
            };
            let start = i.checked_sub(tag + 49)?;
            let axis = Axis {
                origin: read_vector(bytes, start)?,
                direction: read_vector(bytes, start + 24)?,
            };
            let valid = (dot(axis.direction, axis.direction) - 1.).abs() <= UNIT_PRECISION;
            let absent = axis.direction == [0.; 3] && axis.origin == [0.; 3];
            (bytes[start + 48] == 0 && (valid || absent)).then_some(Self {
                axis: valid.then_some(axis),
                end,
            })
        })
    }
}

fn arc(fin: NodeRef<'_>, circle: NodeRef<'_>) -> Option<f64> {
    let opposite = fin.target("other")?;
    let (from, to) = (opposite.pointer("vertex"), fin.pointer("vertex"));
    if from == to {
        return Some(TAU);
    }
    let c = circle.vector("centre")?;
    let spoke = |f: NodeRef<'_>| Some(sub(f.target("vertex")?.target("point")?.vector("pvec")?, c));
    let (a, b) = (spoke(opposite)?, spoke(fin)?);
    let turn = libm::atan2(dot(cross(a, b), circle.vector("normal")?), dot(a, b));
    let signed = if fin.char("sense")? == circle.char("sense")? {
        turn
    } else {
        -turn
    };
    Some(signed.rem_euclid(TAU))
}

// Sum split arcs on each rim once. A later cut can shorten even the
// longest remaining rim. Never use circles from another feature.
fn sweep(faces: &[Face<'_>], axis: Axis) -> Option<f64> {
    let mut seen = BTreeSet::new();
    let mut rims = BTreeMap::<_, f64>::new();
    for fin in faces
        .iter()
        .filter(|f| !f.shared)
        .flat_map(|f| f.fins.iter())
    {
        let Some(edge) = fin.target("edge") else {
            continue;
        };
        if !seen.insert(edge.index()) {
            continue;
        }
        let Some(circle) = edge.target("curve").filter(|c| c.type_name() == "CIRCLE") else {
            continue;
        };
        let (Some(origin), Some(direction), Some(radius)) = (
            circle.vector("centre"),
            circle.vector("normal"),
            circle.real("radius"),
        ) else {
            continue;
        };
        if !axis.same_line(Axis { origin, direction }) {
            continue;
        }
        if let Some(angle) = arc(*fin, circle) {
            *rims.entry((vector(origin, mm), mm(radius))).or_default() += angle;
        }
    }
    rims.into_values()
        .filter(|&a| a > UNIT_PRECISION && a <= TAU + UNIT_PRECISION)
        .max_by(f64::total_cmp)
}

pub(super) fn parameters(op: &mut Binding, f: &Feature<'_>) {
    let decoded = Revolution::read(&f.bytes());
    let measured = f
        .faces
        .iter()
        .filter(|face| !face.shared)
        .filter_map(|face| Axis::surface(face.surface?))
        .next();
    let axis = decoded.as_ref().and_then(|r| r.axis);
    let observed = measured.map(|a| axis.filter(|d| d.same_line(a)).unwrap_or(a).text());
    op.checked("axis", axis.map(Axis::text), observed);
    let end = decoded.as_ref().map(|r| r.end);
    op.decoded("end", end.map(str::to_owned));
    let angle = f.angle("D1").or_else(|| f.angle("Angle"));
    let span = measured.and_then(|a| sweep(f.faces, a));
    if end == Some("two_sided") {
        let other = f.angle("D2");
        op.angle("angle", angle, None);
        op.angle("angle2", other, None);
        if let (Some((a, b)), Some(s)) = (angle.zip(other), span) {
            op.angle("total", Some(a + b), Some(s));
        }
    } else {
        op.angle("angle", angle, span);
    }
    if f.record
        .class_name
        .as_ref()
        .is_some_and(|c| c.contains("Thin"))
    {
        op.todo("wall")
    }
}

#[cfg(test)]
mod tests {
    use super::Revolution;

    #[test]
    fn directed_axis_before_an_inline_mid_plane_specification() {
        let mut bytes = [0., 0.25, 0., 0., -1., 0.]
            .into_iter()
            .flat_map(f64::to_le_bytes)
            .collect::<Vec<_>>();
        bytes.extend(b"\0\xff\xff\x01\0\x0e\0moRevEndSpec_c");
        bytes.extend(
            [1_u32, 0, 0, 6, 0, 0, 0]
                .into_iter()
                .flat_map(u32::to_le_bytes),
        );
        bytes.extend([0.01, 0.01].into_iter().flat_map(f64::to_le_bytes));
        let rev = Revolution::read(&bytes).expect("mid-plane revolution");
        assert_eq!(rev.end, "mid_plane");
        assert_eq!(
            rev.axis.expect("direction").text(),
            "axis(point=(0, 250, 0), dir=(0, -1, 0))"
        );
    }
}
