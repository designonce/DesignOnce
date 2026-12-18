/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! A face's marks as candidate cuts of the face when a split rebuilds it: a part of a mark that
//! bounds a region becomes an edge, and the rest stay marks of the regions they lie in.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::sync::Arc;

use golf_core::geometry::CoedgeKind;
use golf_core::geometry::Limit;
use golf_core::geometry::Mark;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::Umm;
use golf_core::geometry::meet::Meet;
use golf_core::geometry::meet::intersections;
use golf_core::part::FaceKey;
use golf_core::part::Part;

use super::FaceId;
use super::OperandEdge;
use super::arrange::LoosePart;
use super::sections::Found;
use super::sections::Section;
use super::sections::SectionCurve;
use super::tolerances::Own;
use super::tolerances::Tolerances;
use crate::OpError;

/// The faces whose marks [`add_marks`] made sections of, and the first of those sections: every
/// section from it on is a part of a mark.
pub(crate) struct MarkSections {
    pub faces: BTreeSet<FaceKey>,
    pub first: usize,
}

impl MarkSections {
    pub fn holds(&self, section: usize) -> bool {
        section >= self.first
    }
}

/// Adds to `found` the marks of each face of operand `operand` that a section cuts, as sections in
/// parts between where they meet the face's edges, its other sections and each other. Edges and
/// sections are split where a mark meets them; parts of a mark along a section are left out, as the
/// section's edge holds them.
pub(crate) fn add_marks(
    found: &mut Found,
    operands: [&Part; 2],
    operand: usize,
    tolerances: Tolerances,
) -> Result<MarkSections, OpError> {
    let part = operands[operand];
    let mut faces = BTreeSet::new();
    let mut section_cuts = BTreeMap::<usize, Vec<(f64, usize)>>::new();
    let mut made = Vec::new();
    let mut places = Vec::new();
    for (f, _) in part.marks() {
        let id = FaceId(operand, f);
        let on_face = found
            .on(id)
            .map(|(i, s, _)| (i, s.clone()))
            .collect::<Vec<_>>();
        if on_face.is_empty() {
            continue;
        }
        faces.insert(f);
        let record = part.face_record(f)?;
        let surface = record.owned_surface_local();
        let face_own = Own::face(record);
        for (place, mark) in part.face_marks(f) {
            let curve = Arc::new(mark.curve_on(surface.clone())?);
            let own = face_own.looser(Own::of(mark.tolerance));
            let range = (mark.range().0.0, mark.range().1.0);
            let mut stops = Vec::<(f64, usize)>::new();
            let mut absorbed = Vec::new();
            for e in record.edges_uncached() {
                let edge = part.edge_record(e)?;
                let (from, to) = edge.range();
                let edge_own = own.looser(found.owns.edge(operand, e));
                let meets = intersections(
                    &curve.borrowed(),
                    range,
                    &edge.curve_local(),
                    (from.0, to.0),
                    tolerances.reach(edge_own),
                );
                let near = Tolerances::same_parameter(to.0 - from.0);
                for meet in meets {
                    let Meet::Point { a, b, .. } = meet else {
                        continue;
                    };
                    let ends = edge.ends();
                    let point = if (b - from.0).abs() <= near {
                        vertex(found, operand, ends[0])?
                    } else if (to.0 - b).abs() <= near {
                        vertex(found, operand, ends[1])?
                    } else {
                        let id = found
                            .points
                            .id_within(edge.curve_local().point(Umm(b)), edge_own);
                        found
                            .splits
                            .entry(OperandEdge(operand, e))
                            .or_default()
                            .push((b, id));
                        id
                    };
                    stops.push((a, point));
                }
            }
            for (i, section) in &on_face {
                let reach = tolerances.reach(own.looser(Own::of(section.tolerance)));
                let meets = match &section.curve {
                    SectionCurve::New(c) => intersections(
                        &curve.borrowed(),
                        range,
                        &c.borrowed(),
                        section.range,
                        reach,
                    ),
                    SectionCurve::Edge(_) => {
                        match section.curve(operands.map(|part| part.view())) {
                            Some(c) => {
                                intersections(&curve.borrowed(), range, &c, section.range, reach)
                            }
                            None => Vec::new(),
                        }
                    }
                };
                let mut crossings = Vec::new();
                for meet in meets {
                    match meet {
                        Meet::Point { a, b, point, .. } => {
                            let id = found.points.id_within(point, own);
                            crossings.push((b, id));
                            stops.push((a, id));
                        }
                        Meet::Overlap { a, b } => {
                            absorbed.push((a.0.min(a.1), a.0.max(a.1)));
                            for (ta, tb) in [(a.0, b.0), (a.1, b.1)] {
                                let id = found.points.id_within(curve.point(Umm(ta)), own);
                                crossings.push((tb, id));
                                stops.push((ta, id));
                            }
                        }
                    }
                }
                let (r0, r1) = section.range;
                let near = Tolerances::same_parameter(r1 - r0);
                for (b, id) in crossings {
                    if (b - r0).abs() <= near {
                        found.points.join(id, section.ends[0]);
                    } else if (r1 - b).abs() <= near {
                        found.points.join(id, section.ends[1]);
                    } else {
                        section_cuts.entry(*i).or_default().push((b, id));
                    }
                }
            }
            let reach = tolerances.reach(own);
            found
                .kept_points
                .extend(stops.iter().map(|&(t, _)| (curve.point(Umm(t)), reach)));
            for (from, to, ends, closed) in
                parts(found, &curve, range, stops, own, tolerances.reach(own))
            {
                let middle = (from + to) / 2.;
                if absorbed.iter().any(|&(a, b)| a <= middle && middle <= b) {
                    continue;
                }
                places.push((id, place));
                made.push(Section {
                    curve: SectionCurve::New(curve.clone()),
                    range: (from, to),
                    ends,
                    closed,
                    cuts: vec![(id, id, (**mark.pcurve()).clone())],
                    tolerance: tolerances.base().max(mark.tolerance),
                    touching: false,
                    apart: None,
                });
            }
        }
    }
    for (i, mut cuts) in section_cuts {
        cuts.sort_by(super::cmp_f64_first);
        cuts.dedup_by(|x, y| x.1 == y.1);
        let mut parts = found.sections[i].parts(cuts).into_iter();
        if let Some(first) = parts.next() {
            found.sections[i] = first;
        }
        found.sections.extend(parts);
    }
    for list in found.splits.values_mut() {
        list.sort_by(super::cmp_f64_first);
        list.dedup_by(|x, y| x.1 == y.1);
    }
    let first = found.sections.len();
    found.sections.extend(made);
    found.first_mark = first;
    found.mark_places = places;
    Ok(MarkSections { faces, first })
}

