/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! A copy's FACE_ID_2001 contains the seed's entire identity, including
//! its timestamp and, for a pattern of patterns, the earlier copy indices.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::f64::consts::TAU;

use super::Binding;
use super::Feature;
use super::geometry::Axis;
use super::geometry::Face;
use super::geometry::Reference;
use super::geometry::UNIT_PRECISION;
use super::geometry::Vector;
use super::geometry::add;
use super::geometry::cross;
use super::geometry::dot;
use super::geometry::length;
use super::geometry::parallel;
use super::geometry::references;
use super::geometry::scale;
use super::geometry::sub;
use super::geometry::unit;
use super::hole::Drill;
use super::mm;
use super::number;
use super::vector;
use crate::archive::i32_at;
use crate::check::LENGTH_MATCH;
use crate::tree::parameter_offset;

struct Copy<'a> {
    index: [i32; 2],
    seed: &'a [i32],
}

impl<'a> Copy<'a> {
    fn read(id: &'a [i32]) -> Option<Self> {
        let (index, seed) = match id {
            [56 | 59, _, _, 0, seed @ ..] => ([0, 0], seed),
            [52, _, _, 0, i, seed @ ..] => ([*i, 0], seed),
            [57 | 124, _, _, 0, i, j, seed @ ..] => ([*i, *j], seed),
            _ => return None,
        };
        (seed.len() >= 5 && seed[3] == 0 && index.iter().all(|&i| i >= 0))
            .then_some(Self { index, seed })
    }
}

// Use the basis surface's own origin. Trimming the face later moves
// its centroid but usually keeps the origin and its transformed copy.
fn anchor(face: &Face<'_>) -> Option<Vector> {
    let s = face.surface?;
    s.vector("pvec").or_else(|| s.vector("centre"))
}

struct Seed {
    number: usize,
    kind: &'static str,
    drill: Option<Drill>,
}

impl Seed {
    fn mirror_result(&self, mirror: &str) -> String {
        format!("{mirror}_from_b{}", self.number)
    }

    fn action(&self, plane: Option<Axis>, binding: &str) -> String {
        let name = format!("b{}", self.number);
        if let Some(plane) = plane {
            let result = self.mirror_result(binding);
            return match self.kind {
                "cut" | "revolve_cut" => {
                    format!("cut(reflect_tool({name}, plane), result={result})")
                }
                "extrude" | "revolve" => {
                    format!("add(reflect_tool({name}, plane), result={result})")
                }
                "hole" => match self.drill.as_ref().and_then(|d| d.reflected(plane)) {
                    Some(args) => format!("drill(seed={name}, {args})"),
                    None => format!("reflect_drill({name}, plane)"),
                },
                other => format!("reflect_feature({other}, {name}, plane)"),
            };
        }
        match self.kind {
            "cut" | "revolve_cut" => format!("cut_tool({name})"),
            "extrude" | "revolve" => format!("add_tool({name})"),
            "hole" => format!("drill({name})"),
            other => format!("{other}({name})"),
        }
    }
}

#[derive(Default)]
pub(super) struct Sources<'a> {
    seeds: BTreeMap<i32, Seed>,
    originals: BTreeMap<&'a [i32], &'a Face<'a>>,
}

struct Pair<'a> {
    copy: Copy<'a>,
    from: Vector,
    to: Vector,
    same_body: Option<bool>,
}

impl<'a> Sources<'a> {
    pub fn remember(
        &mut self,
        f: &'a Feature<'a>,
        number: usize,
        kind: &'static str,
        drill: Option<Drill>,
    ) {
        if let Some(id) = f.record.id {
            self.seeds.insert(
                id,
                Seed {
                    number,
                    kind,
                    drill,
                },
            );
        }
        self.originals.extend(
            f.faces
                .iter()
                .filter(|face| !face.shared)
                .map(|face| (face.identity.as_slice(), face)),
        );
    }

    pub fn shell(&self, op: &mut Binding, f: &Feature<'_>) {
        // Shell identities nest the face that was offset. The most
        // common signed separation gives the default wall thickness.
        let mut offsets = BTreeMap::new();
        for face in f
            .faces
            .iter()
            .filter(|face| !face.shared && face.id.kind == 65)
        {
            let Some(source) = face.identity.get(4..).and_then(|id| self.originals.get(id)) else {
                continue;
            };
            if let Some(d) = separation(source, face).filter(|d| d.abs() > LENGTH_MATCH) {
                let (count, _) = offsets.entry(mm(d)).or_insert((0, d));
                *count += 1;
            }
        }
        let measured = offsets.into_values().max_by_key(|v| v.0).map(|(_, d)| d);
        op.length("thickness", f.length("D1"), measured.map(f64::abs));
        op.value(
            "outward",
            measured.map(|d| (d > 0.).to_string()),
            "inferred from faces",
        );
        if let Some(d) = f.length("D2") {
            op.length("thickness2", Some(d), None)
        }
        op.todo("open_faces");
    }

