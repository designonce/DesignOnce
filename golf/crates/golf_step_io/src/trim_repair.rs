/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::HashMap;
use std::sync::Arc;

use golf_core::geometry::BoundDomain;
use golf_core::geometry::ChordLeaf;
use golf_core::geometry::Coedge;
use golf_core::geometry::Curve;
use golf_core::geometry::Domain;
use golf_core::geometry::DomainCoedge;
use golf_core::geometry::FaceKey;
use golf_core::geometry::LoopCrossing;
use golf_core::geometry::NurbsCurve;
use golf_core::geometry::Pcurve;
use golf_core::geometry::Umm;
use golf_core::geometry::meet::Ranged;
use golf_core::geometry::precision::measure_coedge;
use golf_core::mesh::EdgePlans;
use golf_core::mesh::MeshError;
use golf_core::mesh::MeshScope;
use golf_core::mesh::Tolerance;
use golf_core::mesh::UvSource;
use golf_core::mesh::mesh_face;
use golf_core::nurbs::KnotVector;
use golf_core::nurbs::Spline;
use golf_core::part::OperationError;
use golf_core::part::Part;
use golf_spaces::Vector2;
use golf_spaces::rounding;
use golf_step::Id;

use crate::Problem;
use crate::ReadWarning;
use crate::error::problem;

// Mesh probe settings are selection policy, not geometric tolerances.
const PROBE_CHORD_SHARE: f64 = 1e-3;
const PROBE_ANGLE: f64 = 0.5;
const PROBE_FACTORS: [f64; 3] = [1., 0.5, 0.25];
/// Sample intervals for locating a wrong-side tail and checking its direction; not a continuous bound.
const SEARCH_SAMPLES: usize = 4096;
/// Iteration budget for tail-width, join and admissible-scale searches.
const SEARCH_STEPS: usize = 64;
/// Interpolation intervals for the replacement tail.
const TAIL_INTERVALS: usize = 64;

type Attempt = Result<Option<(Part, FaceKey)>, Box<dyn std::error::Error>>;

pub(crate) fn repair(
    part: &mut Part,
    faces: &mut HashMap<Id, FaceKey>,
    warnings: &mut Vec<ReadWarning>,
) {
    let mut sources = faces.keys().copied().collect::<Vec<_>>();
    sources.sort();
    for id in sources {
        // A failed construction or acceptance check leaves the original part untouched.
        if let Ok(Some((repaired, key))) = candidate(part, faces[&id]) {
            *part = repaired;
            faces.insert(id, key);
            warnings.push(problem(id, Problem::RepairedFaceTrims));
        }
    }
}