fn vertex(found: &Found, operand: usize, v: golf_core::part::VertexKey) -> Result<usize, OpError> {
    found
        .vertices
        .get(&(operand, v))
        .copied()
        .ok_or(OpError::Invalid("an edge's end has no vertex"))
}

/// The curve over `range` in parts between `stops`, each with its range, the points at its ends
/// and whether it is the whole of a closed curve. An end of the range that is no stop is a point of
/// its own.
fn parts(
    found: &mut Found,
    curve: &SpaceCurve,
    (from, to): (f64, f64),
    mut stops: Vec<(f64, usize)>,
    own: Own,
    reach: f64,
) -> Vec<(f64, f64, [usize; 2], bool)> {
    let near = Tolerances::same_parameter(to - from);
    stops.sort_by(super::cmp_f64_first);
    let mut merged = Vec::<(f64, usize)>::new();
    for (t, id) in stops {
        match merged.last() {
            Some(&(last, other)) if t - last <= near => found.points.join(id, other),
            _ => merged.push((t.clamp(from, to), id)),
        }
    }
    let start = curve.point(Umm(from));
    let closed = (start - curve.point(Umm(to))).length() <= reach;
    if merged.is_empty() {
        let id = found.points.id_within(start, own);
        let end = match closed {
            true => id,
            false => found.points.id_within(curve.point(Umm(to)), own),
        };
        return vec![(from, to, [id, end], closed)];
    }
    if merged[0].0 - from > near {
        let id = match closed {
            true => merged[merged.len() - 1].1,
            false => found.points.id_within(start, own),
        };
        merged.insert(0, (from, id));
    }
    if to - merged[merged.len() - 1].0 > near {
        let id = match closed {
            true => merged[0].1,
            false => found.points.id_within(curve.point(Umm(to)), own),
        };
        merged.push((to, id));
    }
    merged
        .windows(2)
        .filter(|w| w[1].0 - w[0].0 > near)
        .map(|w| (w[0].0, w[1].0, [w[0].1, w[1].1], false))
        .collect()
}

