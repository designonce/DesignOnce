/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The face, edge and vertex pairs of two parts placed in one frame.

use golf_bvh::Aabb;
use golf_bvh::Bvh;
use golf_core::geometry::Umm;
use golf_core::geometry::meet::Ranged;
use golf_core::part::EdgeKey;
use golf_core::part::FaceKey;
use golf_core::part::PartView;
use golf_spaces::Point3;
use golf_spaces::rounding;

use super::CONTACT_SHARE;
use super::EdgePair;
use super::EdgeSpan;
use super::EntityComparison;
use super::EntityKey;
use super::EntityPairKeys;
use super::FacePair;
use super::UncertainPair;
use super::UncertainReason;
use super::UnsearchedEntity;
use super::faces;
use super::faces::Overlap;
use crate::EdgeAlong;
use crate::OpError;
use crate::boolean::Coincidence;
use crate::boolean::geometry;

/// Points of a stretch two edges share, at these shares of it, that must be within the comparison
/// distance of the other edge.
const ALONG_SHARES: [f64; 5] = [0., 0.25, 0.5, 0.75, 1.];
/// How many comparison distances long a shared stretch of two edges must be to tell it from
/// contact at a point. A design value: a stretch of the comparison distance either side of one
/// point is no longer than this.
const SLIVER_LENGTHS: f64 = 2.;