fn candidate(part: &Part, key: FaceKey) -> Attempt {
    let query = part.face(key)?;
    let bound = query.bound_domain()?;
    let Some(parametric) = bound.domain.parametric() else {
        return Ok(None);
    };
    let domain = &parametric.domain;
    if !local_candidate(domain, &bound) || !domain.loops_cross() {
        return Ok(None);
    }
    let Some(owner) = part.bodies().find_map(|(body, _)| {
        let owner = golf_core::geometry::Owner::Body(body);
        part.owner_members(owner)
            .ok()
            .filter(|members| members.faces.contains(&key))
            .map(|_| owner)
    }) else {
        return Ok(None);
    };
    let h = golf_core::mesh::size(part) * PROBE_CHORD_SHARE;
    for factor in PROBE_FACTORS {
        let tolerance = Tolerance::new(h * factor, PROBE_ANGLE);
        let scope = MeshScope::of_owner_faces(part, owner, &[key], UvSource::Pcurve)?;
        let plans = EdgePlans::plan_all(part, scope.members(), &tolerance)?.plans;
        if !matches!(
            mesh_face(
                &scope,
                key,
                &plans,
                golf_core::part::BASE_TOLERANCE,
                &tolerance
            ),
            Err(MeshError::SelfIntersectingBoundary { .. })
        ) {
            return Ok(None);
        }
    }
    let crossings = domain.loop_crossings();
    let [LoopCrossing::At(at)] = crossings.as_slice() else {
        return Ok(None);
    };
    let mut near = domain
        .loops()
        .iter()
        .enumerate()
        .flat_map(|(li, row)| {
            row.coedges
                .iter()
                .enumerate()
                .map(move |(ci, coedge)| (li, ci, coedge))
        })
        .map(|(li, ci, coedge)| {
            let (a, b) = coedge.ends();
            (
                Ranged::new(&coedge.pcurve, (a.0, b.0)).nearest(at.0),
                li,
                ci,
                coedge,
            )
        })
        .collect::<Vec<_>>();
    near.sort_by(|a, b| a.0.distance.total_cmp(&b.0.distance));
    let [a, b, ..] = near.as_slice() else {
        return Ok(None);
    };
    let count = domain.loops()[a.1].coedges.len();
    if a.1 != b.1 || !((a.2 + 1) % count == b.2 || (b.2 + 1) % count == a.2) {
        return Ok(None);
    }
    let (Some(a_id), Some(b_id)) = (a.3.edge(), b.3.edge()) else {
        return Ok(None);
    };
    let surface = query.surface_local();
    let (a_edge, b_edge) = (bound.edge(a_id)?, bound.edge(b_id)?);
    let a_gap =
        measure_coedge(a_edge.curve_local(), a_edge.range, surface.as_ref(), None).curve_to_surface;
    let b_gap =
        measure_coedge(b_edge.curve_local(), b_edge.range, surface.as_ref(), None).curve_to_surface;
    let (Some(a_gap), Some(b_gap)) = (a_gap, b_gap) else {
        return Ok(None);
    };
    let (keep, change, keep_edge, edge, id) = if a_gap < b_gap {
        (a, b, a_edge, b_edge, b_id)
    } else {
        (b, a, b_edge, a_edge, a_id)
    };
    // The first supported construction changes an unsplit spline's natural end tail.
    let old = &change.3.pcurve;
    if !keep_edge.ends().contains(&edge.ends()[1])
        || keep_edge.ends().contains(&edge.ends()[0])
        || old.domain() != edge.range
        || !matches!(old.curve(), Curve::Nurbs(_))
    {
        return Ok(None);
    }
    let changed_edge = bound.bindings.edges[&id].key;
    let uses = query
        .record()
        .loops()
        .iter()
        .enumerate()
        .flat_map(|(li, row)| {
            row.iter()
                .enumerate()
                .filter_map(move |(ci, c)| (c.edge.key == changed_edge).then_some((li, ci)))
        })
        .collect::<Vec<_>>();
    let [(li, ci)] = uses.as_slice() else {
        return Ok(None);
    };
    let Some(gap) = query.precision()?[*li][*ci].curve_to_surface else {
        return Ok(None);
    };
    let allowance = edge.tolerance.min(gap);
    let tail = Tail::new(old, &keep.3.pcurve, change.0.u, edge.range)?;
    let Some(tail) = tail else { return Ok(None) };
    let measure = |pcurve: &Pcurve, range| {
        measure_coedge(edge.curve_local(), range, surface.as_ref(), Some(pcurve)).pcurve_to_curve
    };
    let Some(original) = measure(old, edge.range) else {
        return Ok(None);
    };
    let accepts = |pc: &Pcurve| {
        measure(pc, edge.range)
            .is_some_and(|distance| distance <= allowance && distance <= original)
            && measure(pc, (Umm(tail.start), edge.range.1))
                .is_some_and(|distance| distance <= allowance)
    };
    let mut pc = tail.pcurve(1.)?;
    if !accepts(&pc) {
        if !accepts(&tail.pcurve(0.)?) {
            return Ok(None);
        }
        let (mut low, mut high) = (0., 1.);
        for _ in 0..SEARCH_STEPS {
            let middle = (low + high) / 2.;
            if accepts(&tail.pcurve(middle)?) {
                low = middle;
            } else {
                high = middle;
            }
        }
        if low == 0. {
            return Ok(None);
        }
        pc = tail.pcurve(low)?;
    }
    let rounding = rounding::of(rounding::size_of([
        old.point(edge.range.0).0,
        old.point(edge.range.1).0,
    ]));
    if [edge.range.0, Umm(tail.start), edge.range.1]
        .into_iter()
        .any(|u| old.point(u).0.distance(pc.point(u).0) > rounding)
        || (0..=SEARCH_SAMPLES).any(|i| {
            let u = Umm(edge.range.0.0
                + (edge.range.1.0 - edge.range.0.0) * i as f64 / SEARCH_SAMPLES as f64);
            old.tangent(u).dot(pc.tangent(u)) <= 0.
                || (u.0 < tail.start && old.point(u).0.distance(pc.point(u).0) > rounding)
        })
    {
        return Ok(None);
    }
    let mut loops = query.record().key_loops();
    let coedge = &mut loops[*li][*ci];
    *coedge = Coedge::new(coedge.edge, coedge.reversed).with_pcurve(Some(Arc::new(pc)));
    let (mut edited, _) = part.fork()?;
    let (new_key, _) = edited.edit(|operation| {
        let mut batch = operation.batch()?;
        let f = batch.face(key)?;
        let loops = loops
            .iter()
            .map(|row| {
                row.iter()
                    .map(|c| Ok(c.for_edge(batch.edge(c.edge)?)))
                    .collect::<Result<Vec<_>, OperationError>>()
            })
            .collect::<Result<Vec<_>, OperationError>>()?;
        batch.set_face_loops(f, loops)?;
        batch.materialize()?.face(f)
    })?;
    let installed = edited.face(new_key)?.domain()?;
    if installed
        .parametric()
        .is_none_or(|p| p.domain.loops_cross())
        || !edited.validate().is_empty()
        || !edited.validate_closure().is_empty()
    {
        return Ok(None);
    }
    let Some(owner) = edited.owners().find(|&o| {
        edited
            .owner_members(o)
            .is_ok_and(|m| m.faces.contains(&new_key))
    }) else {
        return Ok(None);
    };
    for factor in PROBE_FACTORS {
        let tolerance = Tolerance::new(h * factor, PROBE_ANGLE);
        let scope = MeshScope::of_owner_faces(&edited, owner, &[new_key], UvSource::Pcurve)?;
        let plans = EdgePlans::plan_all(&edited, scope.members(), &tolerance)?.plans;
        if !mesh_face(
            &scope,
            new_key,
            &plans,
            golf_core::part::BASE_TOLERANCE,
            &tolerance,
        )
        .is_ok_and(|mesh| mesh.over_tolerance() == 0)
        {
            return Ok(None);
        }
        let body = golf_core::mesh::mesh(&edited, owner, &tolerance, UvSource::Pcurve)?;
        if body.whole().is_err()
            || !body.failed.is_empty()
            || !body.not_joined.is_empty()
            || !body.issues.is_empty()
            || !body.over_tolerance.is_empty()
        {
            return Ok(None);
        }
    }
    Ok(Some((edited, new_key)))
}

