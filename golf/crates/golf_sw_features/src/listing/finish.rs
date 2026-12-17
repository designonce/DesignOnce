/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Edge treatments. Two supporting faces identify the original edge even
//! though that edge has disappeared from the final body.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::f64::consts::FRAC_PI_4;
use std::fmt::Write as _;

use golf_xt::NodeRef;

use super::Binding;
use super::Feature;
use super::extrude::wall_slope;
use super::geometry::Axis;
use super::geometry::Face;
use super::geometry::UNIT_PRECISION;
use super::geometry::add;
use super::geometry::dot;
use super::geometry::parallel;
use super::geometry::references;
use super::geometry::scale;
use super::geometry::sub;
use super::geometry::unit;
use super::mm;
use super::number;
use super::vector;
use crate::check::LENGTH_MATCH;

fn radius(s: NodeRef<'_>) -> Option<f64> {
    match s.type_name() {
        "CYLINDER" | "SPHERE" => s.real("radius"),
        "TORUS" => s.real("minor_radius").map(f64::abs),
        "BLENDED_EDGE" => {
            let [a, b] = s.field("range")?.as_reals()? else {
                return None;
            };
            (a.abs() == b.abs()).then_some(a.abs())
        }
        _ => None,
    }
    .filter(|r| r.is_finite() && *r > 0.)
}

fn support<'a>(surface: NodeRef<'a>, fin: NodeRef<'a>) -> Option<NodeRef<'a>> {
    let neighbour = fin.target("other")?.target("loop")?.target("face")?;
    let other = neighbour.target("surface")?;
    let curve = fin.target("edge")?.target("curve")?;
    let curve = curve.target("basis_curve").unwrap_or(curve);
    let along = match surface.type_name() {
        "CYLINDER" => parallel(curve.vector("direction")?, surface.vector("axis")?),
        "CONE" | "TORUS" => parallel(curve.vector("normal")?, surface.vector("axis")?),
        "BLENDED_EDGE" => surface
            .field("surface")?
            .as_pointers()?
            .contains(&other.index()),
        "PLANE" => {
            let cosine = dot(surface.vector("normal")?, other.vector("normal")?).abs();
            cosine > UNIT_PRECISION && cosine < 1. - UNIT_PRECISION
        }
        _ => false,
    };
    along.then_some(neighbour)
}

struct Bevel {
    distance: f64,
    second: f64,
    angle: f64,
    first_support: Option<bool>,
}

impl Bevel {
    fn from_legs(a: f64, b: f64, short: bool) -> Option<Self> {
        if !(a > LENGTH_MATCH && b > LENGTH_MATCH && a.is_finite() && b.is_finite()) {
            return None;
        }
        // The distance can be on either face. Use the feature's
        // convention for both legs, including angles above 45 degrees.
        let first = (a >= b) != short;
        let (distance, second) = if first { (a, b) } else { (b, a) };
        Some(Self {
            distance,
            second,
            angle: libm::atan2(second, distance),
            first_support: ((a - b).abs() > LENGTH_MATCH).then_some(first),
        })
    }

    fn measure(
        face: &Face<'_>,
        s: NodeRef<'_>,
        supports: &[NodeRef<'_>],
        short: bool,
    ) -> Option<Self> {
        match s.type_name() {
            "CONE" => {
                let axis = s.vector("axis")?;
                let origin = s.vector("pvec")?;
                let mut projections = face.points().map(|p| dot(sub(p, origin), axis));
                let first = projections.next()?;
                let (min, max) =
                    projections.fold((first, first), |(lo, hi), h| (lo.min(h), hi.max(h)));
                let height = max - min;
                let radial = height * (s.real("sin_half_angle")? / s.real("cos_half_angle")?).abs();
                let mut bevel = Self::from_legs(height, radial, short)?;
                // The axial leg lies on the cylinder, the radial leg
                // on the plane. A truncated cone can lack either one.
                let axial_leg = |face: &NodeRef<'_>| {
                    let s = face.target("surface")?;
                    match s.type_name() {
                        "CYLINDER" if parallel(s.vector("axis")?, axis) => Some(true),
                        "PLANE" if parallel(s.vector("normal")?, axis) => Some(false),
                        _ => None,
                    }
                };
                bevel.first_support = match supports {
                    [a, b] => match (axial_leg(a), axial_leg(b)) {
                        (Some(true), Some(false)) => bevel.first_support,
                        (Some(false), Some(true)) => bevel.first_support.map(|v| !v),
                        _ => None,
                    },
                    _ => None,
                };
                Some(bevel)
            }
            "PLANE" => {
                let [a, b] = supports else { return None };
                let a = a.target("surface")?;
                let b = b.target("surface")?;
                let (u, v) = (a.vector("normal")?, b.vector("normal")?);
                if dot(u, v).abs() > UNIT_PRECISION {
                    return None;
                }
                let n = s.vector("normal")?;
                let p = s.vector("pvec")?;
                let (x, y) = (dot(n, u), dot(n, v));
                // Perpendicular distance from the original corner to the bevel.
                let h =
                    dot(sub(p, a.vector("pvec")?), u) * x + dot(sub(p, b.vector("pvec")?), v) * y;
                // On the first support the displacement is along v.
                Self::from_legs((h / y).abs(), (h / x).abs(), short)
            }
            _ => None,
        }
    }
}