/// Each part of `loose` that lies on face `face` of the first operand, as a mark on that face, with
/// the mark of that operand it is a piece of, where it is a part of a mark or `all` takes every
/// loose part.
pub(crate) fn loose_marks(
    found: &Found,
    face: FaceKey,
    loose: &[LoosePart],
    marks: &MarkSections,
    all: bool,
) -> Result<Vec<(FaceKey, Mark, Option<golf_core::part::MarkKey>)>, OpError> {
    loose
        .iter()
        .filter(|(s, ..)| all || marks.holds(*s))
        .filter_map(|&(s, from, to)| {
            let section = &found.sections[s];
            let (_, _, pcurve) = section.cuts.iter().find(|(f, ..)| *f == FaceId(0, face))?;
            let origin = s
                .checked_sub(found.first_mark)
                .and_then(|i| found.mark_places.get(i))
                .filter(|(f, _)| f.0 == 0)
                .map(|&(_, key)| key);
            Some(
                Mark::new(pcurve.clone(), (Umm(from), Umm(to)), section.tolerance)
                    .map(|mark| (face, mark, origin))
                    .map_err(OpError::from),
            )
        })
        .collect()
}

/// A part of a cut that ends close to its face's boundary without meeting it: it would have
/// joined the boundary, so it is no mark.
const UNJOINED_END: OpError =
    OpError::Unsupported("a cut that ends near its face's boundary without meeting it");

/// Two parts of cuts that end close to each other without meeting.
const UNJOINED_ENDS: OpError =
    OpError::Unsupported("cuts that end near each other without meeting");

/// A part of where two faces cross that ends inside a face, away from any edge of the other
/// part that bounds only one face, as a sheet's edge does.
const CROSSING_ENDS: OpError =
    OpError::Unsupported("where two faces cross, a curve that ends inside a face");

/// How many times their reach from the boundary, or from each other, the free ends of cuts are
/// taken to have been meant to meet it: further than their reach, so not found to meet, but near.
const JOIN_SHARE: f64 = 2.;

/// Whether the edge passes within `distance` of `p`.
fn within(
    edge: &golf_core::part::Edge,
    p: golf_spaces::Point3,
    distance: f64,
) -> Result<bool, OpError> {
    let curve = edge.curve_local();
    let (lo, hi) = edge.range();
    let t = curve.project(&p, None)?;
    let t = Umm(t.0.clamp(lo.0, hi.0));
    Ok((curve.point(t) - p).length() <= distance)
}