fn local_candidate(domain: &Domain, bound: &BoundDomain) -> bool {
    let eligible = |a: &DomainCoedge, b: &DomainCoedge| {
        let (Some(a_id), Some(b_id)) = (a.edge(), b.edge()) else {
            return false;
        };
        let (Ok(a_edge), Ok(b_edge)) = (bound.edge(a_id), bound.edge(b_id)) else {
            return false;
        };
        let supported = |c: &DomainCoedge,
                         edge: &golf_core::geometry::Edge,
                         keep: &golf_core::geometry::Edge| {
            matches!(c.pcurve.curve(), Curve::Nurbs(_))
                && c.pcurve.domain() == edge.range
                && keep.ends().contains(&edge.ends()[1])
                && !keep.ends().contains(&edge.ends()[0])
        };
        supported(a, a_edge, b_edge) || supported(b, b_edge, a_edge)
    };
    if !domain.loops().iter().any(|row| {
        row.coedges
            .iter()
            .enumerate()
            .any(|(i, a)| eligible(a, &row.coedges[(i + 1) % row.coedges.len()]))
    }) {
        return false;
    }

    // Match the boundary's endpoint placement. Using every span keeps tails whose crossing
    // precedes the last span; no intersection solver or boundary index is needed here.
    let leaves = domain
        .loops()
        .iter()
        .map(|row| {
            row.coedges
                .iter()
                .enumerate()
                .map(|(i, c)| {
                    let (from, to) = c.ends();
                    let mut leaves = Ranged::new(&c.pcurve, (from.0, to.0)).leaves().to_vec();
                    let last = leaves.len().saturating_sub(1);
                    let (start, end) = if from < to {
                        ((0, 0), (last, 1))
                    } else {
                        ((last, 1), (0, 0))
                    };
                    for ((at, side), point) in [
                        (start, c.start.uv),
                        (end, row.coedges[(i + 1) % row.coedges.len()].start.uv),
                    ] {
                        if let Some(leaf) = leaves.get_mut(at) {
                            leaf.bounds.sag += leaf.ends[side].distance(point);
                            leaf.ends[side] = point;
                        }
                    }
                    leaves
                })
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    let size = leaves
        .iter()
        .flatten()
        .flatten()
        .map(|leaf| leaf.aabb())
        .reduce(|a, b| a.union(&b))
        .map_or(0., |b| b.max.distance(b.min));
    // Conservatively cover the crossing predicate's coordinate rounding on both boxes.
    let padding = rounding::over(2, size.max(1.));
    domain.loops().iter().zip(&leaves).any(|(row, leaves)| {
        row.coedges.iter().enumerate().any(|(i, a)| {
            let j = (i + 1) % row.coedges.len();
            let b = &row.coedges[j];
            let reversed = [a, b].map(|c| c.ends().0 > c.ends().1);
            eligible(a, b) && spans_may_cross(&leaves[i], &leaves[j], reversed, padding)
        })
    })
}

fn spans_may_cross(
    a: &[ChordLeaf<Vector2>],
    b: &[ChordLeaf<Vector2>],
    reversed: [bool; 2],
    padding: f64,
) -> bool {
    a.iter().any(|a| {
        b.iter().any(|b| {
            let [ae, be] = [a, b].map(|leaf| leaf.ends);
            let [ar, br] = reversed.map(usize::from);
            // The full predicate never reports an At hit between leaves joined at an end.
            // Along hits cannot qualify for this repair, which requires exactly one At hit.
            ae[1 - ar] != be[br]
                && be[1 - br] != ae[ar]
                && a.aabb().grown(padding).overlaps(&b.aabb().grown(padding))
        })
    })
}

struct Tail<'a> {
    old: &'a Pcurve,
    keep: &'a Pcurve,
    start: f64,
    end: f64,
    width: f64,
    sign: f64,
}

impl<'a> Tail<'a> {
    fn offset(&self, u: f64) -> (Vector2, Vector2, f64) {
        let range = self.keep.domain();
        let nearest =
            Ranged::new(self.keep, (range.0.0, range.1.0)).nearest(self.old.point(Umm(u)).0);
        let normal = self.sign * self.keep.tangent(Umm(nearest.u)).normalize().perp();
        (
            nearest.point,
            normal,
            (self.old.point(Umm(u)).0 - nearest.point).dot(normal),
        )
    }

    fn new(
        old: &'a Pcurve,
        keep: &'a Pcurve,
        crossing: f64,
        range: (Umm, Umm),
    ) -> Result<Option<Self>, Box<dyn std::error::Error>> {
        let mut tail = Self {
            old,
            keep,
            start: range.0.0,
            end: range.1.0,
            width: 0.,
            sign: 1.,
        };
        tail.sign = tail.offset((tail.start + crossing) / 2.).2.signum();
        let Some((imax, _)) = (0..=SEARCH_SAMPLES)
            .map(|i| {
                (
                    i,
                    -tail
                        .offset(crossing + (tail.end - crossing) * i as f64 / SEARCH_SAMPLES as f64)
                        .2,
                )
            })
            .max_by(|a, b| a.1.total_cmp(&b.1))
        else {
            return Ok(None);
        };
        let mut lo = crossing
            + (tail.end - crossing) * imax.saturating_sub(1) as f64 / SEARCH_SAMPLES as f64;
        let mut hi = crossing
            + (tail.end - crossing) * (imax + 1).min(SEARCH_SAMPLES) as f64 / SEARCH_SAMPLES as f64;
        for _ in 0..SEARCH_STEPS {
            let a = lo + (hi - lo) / 3.;
            let b = hi - (hi - lo) / 3.;
            if tail.offset(a).2 < tail.offset(b).2 {
                hi = b;
            } else {
                lo = a;
            }
        }
        tail.width = -tail.offset((lo + hi) / 2.).2;
        if !tail.width.is_finite() || tail.width <= 0. {
            return Ok(None);
        }
        let mut bracket = None;
        let mut right = crossing;
        for i in 1..=SEARCH_SAMPLES {
            let left = crossing - (crossing - range.0.0) * i as f64 / SEARCH_SAMPLES as f64;
            if tail.offset(left).2 >= tail.width {
                bracket = Some((left, right));
                break;
            }
            right = left;
        }
        let Some((mut lo, mut hi)) = bracket else {
            return Ok(None);
        };
        for _ in 0..SEARCH_STEPS {
            let mid = (lo + hi) / 2.;
            if tail.offset(mid).2 >= tail.width {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        tail.start = (lo + hi) / 2.;
        Ok(Some(tail))
    }

    fn pcurve(&self, k: f64) -> Result<Pcurve, Box<dyn std::error::Error>> {
        let Curve::Nurbs(n) = self.old.curve() else {
            return Err(golf_core::geometry::GeometryError::Coefficient.into());
        };
        let parameters = (0..=TAIL_INTERVALS)
            .map(|i| self.start + (self.end - self.start) * i as f64 / TAIL_INTERVALS as f64)
            .collect::<Vec<_>>();
        let points = parameters
            .iter()
            .enumerate()
            .map(|(i, &u)| {
                let point = if i == 0 || i == TAIL_INTERVALS {
                    self.old.point(Umm(u)).0
                } else {
                    let (q, normal, d) = self.offset(u);
                    let ramp = self.width * (self.end - u) / (self.end - self.start);
                    q + normal * (k * d.abs()).max(ramp)
                };
                self.old.isometry().inverse_transform_point(point)
            })
            .collect::<Vec<_>>();
        let tail = Spline::interpolate(&parameters, &points, n.spline().degree(), [None, None])?;
        let (head, _) = n.spline().split(self.start - self.old.origin())?;
        let degree = head.degree();
        let mut knots = head.knots().knots().to_vec();
        knots.pop();
        knots.extend(
            tail.knots().knots()[degree + 1..]
                .iter()
                .map(|v| v - self.old.origin()),
        );
        let mut control = head.homogeneous().to_vec();
        let scale = control
            .last()
            .ok_or(golf_core::geometry::GeometryError::Coefficient)?
            .weight
            / tail.homogeneous()[0].weight;
        control.extend(tail.homogeneous()[1..].iter().map(|h| *h * scale));
        let spline = Spline::from_homogeneous(KnotVector::new(knots, degree, false)?, control)?;
        Ok(Pcurve::at_origin(
            Curve::Nurbs(NurbsCurve::new(spline)?),
            self.old.isometry(),
            self.old.origin(),
        )?)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::ReadReport;

    type Snapshot = (
        Part,
        HashMap<Id, FaceKey>,
        ReadReport,
        Part,
        HashMap<Id, FaceKey>,
    );
    thread_local! {
        pub(crate) static CAPTURE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        pub(crate) static SNAPSHOT: std::cell::RefCell<Option<Snapshot>> = const { std::cell::RefCell::new(None) };
    }

    #[test]
    fn repair_preserves_the_actual_unrepaired_import_and_its_frozen_bounds() {
        use crate::trim_repair_fixture::crossing_torus_solid;
        use crate::trim_repair_fixture::export_part;
        let (text, source) = crossing_torus_solid(0.02, true);
        CAPTURE.with(|capture| capture.set(true));
        let imported =
            crate::read(text.as_bytes(), &Default::default()).expect("constructed import");
        CAPTURE.with(|capture| capture.set(false));
        let (before, old_faces, report, after, new_faces) = SNAPSHOT
            .with(|snapshot| snapshot.borrow_mut().take())
            .expect("actual pre-repair capture");
        assert_eq!(report, imported.report);
        let source = Id(source as u64);
        let (old_key, new_key) = (old_faces[&source], new_faces[&source]);
        assert_ne!(old_key, new_key);
        assert_eq!(
            export_part(Arc::new(before.fork().expect("export original").0)),
            export_part(Arc::new(after.fork().expect("export repaired").0))
        );
        assert_eq!(before.vertices().count(), after.vertices().count());
        before
            .vertices()
            .zip(after.vertices())
            .for_each(|((ka, a), (kb, b))| {
                assert_eq!(ka, kb);
                assert!(std::ptr::eq(a, b), "vertex record changed");
            });
        assert_eq!(before.edges().count(), after.edges().count());
        before
            .edges()
            .zip(after.edges())
            .for_each(|((ka, a), (kb, b))| {
                assert_eq!(ka, kb);
                assert!(std::ptr::eq(a, b), "edge record changed");
            });
        assert_eq!(before.curves().count(), after.curves().count());
        assert_eq!(before.surfaces().count(), after.surfaces().count());
        before
            .curves()
            .zip(after.curves())
            .for_each(|((ka, a), (kb, b))| {
                assert_eq!(ka, kb);
                assert!(std::ptr::eq(a, b), "curve record changed");
            });
        before
            .surfaces()
            .zip(after.surfaces())
            .for_each(|((ka, a), (kb, b))| {
                assert_eq!(ka, kb);
                assert!(std::ptr::eq(a, b), "surface record changed");
            });
        assert_eq!(old_faces.len(), new_faces.len());
        for (id, key) in &old_faces {
            if *id == source {
                continue;
            }
            assert_eq!(*key, new_faces[id]);
            assert!(std::ptr::eq(
                before.face(*key).expect("original neighbour").record(),
                after.face(*key).expect("unchanged neighbour").record()
            ));
        }
        let a = before.face(old_key).expect("original face");
        let b = after.face(new_key).expect("repaired face");
        assert_eq!(a.record().surface_key(), b.record().surface_key());
        assert_eq!(a.record().placement_local, b.record().placement_local);
        assert_eq!(a.record().same_sense(), b.record().same_sense());
        assert_eq!(a.record().tolerance(), b.record().tolerance());
        assert_eq!(
            a.record().tolerance_is_maximum(),
            b.record().tolerance_is_maximum()
        );
        let old_domain = a.domain().expect("original domain");
        let old_domain = &old_domain.parametric().expect("analytic").domain;
        assert!(old_domain.loops_cross());
        let crossings = old_domain.loop_crossings();
        let [LoopCrossing::At(crossing)] = crossings.as_slice() else {
            panic!("one original crossing");
        };
        let crossing = *crossing;
        let mut changed = 0;
        for (li, (old_row, new_row)) in a
            .record()
            .loops()
            .iter()
            .zip(b.record().loops())
            .enumerate()
        {
            assert_eq!(old_row.len(), new_row.len());
            for (ci, (old, new)) in old_row.iter().zip(new_row).enumerate() {
                assert_eq!(old.edge.key, new.edge.key);
                assert_eq!(old.reversed, new.reversed);
                assert!(old.pcurve.is_none());
                let Some(pc) = &new.pcurve else {
                    assert_eq!(
                        a.precision().expect("old precision")[li][ci],
                        b.precision().expect("new precision")[li][ci]
                    );
                    continue;
                };
                changed += 1;
                let edge = before.edge(old.edge.key).expect("unchanged edge");
                let gap = a.precision().expect("original measurements")[li][ci]
                    .curve_to_surface
                    .expect("original face gap");
                let bound = edge.tolerance().min(gap);
                let old_pc = &old_domain.loops()[li].coedges[ci].pcurve;
                let keep = old_domain.loops()[li]
                    .coedges
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| *i != ci)
                    .min_by(|(_, a), (_, b)| {
                        let distance = |c: &DomainCoedge| {
                            let (u, v) = c.ends();
                            Ranged::new(&c.pcurve, (u.0, v.0))
                                .nearest(crossing.0)
                                .distance
                        };
                        distance(a).total_cmp(&distance(b))
                    })
                    .expect("neighbour")
                    .1;
                let (u, v) = old_pc.domain();
                let at = Ranged::new(old_pc, (u.0, v.0)).nearest(crossing.0).u;
                let tail = Tail::new(old_pc, &keep.pcurve, at, edge.range())
                    .expect("tail search")
                    .expect("repairable tail");
                let surface = a.surface_local();
                let measure = |pc: &Pcurve, range| {
                    measure_coedge(
                        edge.record().curve_local(),
                        range,
                        surface.as_ref(),
                        Some(pc),
                    )
                    .pcurve_to_curve
                    .expect("sampled gap")
                };
                let original = measure(old_pc, edge.range());
                let repaired = measure(pc, edge.range());
                assert!(repaired <= bound);
                assert!(repaired <= original);
                assert!(measure(pc, (Umm(tail.start), edge.range().1)) <= bound);
                let measured = measure_coedge(
                    edge.record().curve_local(),
                    edge.range(),
                    surface.as_ref(),
                    Some(pc),
                );
                assert_eq!(
                    b.precision().expect("installed precision")[li][ci],
                    measured
                );
            }
        }
        assert_eq!(changed, 1);
        assert_eq!(before.shells().count(), after.shells().count());
        let shell_map = before
            .shells()
            .zip(after.shells())
            .map(|((ka, a), (kb, b))| {
                assert_eq!(
                    a.face_keys()
                        .map(|key| if key == old_key { new_key } else { key })
                        .collect::<Vec<_>>(),
                    b.face_keys().collect::<Vec<_>>()
                );
                (ka, kb)
            })
            .collect::<HashMap<_, _>>();
        assert_eq!(before.bodies().count(), after.bodies().count());
        before
            .bodies()
            .zip(after.bodies())
            .for_each(|((_, a), (_, b))| {
                assert_eq!(
                    a.shells().map(|key| shell_map[&key]).collect::<Vec<_>>(),
                    b.shells().collect::<Vec<_>>()
                );
                assert_eq!(a.placement, b.placement);
                assert_eq!(a.colour, b.colour);
            });
    }

    #[test]
    fn local_span_boxes_find_an_interior_crossing_but_not_a_shared_end() {
        let pcurve = |points| {
            Pcurve::new(
                Curve::Nurbs(
                    NurbsCurve::new(
                        Spline::new(
                            KnotVector::new(vec![0., 0., 1., 2., 2.], 1, false)
                                .expect("two linear spans"),
                            points,
                            None,
                        )
                        .expect("linear spline"),
                    )
                    .expect("valid curve"),
                ),
                golf_spaces::Rigid::IDENTITY,
            )
        };
        for (scale, shift) in [(1., Vector2::ZERO), (8., Vector2::splat(1e6))] {
            let point = |x, y| shift + scale * Vector2::new(x, y);
            let (line, placement) =
                golf_core::geometry::Line::between(&point(0., 0.), &point(-3., 0.))
                    .expect("distinct ends");
            let keep = Pcurve::new(
                Curve::Line(line),
                golf_spaces::Rigid::new(placement).expect("rigid placement"),
            );
            let b = Ranged::new(&keep, (0., 3. * scale));
            for (height, expected) in [(-1., true), (1., false)] {
                let change = pcurve(vec![point(-2., 1.), point(-1., height), point(0., 0.)]);
                let a = Ranged::new(&change, (0., 2.));
                // The crossing, when present, is in the first span, not the end span.
                assert_eq!(
                    spans_may_cross(a.leaves(), b.leaves(), [false, false], 0.),
                    expected
                );
                assert_eq!(
                    spans_may_cross(a.leaves(), b.leaves(), [true, true], 0.),
                    expected
                );
            }
            let separated = pcurve(vec![point(-2., 1.), point(-1.5, 1.), point(-1., 1.)]);
            let a = Ranged::new(&separated, (0., 2.));
            assert!(!spans_may_cross(
                a.leaves(),
                b.leaves(),
                [false, false],
                0.25 * scale
            ));
            assert!(spans_may_cross(
                a.leaves(),
                b.leaves(),
                [false, false],
                0.5 * scale
            ));
        }
    }
}