    pub fn mirror_tool(&self, mirror: &str, face: &Face<'_>) -> Option<String> {
        let copy = Copy::read(&face.identity)?;
        let seed = self.seeds.get(&copy.seed[1])?;
        matches!(seed.kind, "extrude" | "cut" | "revolve" | "revolve_cut")
            .then(|| seed.mirror_result(mirror))
    }

    pub fn parameters(&self, op: &mut Binding, f: &Feature<'_>, kind: &str, binding: &str) {
        let mut seeds = BTreeMap::new();
        let mut missing = false;
        let mut pairs = Vec::new();
        for face in f.faces {
            let Some(copy) = Copy::read(&face.identity) else {
                missing = true;
                continue;
            };
            if let Some(seed) = self.seeds.get(&copy.seed[1]) {
                seeds.insert(seed.number, seed);
            } else {
                missing = true
            }
            if !face.shared
                && let Some(original) = self.originals.get(copy.seed)
                && let (Some(from), Some(to)) = (anchor(original), anchor(face))
            {
                let body = original.body;
                pairs.push(Pair {
                    copy,
                    from,
                    to,
                    same_body: body.zip(face.body).map(|(a, b)| a == b),
                });
            }
        }
        let any = !seeds.is_empty();
        op.decoded(
            "seeds",
            any.then(|| {
                format!(
                    "[{}]",
                    seeds
                        .keys()
                        .map(|n| format!("b{n}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }),
        );
        if missing && any {
            op.todo("other_seeds")
        }
        let bytes = f.bytes();
        let mut refs = f
            .version
            .into_iter()
            .flat_map(|v| references(&bytes, v, kind == "mirror"));
        let mut plane = None;
        match kind {
            "mirror" => {
                plane = mirror(op, f, refs.next().map(|r| r.axis), &pairs);
                if plane.is_none() {
                    return;
                }
            }
            "linear_pattern" => linear(op, f, &mut refs, &pairs),
            _ => circular(op, f, refs.next(), &pairs),
        }
        // Apply transforms to the seed features in construction order.
        // A boolean cut needs a copy of the tool, not the resulting body.
        if any {
            let actions = seeds
                .values()
                .map(|seed| seed.action(plane, binding))
                .collect::<Vec<_>>();
            op.value(
                "repeat",
                Some(format!("[{}]", actions.join(", "))),
                "inferred from seeds",
            );
        }
    }
}

fn separation(original: &Face<'_>, wall: &Face<'_>) -> Option<f64> {
    let (a, b) = (original.surface?, wall.surface?);
    if a.type_name() != b.type_name() {
        return None;
    }
    let distance = match a.type_name() {
        "PLANE" if parallel(a.vector("normal")?, b.vector("normal")?) => dot(
            sub(b.vector("pvec")?, a.vector("pvec")?),
            a.vector("normal")?,
        ),
        "CYLINDER" if Axis::surface(a)?.same_line(Axis::surface(b)?) => {
            b.real("radius")? - a.real("radius")?
        }
        _ => return None,
    };
    Some(if original.sense? == a.char("sense")? {
        distance
    } else {
        -distance
    })
}

fn bisector(a: Vector, b: Vector) -> Option<Axis> {
    Some(Axis {
        origin: scale(add(a, b), 0.5),
        direction: unit(sub(b, a))?,
    })
}

fn mirror(
    op: &mut Binding,
    f: &Feature<'_>,
    decoded: Option<Axis>,
    pairs: &[Pair<'_>],
) -> Option<Axis> {
    let body = match f.record.class_name.as_deref() {
        Some("moMirrorSolid_c") => Some(true),
        Some("moMirrorPattern_c") => Some(false),
        _ => f.faces.first().map(|face| face.id.kind == 56),
    };
    op.decoded(
        "mode",
        body.map(|b| if b { "body".into() } else { "features".into() }),
    );
    let measured = pairs.iter().find_map(|p| bisector(p.from, p.to));
    let observed = measured.map(|m| {
        let same = decoded.filter(|d| {
            parallel(d.direction, m.direction)
                && dot(d.direction, sub(d.origin, m.origin)).abs() <= LENGTH_MATCH
        });
        same.unwrap_or(m).plane_text()
    });
    op.checked("plane", decoded.map(Axis::plane_text), observed);
    if body == Some(true) {
        // A later combine or split can change this observation.
        let mut matches = pairs.iter().filter_map(|p| p.same_body);
        let merged = matches
            .next()
            .filter(|&first| matches.all(|same| same == first));
        op.value(
            "merge",
            merged.map(|v| v.to_string()),
            "inferred from faces",
        );
    }
    if body == Some(false) {
        decoded.or(measured)
    } else {
        None
    }
}

// Integer parameters put an i32 in the same slot as the length's f64.
// Display dimensions sometimes rename both the count and the pitch.
fn count(f: &Feature<'_>, names: &[&str]) -> Option<i32> {
    f.children
        .iter()
        .find_map(|r| {
            if !names.contains(&r.name.as_str()) {
                return None;
            }
            let n = i32_at(&r.raw, parameter_offset(r, f.version)?)?;
            (n > 0).then_some(n)
        })
        .or_else(|| {
            let d = f
                .keyword?
                .dimensions
                .iter()
                .find(|d| names.contains(&d.name.as_str()))?;
            d.text.parse::<i32>().ok().filter(|&n| n > 0)
        })
}

fn ordinals(f: &Feature<'_>, axis: usize) -> BTreeSet<i32> {
    f.faces
        .iter()
        .filter_map(|face| Some(Copy::read(&face.identity)?.index[axis]))
        .collect()
}

fn instances(op: &mut Binding, key: &str, n: Option<i32>, indices: &BTreeSet<i32>) -> Option<i32> {
    let observed = indices
        .last()
        .filter(|&&i| i > 0)
        .and_then(|i| i.checked_add(1));
    op.checked(
        key,
        n.map(|v| v.to_string()),
        observed.map(|v| v.to_string()),
    );
    if let Some(max) = observed
        && usize::try_from(max - 1).ok() != Some(indices.range(1..).count())
    {
        // An index can be missing because the user skipped it, or
        // because a later operation removed all its faces.
        op.todo(&format!("{key}_skips"));
    }
    n.or(observed)
}

// Rebuilt blends can have a different basis. Prefer the displacement
// that recurs across distinct surfaces or copies.
fn translation(pairs: &[Pair<'_>], axis: usize) -> Option<(Vector, f64)> {
    let mut votes = BTreeMap::new();
    for pair in pairs {
        let index = pair.copy.index;
        if index[axis] == 0 || index[1 - axis] != 0 {
            continue;
        }
        let delta = scale(sub(pair.to, pair.from), f64::from(index[axis]).recip());
        let Some(direction) = unit(delta) else {
            continue;
        };
        let entry = votes
            .entry(vector(delta, mm))
            .or_insert((0, (direction, length(delta))));
        entry.0 += 1;
    }
    votes.into_values().max_by_key(|v| v.0).map(|(_, v)| v)
}

fn linear(
    op: &mut Binding,
    f: &Feature<'_>,
    refs: &mut impl Iterator<Item = Reference>,
    pairs: &[Pair<'_>],
) {
    for i in 0..2 {
        let indices = ordinals(f, i);
        let (n, pitch, suffix) = if i == 0 {
            (
                count(f, &["D1", "Num_threads"]),
                f.length("D3").or_else(|| f.length("Advance")),
                "",
            )
        } else {
            let n = count(f, &["D2"]);
            if !n.is_some_and(|n| n > 1) && !indices.iter().any(|&j| j > 0) {
                break;
            }
            (n, f.length("D4"), "2")
        };
        instances(op, &format!("count{suffix}"), n, &indices);
        let measured = translation(pairs, i);
        let observed = measured.map(|m| m.0);
        let axis = refs.next().map(|r| r.axis.direction);
        let text = |v| vector(v, number);
        if let Some(axis) = axis {
            let sense = observed
                .filter(|&d| parallel(d, axis))
                .map(|d| dot(d, axis) < 0.);
            op.checked(
                &format!("axis{suffix}"),
                Some(text(axis)),
                observed.map(|d| {
                    if dot(d, axis) < 0. {
                        text(scale(d, -1.))
                    } else {
                        text(d)
                    }
                }),
            );
            op.value(
                &format!("reverse{suffix}"),
                sense.map(|s| s.to_string()),
                "inferred from faces",
            );
        } else {
            op.value(
                &format!("dir{suffix}"),
                observed.map(text),
                "inferred from faces",
            );
        }
        op.length(&format!("pitch{suffix}"), pitch, measured.map(|m| m.1));
    }
}

// Two successive chords determine a circle, independently of the
// selected axis. The normal follows the copies in right-hand order.
fn rotation(a: Vector, b: Vector, c: Vector) -> Option<(Axis, f64)> {
    let first = sub(b, a);
    let second = sub(c, b);
    if (length(first) - length(second)).abs() > LENGTH_MATCH {
        return None;
    }
    let (u, v) = (unit(first)?, unit(second)?);
    let normal = cross(u, v);
    let sine = length(normal);
    if sine <= UNIT_PRECISION {
        return None;
    }
    let direction = scale(normal, sine.recip());
    let angle = libm::atan2(sine, dot(u, v));
    let offset = scale(cross(direction, first), 0.5 / libm::tan(angle * 0.5));
    let origin = add(scale(add(a, b), 0.5), offset);
    Some((Axis { origin, direction }, angle))
}

fn observed_rotation(pairs: &[Pair<'_>]) -> Option<(Axis, f64)> {
    let mut first = BTreeMap::new();
    for p in pairs {
        if p.copy.index == [1, 0] {
            first.insert(p.copy.seed, p.to);
        }
    }
    pairs
        .iter()
        .filter(|p| p.copy.index == [2, 0])
        .find_map(|p| rotation(p.from, *first.get(p.copy.seed)?, p.to))
}

fn circular(op: &mut Binding, f: &Feature<'_>, reference: Option<Reference>, pairs: &[Pair<'_>]) {
    let n = count(
        f,
        &[
            "D1",
            "Count",
            "Num_teeth",
            "Bolt Hole Quantity",
            "Qty. of Bolts",
        ],
    );
    let total = instances(op, "count", n, &ordinals(f, 0));
    let measured = observed_rotation(pairs);
    let axis = reference.as_ref().map(|r| r.axis);
    let observed = measured.map(|(a, _)| axis.filter(|d| d.same_line(a)).unwrap_or(a).text());
    op.checked("axis", axis.map(Axis::text), observed);
    let turn = measured.and_then(|(a, _)| match axis {
        Some(d) if parallel(d.direction, a.direction) => Some(dot(d.direction, a.direction) < 0.),
        None => Some(false),
        _ => None,
    });
    op.checked(
        "reverse",
        reference.and_then(|r| r.reverse).map(|v| v.to_string()),
        turn.map(|v| v.to_string()),
    );
    let span = f.angle("D3");
    let step = f.angle("D2").or_else(|| f.angle("Angle"));
    let observed = measured.map(|(_, angle)| angle);
    if let Some(span) = span {
        op.angle("span", Some(span), None);
        let pitch = n.filter(|&n| n > 1).map(|n| {
            // A full turn excludes the duplicate of the first copy.
            let intervals = if (span - TAU).abs() <= UNIT_PRECISION {
                n
            } else {
                n - 1
            };
            span / f64::from(intervals)
        });
        if pitch.is_some() || observed.is_some() {
            op.angle("step", pitch, observed)
        }
    } else {
        op.angle("step", step, observed);
    }
    if total == Some(1) || ordinals(f, 1).iter().any(|&i| i > 0) {
        op.todo("second_direction")
    }
}

#[cfg(test)]
mod tests {
    use super::Copy;
    use super::bisector;
    use super::references;

    #[test]
    fn nested_id_keeps_the_whole_seed_including_its_ordinal() {
        let id = [59, 49, 23, 0, 52, 44, 22, 0, 3, 81, 33, 21, 0, 1, 0, 0];
        let mirror = Copy::read(&id).expect("mirror");
        assert_eq!(mirror.seed, &id[4..]);
        let copy = Copy::read(mirror.seed).expect("pattern");
        assert_eq!(copy.index, [3, 0]);
        assert_eq!(copy.seed, &id[9..]);
        assert!(Copy::read(&id[..8]).is_none());
    }

    #[test]
    fn plane_reference_and_reflected_origins_give_the_same_offset() {
        let mut b = (-12345_i32).to_le_bytes().repeat(2);
        b.resize(56, 0);
        b.extend(
            [0., 0., 0.003, 0., 0., 1.]
                .into_iter()
                .flat_map(f64::to_le_bytes),
        );
        let reference = references(&b, 9000, true).next().expect("plane");
        let inferred = bisector([0., 0., -0.001], [0., 0., 0.007]).expect("distinct origins");
        assert_eq!(reference.axis.plane_text(), inferred.plane_text());
        assert!(references(&b[..b.len() - 1], 9000, true).next().is_none());
    }

    #[test]
    fn successive_copy_origins_give_the_axis_and_step() {
        let (axis, angle) =
            super::rotation([0.01, 0., 0.], [0., 0.01, 0.], [-0.01, 0., 0.]).expect("quarter turn");
        assert_eq!(axis.text(), "axis(point=(0, 0, 0), dir=(0, 0, 1))");
        assert_eq!(super::number(angle.to_degrees()), "90");
        assert!(super::rotation([0.; 3], [1., 0., 0.], [2., 0., 0.]).is_none());
    }
}