/// Refuses the parts of `loose` on face `face` of `operands[0]` that are no marks of the face but
/// signs that a cut failed to join: one with an end inside the face, at no point of its boundary,
/// that lies within `epsilon` of the boundary in the face's parameters, or within [`JOIN_SHARE`]
/// times its reach of the boundary or of another such end; or, where two faces cross, one with such an end at no edge of `operands[1]` that only
/// one face uses. Parts of the face's own marks are not checked.
pub(crate) fn check_loose(
    found: &Found,
    operands: [&Part; 2],
    face: FaceKey,
    loose: &[LoosePart],
    marks: &MarkSections,
    epsilon: f64,
    tolerances: Tolerances,
) -> Result<(), OpError> {
    let model = operands[0];
    let record = model.face_record(face)?;
    let mut boundary = BTreeSet::new();
    for e in record.edges_uncached() {
        let edge = model.edge_record(e)?;
        for v in edge.ends() {
            if let Some(&id) = found.vertices.get(&(0, v)) {
                boundary.insert(found.points.root(id));
            }
        }
        for &(_, id) in found.splits.get(&OperandEdge(0, e)).into_iter().flatten() {
            boundary.insert(found.points.root(id));
        }
    }
    let query = model.face(face)?;
    let domain = query.domain()?;
    let Some(parametric) = domain.parametric() else {
        return Ok(());
    };
    let periods = record.surface_local().geometry.periods();
    let tool = operands[1];
    let uses = tool
        .faces()
        .flat_map(|(_, f)| f.loops().iter().flatten().map(|c| c.edge_key()))
        .fold(
            BTreeMap::<golf_core::part::EdgeKey, usize>::new(),
            |mut uses, e| {
                *uses.entry(e).or_default() += 1;
                uses
            },
        );
    let mut free = Vec::new();
    for &(s, from, to) in loose.iter().filter(|(s, ..)| !marks.holds(*s)) {
        let section = &found.sections[s];
        let Some((_, other, pcurve)) = section.cuts.iter().find(|(f, ..)| *f == FaceId(0, face))
        else {
            continue;
        };
        let reach = tolerances.reach(Own::of(section.tolerance));
        let near = Tolerances::same_parameter(section.range.1 - section.range.0);
        for u in [from, to] {
            let id = match u {
                u if (u - section.range.0).abs() <= near => section.ends[0],
                u if (u - section.range.1).abs() <= near => section.ends[1],
                // An end inside the section meets another part of a cut there.
                _ => continue,
            };
            let root = found.points.root(id);
            if boundary.contains(&root) {
                continue;
            }
            let uv = parametric
                .domain
                .in_period_window(periods, pcurve.point(Umm(u)));
            // An end on a side of the period window is near no edge there: the face carries on
            // across the side.
            let on_side_only = || {
                let loops = parametric.domain.loops();
                parametric
                    .domain
                    .coedges_near(uv, epsilon)
                    .iter()
                    .all(|&((l, c), _)| {
                        matches!(
                            loops[l].coedges[c].kind,
                            CoedgeKind::Limit(Limit::Period { .. })
                        )
                    })
            };
            match parametric.domain.locate(uv, epsilon) {
                golf_core::geometry::Location::Inside => {}
                golf_core::geometry::Location::On if on_side_only() => {}
                _ => return Err(UNJOINED_END),
            }
            let Some(p) = section.point(operands.map(|part| part.view()), u) else {
                continue;
            };
            for e in record.edges_uncached() {
                if within(model.edge_record(e)?, p, JOIN_SHARE * reach)? {
                    return Err(UNJOINED_END);
                }
            }
            if other.0 == 1 && matches!(section.curve, SectionCurve::New(_)) {
                let mut on_free_edge = false;
                for (&e, _) in uses.iter().filter(|(_, n)| **n == 1) {
                    on_free_edge |= within(tool.edge_record(e)?, p, reach)?;
                }
                if !on_free_edge {
                    return Err(CROSSING_ENDS);
                }
            }
            free.push((p, root, reach));
        }
    }
    for (i, &(p, a, reach)) in free.iter().enumerate() {
        if free[i + 1..]
            .iter()
            .any(|&(q, b, r)| a != b && (p - q).length() <= JOIN_SHARE * reach.max(r))
        {
            return Err(UNJOINED_ENDS);
        }
    }
    Ok(())
}