pub(super) struct Support<'a> {
    pub name: String,
    group: Option<String>,
    face: &'a Face<'a>,
}

impl<'a> Support<'a> {
    pub fn new(
        name: &str,
        kind: &str,
        face: &'a Face<'a>,
        copies: &super::pattern::Sources<'_>,
    ) -> Self {
        let group = match (kind, face.id.kind, face.id.entity) {
            ("extrude" | "cut", 40 | 81, 0) => Some("start_faces"),
            ("extrude" | "cut", 40 | 81, 1) => Some("end_faces"),
            ("extrude" | "cut", 74 | 83, _) => Some("walls"),
            ("fillet" | "chamfer", _, _) => Some("treatment_faces"),
            ("linear_pattern" | "circular_pattern", 52 | 57 | 124, _) => Some("tool_faces"),
            _ => None,
        };
        let group = if kind == "mirror" && face.id.kind == 59 {
            copies
                .mirror_tool(name, face)
                .map(|result| format!("{result}.tool_faces()"))
        } else {
            group.map(|method| format!("{name}.{method}()"))
        };
        Self {
            name: name.to_owned(),
            group,
            face,
        }
    }
}

// A draft's references include the neutral face and its neighbours.
// Keep the referenced walls at the requested slope. The projection
// of a planar wall's outward normal selects it before the draft.
pub(super) fn draft(op: &mut Binding, f: &Feature<'_>, prior: &BTreeMap<u32, Support<'_>>) {
    let bytes = f.bytes();
    let plane = f
        .version
        .and_then(|v| references(&bytes, v, true).next())
        .map(|r| r.axis);
    let angle = f.angle("D1");
    op.decoded("neutral_plane", plane.map(Axis::plane_text));
    op.value(
        "pull_dir",
        plane.map(|p| vector(p.direction, number)),
        "neutral plane normal",
    );
    op.angle("angle_from_pull", angle, None);
    let mut walls = Vec::new();
    if let (Some(plane), Some(angle)) = (plane, angle) {
        let axis = plane.direction;
        let references = f
            .record
            .face_refs
            .iter()
            .flat_map(|r| &r.parts)
            .map(|p| (p.feature_id, p.stamp, p.entity))
            .collect::<BTreeSet<_>>();
        for support in prior.values() {
            let face = support.face;
            let id = &face.id;
            if !references.contains(&(id.feature_id, id.stamp, id.entity)) {
                continue;
            }
            let Some(slope) = wall_slope(face, axis, false) else {
                continue;
            };
            if (slope.abs() - angle.abs()).abs() > UNIT_PRECISION {
                continue;
            }
            let mut args = format!("{}.F{}", support.name, face.node);
            if let Some(group) = &support.group {
                let _ = write!(args, ", from={group}");
            }
            if let Some(wall) = Axis::plane(face) {
                let _ = write!(args, "{}", planar_draft(plane, wall, slope));
            } else if let Some(surface) = face.surface
                && let Some(cone) = Axis::surface(surface)
                && let (Some(radius), Some(sin), Some(cos)) = (
                    surface.real("radius"),
                    surface.real("sin_half_angle"),
                    surface.real("cos_half_angle"),
                )
                && cos.abs() > UNIT_PRECISION
            {
                let h = dot(sub(plane.origin, cone.origin), axis) / dot(cone.direction, axis);
                let _ = write!(
                    args,
                    ", before_cylinder=({a}, radius={r})",
                    a = cone.text(),
                    r = mm(radius + h * sin / cos),
                );
            }
            let lean = if slope > 0. { "inward" } else { "outward" };
            walls.push(format!(
                "wall({args}, lean_along_pull={lean}, signed_angle={})",
                number(angle.copysign(slope).to_degrees())
            ));
        }
    }
    op.value(
        "draft_faces",
        (!walls.is_empty()).then(|| format!("[{}]", walls.join(", "))),
        "inferred from references and faces",
    );
}