/// Adds every pair of faces of `views` that share area to `out`, and the pairs it cannot decide.
/// `loose` reads coincidence within the comparison distance grown by the fitted alignment's
/// `residual`.
pub(super) fn faces(
    views: [PartView<'_>; 2],
    coincidence: &Coincidence<'_>,
    loose: Option<&Coincidence<'_>>,
    tolerance: f64,
    residual: f64,
    out: &mut EntityComparison,
) -> Result<(), OpError> {
    unreadable_faces(views, coincidence, tolerance, residual, out);
    let mut boundaries = faces::Boundaries::new(coincidence);
    let mut wider = loose.map(faces::Boundaries::new);
    // Where the fitted alignment may be off, faces apart by up to its error are candidates too.
    for (fa, fb) in loose.unwrap_or(coincidence).face_pairs() {
        let keys = [fa, fb];
        let budget = tolerance
            .max(coincidence.face_tolerance(0, fa))
            .max(coincidence.face_tolerance(1, fb));
        let inside = [
            faces::interior_point(views[0], fa),
            faces::interior_point(views[1], fb),
        ];
        let uncertain = |reason| UncertainPair {
            keys: EntityPairKeys::Face(keys),
            reason,
        };
        if inside == [None, None] {
            out.uncertain.push(uncertain(UncertainReason::Unreadable));
            continue;
        }
        let support = views[0]
            .face_record(fa)
            .ok()
            .zip(views[1].face_record(fb).ok())
            .and_then(|(a, b)| super::records::support(a, b, budget));
        let support = match support {
            Some(same) => Some(same),
            None => coincidence.same_surface(fa, fb, inside)?,
        };
        match support {
            Some(true) => match faces::overlap(views, keys, &mut boundaries, budget) {
                // An overlap no deeper than the alignment's error could come from that error.
                Overlap::Shared
                    if wider.as_mut().is_some_and(|loose| {
                        faces::overlap(views, keys, loose, budget + residual) != Overlap::Shared
                    }) =>
                {
                    out.uncertain.push(uncertain(UncertainReason::PoseResidual));
                }
                Overlap::Shared => out.faces.push(FacePair { keys }),
                Overlap::Disjoint => {}
                Overlap::Uncertain(reason) => out.uncertain.push(uncertain(reason)),
            },
            // Faces on one surface facing opposite ways never correspond.
            Some(false) => {}
            None => {
                let near_loosely = match (loose, wider.as_mut()) {
                    (Some(loose), Some(search)) => {
                        loose.same_surface(fa, fb, inside)? == Some(true)
                            && faces::overlap(views, keys, search, budget + residual)
                                != Overlap::Disjoint
                    }
                    _ => false,
                };
                if near_loosely {
                    out.uncertain.push(uncertain(UncertainReason::PoseResidual));
                } else if !(faces::analytic(views[0], fa) && faces::analytic(views[1], fb))
                    && faces::touches_inside(views, keys, &mut boundaries, budget)
                {
                    // Sampled coincidence tests of surfaces with no closed form can miss.
                    out.uncertain
                        .push(uncertain(UncertainReason::UnprovenSupport));
                }
            }
        }
    }
    Ok(())
}

/// Marks each face whose surface or trim cannot be read uncertain with every face of the other
/// part it may share area with: those whose boxes, grown by the pair's comparison distance and
/// the fitted alignment's `residual`, overlap its box, or all of them where either has no box. A
/// face with no such counterpart is decided: it matches nothing.
fn unreadable_faces(
    views: [PartView<'_>; 2],
    coincidence: &Coincidence<'_>,
    tolerance: f64,
    residual: f64,
    out: &mut EntityComparison,
) {
    let bounds = |view: PartView<'_>, f: FaceKey| {
        view.face(f)
            .ok()
            .and_then(|q| q.bounds().ok())
            .map(golf_core::geometry::typed::Bounds::raw)
    };
    for side in 0..2 {
        let (own, other) = (views[side], views[1 - side]);
        for (f, _) in own.faces().filter(|&(f, _)| geometry(own, f).is_none()) {
            let own_box = bounds(own, f);
            let candidates = other
                .faces()
                .map(|(g, _)| g)
                .filter(|&g| {
                    let reach = tolerance
                        .max(coincidence.face_tolerance(side, f))
                        .max(coincidence.face_tolerance(1 - side, g))
                        + residual;
                    match (own_box, bounds(other, g)) {
                        (Some(a), Some(b)) => a.grown(reach).overlaps(&b),
                        _ => true,
                    }
                })
                .collect::<Vec<_>>();
            if candidates.is_empty() {
                continue;
            }
            out.unsearched.push(UnsearchedEntity {
                side,
                key: EntityKey::Face(f),
                reason: UncertainReason::Unreadable,
            });
            out.uncertain.extend(candidates.into_iter().map(|g| {
                let mut keys = [f, g];
                if side == 1 {
                    keys.swap(0, 1);
                }
                UncertainPair {
                    keys: EntityPairKeys::Face(keys),
                    reason: UncertainReason::Unreadable,
                }
            }));
        }
    }
}

/// Adds every pair of edges of `views` on one curve that share positive length to `out`, and the
/// pairs it cannot decide. `loose` reads coincidence within the comparison distance grown by the
/// fitted alignment's `residual`.
pub(super) fn edges(
    views: [PartView<'_>; 2],
    coincidence: &Coincidence<'_>,
    loose: Option<&Coincidence<'_>>,
    tolerance: f64,
    residual: f64,
    out: &mut EntityComparison,
) {
    let broad = loose.unwrap_or(coincidence);
    let (boxed, unboxed): (Vec<_>, Vec<_>) = views[1]
        .edges()
        .map(|(e, _)| (e, broad.edge_box(1, e)))
        .partition(|(_, b)| b.is_some());
    let boxed = boxed
        .into_iter()
        .filter_map(|(e, b)| Some((e, b?)))
        .collect::<Vec<_>>();
    let unboxed = unboxed.into_iter().map(|(e, _)| e).collect::<Vec<_>>();
    let tree = Bvh::new(&boxed.iter().map(|&(_, b)| b).collect::<Vec<_>>());
    for (ea, _) in views[0].edges() {
        let mut near = unboxed.clone();
        match broad.edge_box(0, ea) {
            Some(b) => tree.overlapping(&b, |i| near.push(boxed[i].0)),
            None => near.extend(boxed.iter().map(|&(e, _)| e)),
        }
        near.sort();
        for eb in near {
            let keys = [ea, eb];
            let budget = tolerance
                .max(coincidence.edge_tolerance(0, ea))
                .max(coincidence.edge_tolerance(1, eb));
            let uncertain = |reason| UncertainPair {
                keys: EntityPairKeys::Edge(keys),
                reason,
            };
            let found = spans(views, keys, coincidence, budget);
            // What the stretches are at the comparison distance grown by the alignment's error.
            let loosely = || loose.map(|loose| spans(views, keys, loose, budget + residual));
            match found {
                Spans::Shared(spans) => match loosely() {
                    // A stretch no longer than the alignment's error allows could come from it.
                    Some(Spans::Shared(_)) | None => out.edges.push(EdgePair { keys, spans }),
                    Some(_) => out.uncertain.push(uncertain(UncertainReason::PoseResidual)),
                },
                Spans::Sliver => out.uncertain.push(uncertain(UncertainReason::Sliver)),
                Spans::Unreadable => out.uncertain.push(uncertain(UncertainReason::Unreadable)),
                Spans::Apart => {
                    if loosely().is_some_and(|loosely| !matches!(loosely, Spans::Apart)) {
                        out.uncertain.push(uncertain(UncertainReason::PoseResidual));
                    }
                }
            }
        }
    }
}

/// What the stretches the Boolean's reading finds along two edges are.
enum Spans {
    /// Stretches of positive length within the comparison distance.
    Shared(Vec<EdgeSpan>),
    /// Stretches too short to tell from contact at a point.
    Sliver,
    /// An edge's record could not be read.
    Unreadable,
    /// No stretch is within the comparison distance, or the edges only touch.
    Apart,
}

/// The stretches between edges `keys` of `views`, that are within `budget` of each
/// other and longer than [`SLIVER_LENGTHS`] times it, unless each runs along all of the other.
fn spans(
    views: [PartView<'_>; 2],
    keys: [EdgeKey; 2],
    coincidence: &Coincidence<'_>,
    budget: f64,
) -> Spans {
    let (Ok(ra), Ok(rb)) = (views[0].edge_record(keys[0]), views[1].edge_record(keys[1])) else {
        return Spans::Unreadable;
    };

    let (ca, cb) = (ra.curve_local(), rb.curve_local());
    let sorted = |(from, to): (Umm, Umm)| (from.0.min(to.0), from.0.max(to.0));
    let (range_a, range_b) = (sorted(ra.range()), sorted(rb.range()));
    if let Some(same) = super::records::whole(&ca, range_a, &cb, range_b, budget) {
        return Spans::Shared(vec![EdgeSpan {
            params: [range_a, range_b],
            same_direction: Some(same),
        }]);
    }
    let along = coincidence.along(keys[0], keys[1]);
    if along.is_empty() {
        return Spans::Apart;
    }
    let ranged_b = Ranged::new(&cb, range_b);
    let within = |(lo, hi): (f64, f64)| {
        ALONG_SHARES.iter().all(|share| {
            ranged_b
                .nearest(ca.point(Umm(lo + share * (hi - lo))))
                .distance
                <= budget
        })
    };
    let contact = CONTACT_SHARE * budget;
    let mut shared = Vec::new();
    let mut sliver = false;
    for found in &along {
        match *found {
            EdgeAlong::Whole { same_direction, .. } => {
                if within(range_a) {
                    shared.push(EdgeSpan {
                        params: [range_a, range_b],
                        same_direction: Some(same_direction),
                    });
                }
            }
            EdgeAlong::Part { own, other, .. } => {
                if !within(own) {
                    continue;
                }
                let middle = 0.5 * (own.0 + own.1);
                let ends = [own.0, middle, own.1].map(|t| ca.point(Umm(t)));
                // A chord is no longer than its arc, so this is the least the stretch is long.
                let length = (ends[1] - ends[0]).length() + (ends[2] - ends[1]).length();
                if length <= SLIVER_LENGTHS * budget {
                    sliver |= length > contact;
                    continue;
                }
                let tangents = [
                    ca.tangent(Umm(middle)),
                    cb.tangent(Umm(ranged_b.nearest(ends[1]).u)),
                ];
                let cosine = tangents[0]
                    .normalize_or_zero()
                    .dot(tangents[1].normalize_or_zero());
                let same_direction = match rounding::sign(cosine, rounding::of(1.)) {
                    rounding::Sign::Positive => Some(true),
                    rounding::Sign::Negative => Some(false),
                    rounding::Sign::Zero | rounding::Sign::Unknown => None,
                };
                shared.push(EdgeSpan {
                    params: [own, other],
                    same_direction,
                });
            }
        }
    }
    match (shared.is_empty(), sliver) {
        (false, _) => Spans::Shared(shared),
        (true, true) => Spans::Sliver,
        (true, false) => Spans::Apart,
    }
}

/// Adds every pair of vertices of `views` within the comparison distance of each other to `out`,
/// and those within the fitted alignment's `residual` further as uncertain.
pub(super) fn vertices(
    views: [PartView<'_>; 2],
    coincidence: &Coincidence<'_>,
    tolerance: f64,
    residual: f64,
    out: &mut EntityComparison,
) {
    let others = views[1]
        .vertices()
        .map(|(v, rec)| (v, rec.point_local(), coincidence.vertex_tolerance(1, v)))
        .collect::<Vec<_>>();
    let point_box = |p: Point3, by: f64| Aabb { min: p, max: p }.grown(by);
    let tree = Bvh::new(
        &others
            .iter()
            .map(|&(_, p, own)| point_box(p, tolerance.max(own) + residual))
            .collect::<Vec<_>>(),
    );
    for (va, rec) in views[0].vertices() {
        let p = rec.point_local();
        let own = coincidence.vertex_tolerance(0, va);
        tree.overlapping(&point_box(p, tolerance.max(own) + residual), |i| {
            let (vb, q, theirs) = others[i];
            let budget = tolerance.max(own).max(theirs);
            let distance = (q - p).length();
            if distance <= budget {
                out.vertices.push([va, vb]);
            } else if distance <= budget + residual {
                out.uncertain.push(UncertainPair {
                    keys: EntityPairKeys::Vertex([va, vb]),
                    reason: UncertainReason::PoseResidual,
                });
            }
        });
    }
}