// A point on the intersection stays fixed. The slope sign identifies
// the material side even when the surface normal points into the solid.
fn planar_draft(plane: Axis, wall: Axis, slope: f64) -> String {
    let n = wall.direction;
    let axial = dot(n, plane.direction);
    let Some(projected) = unit(sub(n, scale(plane.direction, axial))) else {
        return String::new();
    };
    let h = dot(sub(wall.origin, plane.origin), n) / dot(n, projected);
    let fixed = add(plane.origin, scale(projected, h));
    let lean = scale(projected, -axial.signum());
    let outward = scale(lean, -slope.signum());
    format!(
        ", before_normal={}, fixed_point={}, lean_dir={}",
        vector(outward, number),
        vector(fixed, mm),
        vector(lean, number),
    )
}

pub(super) fn parameters(
    op: &mut Binding,
    f: &Feature<'_>,
    fillet: bool,
    prior: &BTreeMap<u32, Support<'_>>,
) {
    // A nested feature can include its parent's D1 after its own
    // parameters. Prefer the name shown on this particular feature.
    let primary = |name: &str| !matches!(name, "D2" | "D3" | "D4" | "D5" | "D6");
    let size = f
        .keyword
        .and_then(|k| {
            k.dimensions
                .iter()
                .filter(|d| primary(&d.name))
                .find_map(|d| f.length(&d.name))
        })
        .or_else(|| f.length("D1"))
        .or_else(|| {
            f.children
                .iter()
                .filter(|r| primary(&r.name))
                .find_map(|r| f.length(&r.name))
        });
    let angle = f.angle("D2");
    let second = f.length("D3");
    let short = match second {
        Some(d) => size.is_some_and(|first| first < d),
        None => angle.is_some_and(|a| a > FRAC_PI_4),
    };
    let mut edges = BTreeMap::new();
    let mut groups = BTreeMap::new();
    let mut surfaces = BTreeMap::new();
    let mut unresolved = false;
    let mut bevel = None;
    let mut radii = Vec::new();
    for face in f.faces.iter().filter(|face| !face.shared) {
        let Some(s) = face.surface else {
            unresolved = true;
            continue;
        };
        if fillet {
            radii.extend(radius(s));
            if s.type_name() == "SPHERE" {
                continue;
            }
        }
        let mut supports = face
            .fins
            .iter()
            .filter_map(|&fin| support(s, fin))
            .collect::<Vec<_>>();
        supports.sort_by_key(NodeRef::index);
        supports.dedup_by_key(|s| s.index());
        let mut reference = None;
        if !fillet && let Some(b) = Bevel::measure(face, s, &supports, short) {
            if size.is_none_or(|d| (d - b.distance).abs() <= LENGTH_MATCH) {
                reference = b.first_support;
            }
            bevel.get_or_insert(b);
        }
        let [a, b] = supports.as_slice() else {
            unresolved = true;
            continue;
        };
        let (i, j) = (a.index(), b.index());
        if let (Some(u), Some(v)) = (prior.get(&i), prior.get(&j)) {
            if let (Some(a), Some(b)) = (&u.group, &v.group) {
                let pair = (a.min(b), a.max(b));
                groups
                    .entry(pair)
                    .or_insert_with(BTreeSet::new)
                    .insert((i, j));
            }
            for support in [u, v] {
                surfaces.entry(support.face.node).or_insert_with(|| {
                    support
                        .face
                        .surface_text()
                        .map(|surface| format!("{}.F{}={surface}", support.name, support.face.node))
                });
            }
            let (u, v) = (&u.name, &v.name);
            let side = reference.map(|first| {
                if first {
                    format!("{u}.F{i}")
                } else {
                    format!("{v}.F{j}")
                }
            });
            edges
                .entry(format!("edge({u}.F{i}, {v}.F{j})"))
                .and_modify(|previous| {
                    if *previous != side {
                        *previous = None;
                    }
                })
                .or_insert(side);
        } else {
            unresolved = true
        }
    }
    let found = !edges.is_empty();
    let sides = || {
        let sides = edges.values().cloned().collect::<Option<Vec<_>>>()?;
        (found && !unresolved).then(|| format!("[{}]", sides.join(", ")))
    };
    if found {
        op.value(
            "support_pair_count",
            Some(edges.len().to_string()),
            "inferred from faces",
        );
        if groups.values().map(BTreeSet::len).sum::<usize>() == edges.len() {
            let pairs = groups
                .iter()
                .map(|((a, b), edges)| format!("shared(part, {a}, {b}, count={})", edges.len()))
                .collect::<Vec<_>>();
            op.value(
                "edge_groups",
                Some(pairs.join(" + ")),
                "inferred from faces",
            );
        }
    }
    if f.record.class_name.as_deref() == Some("VarFillet_c") {
        let values = f
            .children
            .iter()
            .filter_map(|r| Some(format!("{:?}={}", r.name, mm(r.parameter.as_ref()?.value))))
            .collect::<Vec<_>>();
        op.decoded(
            "radii",
            (!values.is_empty()).then(|| format!("[{}]", values.join(", "))),
        );
        op.todo("positions");
    } else if fillet {
        let measured = radii
            .first()
            .copied()
            .filter(|r| radii.iter().all(|x| (x - r).abs() <= LENGTH_MATCH));
        op.length("radius", size, measured);
        if f.length("D2").is_some() {
            op.todo("additional_radii")
        }
    } else if let Some(corner) = f.length("D4") {
        op.length("x", Some(corner), None);
        op.length("y", f.length("D5"), None);
        op.length("z", f.length("D6"), None);
        op.todo("vertex");
    } else {
        op.length("distance", size, bevel.as_ref().map(|b| b.distance));
        if let Some(second) = second {
            op.length("distance2", Some(second), bevel.as_ref().map(|b| b.second));
            if size.is_none_or(|first| (first - second).abs() > LENGTH_MATCH) {
                op.value("reference_sides", sides(), "inferred from faces")
            }
        } else {
            op.angle("angle", angle, bevel.as_ref().map(|b| b.angle));
            if angle
                .or_else(|| bevel.map(|b| b.angle))
                .is_some_and(|a| (libm::cos(a) - libm::sin(a)).abs() > UNIT_PRECISION)
            {
                op.value("reference_sides", sides(), "inferred from faces");
            }
        }
    }
    op.value(
        "support_pairs",
        found.then(|| format!("[{}]", edges.keys().cloned().collect::<Vec<_>>().join(", "))),
        "inferred from faces",
    );
    let geometry = surfaces.into_values().flatten().collect::<Vec<_>>();
    if !geometry.is_empty() {
        op.value(
            "support_surfaces",
            Some(format!("[{}]", geometry.join(", "))),
            "inferred from faces",
        );
    }
    if found && unresolved {
        op.todo("other_edges")
    }
}

#[cfg(test)]
mod tests {
    use super::super::number;
    use super::Bevel;
    use super::mm;

    #[test]
    fn reversing_pull_reverses_lean_but_preserves_the_original_wall() {
        let wall = super::Axis {
            origin: [0., 0.002, 0.007],
            direction: [0., -0.8, 0.6],
        };
        for sign in [1., -1.] {
            let neutral = super::Axis {
                origin: [0., 0., 0.003],
                direction: [0., 0., sign],
            };
            let lean = super::planar_draft(neutral, wall, sign * libm::asin(0.6));
            assert_eq!(
                lean,
                format!(
                    ", before_normal=(0, -1, 0), fixed_point=(0, -1, 3), lean_dir=(0, {sign}, 0)"
                )
            );
        }
    }

    #[test]
    fn bevel_uses_the_same_reference_side_in_either_fin_order() {
        for (a, b) in [(0.003, 0.004), (0.004, 0.003)] {
            let bevel = Bevel::from_legs(a, b, false).expect("two perpendicular legs");
            assert_eq!(mm(bevel.distance), "4");
            assert_eq!(number(bevel.angle.to_degrees()), "36.869898");
            assert_eq!(bevel.first_support, Some(a > b));
            let swapped = Bevel::from_legs(a, b, true).expect("short reference side");
            assert_eq!(mm(swapped.distance), "3");
            assert_eq!(number(swapped.angle.to_degrees()), "53.130102");
            assert_eq!(swapped.first_support, Some(a < b));
        }
    }
}
