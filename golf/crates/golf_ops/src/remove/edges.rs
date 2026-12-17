/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Curve preparation, lazy surface-pair intersection cache, and conversion to stored edges.

use std::collections::BTreeMap;
use std::sync::Arc;

use golf_bvh::Aabb;
use golf_core::geometry::Circle;
use golf_core::geometry::Curve;
use golf_core::geometry::Ellipse;
use golf_core::geometry::Line;
use golf_core::geometry::NurbsCurve;
use golf_core::geometry::Pcurve;
use golf_core::geometry::Placed;
use golf_core::geometry::PlacedOwnerRef;
use golf_core::geometry::SpaceCurve;
use golf_core::geometry::Surface;
use golf_core::geometry::Umm;
use golf_core::geometry::isometry_from_axes;
use golf_core::intersect;
use golf_core::intersect::Branch;
use golf_core::intersect::CurveSurfaceMeeting;
use golf_core::intersect::Stop;
use golf_core::intersect::SurfaceIntersection;
use golf_core::part::EdgeKey;
use golf_core::part::FaceKey;
use golf_core::part::Part;
use golf_spaces::Isometry3;
use golf_spaces::Point3;
use golf_spaces::Rigid;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;

use super::RemoveReason;
use super::surfaces::PreparedSurface;
use crate::OpError;
use crate::curves::Uncertainty;
use crate::curves::pcurve_over;

/// Interior points sampled along a continued kept edge to check it lies on both neighbour surfaces.
const ON_SURFACE_SAMPLES: usize = 9;

/// Initial fraction of a NURBS edge's domain tried on the first step of one-sided spline
/// extension before doubling up to the search box. A design value, not rounding.
const INITIAL_NURBS_STEP_FRAC: f64 = 0.0625;

/// Number of halving steps tried when even the initial NURBS extension step hits a pole.
const NURBS_SHRINK_STEPS: usize = 4;

/// Number of binary-search refinements between the longest valid NURBS extension and the first
/// failing step.
const NURBS_REFINE_STEPS: usize = 8;

/// How an extended kept edge was continued during walking, carried into assembly so the edit
/// trims the exact extended spline without re-extending past a pole.
#[derive(Clone, Debug, Default)]
pub(super) enum KeptContinuation {
    /// Stored curve's own closed-form continuation (line, circle, ellipse, periodic NURBS).
    #[default]
    Stored,
    /// One-sided bounded NURBS continuation built by stepping up to the search box while keeping
    /// weights positive.
    ExtendedNurbs {
        /// Extended curve in the edge's original placement frame.
        nurbs: NurbsCurve,
        /// Parameter shift from the original curve to `nurbs`: `u_ext = u_orig + shift`.
        shift: f64,
    },
}

/// How a curve used in a walk originated, so the edit can extend a kept edge or store a new one.
#[derive(Clone, Debug)]
pub(super) enum CurveSource {
    /// Continuation of an existing kept edge.
    Continued(KeptContinuation),
    /// Intersection branch of two neighbour surfaces.
    Intersection {
        branch: Branch,
        /// Linear map from `WalkCurve`'s `u` to `branch`'s parameter `s`: `s = s_offset + u * s_scale`.
        /// For `Branch::Hyperbola`, `s` is resolved by projection when converting to a stored arc.
        s_offset: f64,
        s_scale: f64,
    },
}

/// A 3D curve prepared for walking from `start_u` in direction `sign` (`+1.0` or `-1.0`).
#[derive(Clone, Debug)]
pub(super) struct WalkCurve {
    pub curve: SpaceCurve,
    /// Parameter range `(lo, hi)` of `curve` covering the search box (with `lo < hi`).
    pub valid_range: (f64, f64),
    pub period: Option<f64>,
    pub start_u: f64,
    pub sign: f64,
    /// Optional cap on forward travel distance from `start_u` (e.g. an inward shortening walk
    /// bounded to a kept edge's existing parameter span).
    pub max_travel_override: Option<f64>,
    pub source: CurveSource,
}

/// Corner-relative metadata for a kept edge meeting `corner_vertex`.
#[derive(Clone, Copy, Debug)]
pub(super) struct KeptEdgeCorner {
    /// `true` when `corner_vertex` is the edge's end vertex (`v1`), `false` for `v0`.
    pub at_end: bool,
    /// Existing parameter span of `kept_edge`.
    pub span: f64,
    /// Stored parameter of the other vertex of `kept_edge`, or `None` for a closed 1-vertex edge.
    pub far_u: Option<f64>,
}

/// Returns corner-relative metadata for `corner_vertex` on `kept_edge`.
pub(super) fn kept_edge_corner_info(
    part: &Part,
    kept_edge: EdgeKey,
    corner_vertex: golf_core::part::VertexKey,
    faces: [FaceKey; 2],
) -> Result<KeptEdgeCorner, OpError> {
    let edge = part.edge_record(kept_edge)?;
    let [v0, v1] = edge.ends();
    let (range_lo, range_hi) = (edge.range().0.0, edge.range().1.0);
    let (at_end, far_u) = if corner_vertex == v1 {
        (true, (v0 != v1).then_some(range_lo))
    } else if corner_vertex == v0 {
        (false, (v0 != v1).then_some(range_hi))
    } else {
        return Err(OpError::RemoveFailed {
            reason: RemoveReason::DoesNotClose,
            faces: faces.to_vec(),
        });
    };
    Ok(KeptEdgeCorner {
        at_end,
        span: (range_hi - range_lo).max(0.),
        far_u,
    })
}

/// One crossing or stretch event found along a [`WalkCurve`] against a surface, measured by
/// positive travel distance `travel` from `start_u`.
#[derive(Clone, Copy, Debug)]
pub(super) enum TravelMeeting {
    Point { travel: f64, point: Point3 },
    Stretch { travel_start: f64 },
}

impl WalkCurve {
    /// Returns the kept-edge continuation metadata when this walk curve originated from a kept edge.
    pub fn continued_continuation(&self) -> Option<&KeptContinuation> {
        match &self.source {
            CurveSource::Continued(cont) => Some(cont),
            CurveSource::Intersection { .. } => None,
        }
    }

    /// Builds a walk curve continuing `kept_edge` past vertex `corner_vertex` inside `search_box`.
    pub fn from_kept_edge(
        part: &Part,
        kept_edge: EdgeKey,
        corner_vertex: golf_core::part::VertexKey,
        search_box: &Aabb<Vector3>,
        faces: [FaceKey; 2],
    ) -> Result<Self, OpError> {
        let edge = part.edge_record(kept_edge)?;
        let [v0, v1] = edge.ends();
        let (range_lo, range_hi) = (edge.range().0.0, edge.range().1.0);
        let (orig_u, sign) = if corner_vertex == v1 {
            (range_hi, 1.)
        } else if corner_vertex == v0 {
            (range_lo, -1.)
        } else {
            return Err(OpError::RemoveFailed {
                reason: RemoveReason::DoesNotClose,
                faces: faces.to_vec(),
            });
        };

        let curve_ref = edge.curve_local();
        let Some((geom, iso)) = curve_ref.as_free() else {
            return Err(OpError::RemoveFailed {
                reason: RemoveReason::NotExtended,
                faces: faces.to_vec(),
            });
        };
        let box_diag = (search_box.max - search_box.min).length().max(1.);
        match geom.as_ref() {
            Curve::Line(_) => {
                // Build a line spanning well past the search box in both directions from the
                // original curve's u = 0 origin.
                let origin = iso * Point3::ZERO;
                let dir = (iso.rotation() * Vector3::X).normalize();
                let (lo, hi) = line_box_range(origin, dir, search_box, orig_u, box_diag);
                let p_lo = origin + dir * lo;
                let p_hi = origin + dir * hi;
                let (line, line_iso) = Line::between(&p_lo, &p_hi)?;
                let placed = Placed::new(Curve::Line(line), Rigid::new(line_iso)?);
                let start_u = orig_u - lo;
                let span = hi - lo;
                Ok(Self {
                    curve: SpaceCurve::Free(Arc::new(placed)),
                    valid_range: (0., span),
                    period: None,
                    start_u,
                    sign,
                    max_travel_override: None,
                    source: CurveSource::Continued(KeptContinuation::Stored),
                })
            }
            Curve::Circle(c) => {
                let period = c.period();
                let full = Circle::full(c.radius())?;
                // Circle::new(r, arc) with negative arc reverses orientation; preserve edge's orientation.
                let full = if c.arc() < 0. {
                    Circle::new(c.radius(), -period)?
                } else {
                    full
                };
                let placed = Placed::new(Curve::Circle(full), iso);
                Ok(Self {
                    curve: SpaceCurve::Free(Arc::new(placed)),
                    valid_range: (0., period),
                    period: Some(period),
                    start_u: orig_u.rem_euclid(period),
                    sign,
                    max_travel_override: None,
                    source: CurveSource::Continued(KeptContinuation::Stored),
                })
            }
            Curve::Ellipse(e) => {
                let period = e.period();
                let full = Ellipse::new(
                    e.x_radius(),
                    e.y_radius(),
                    e.start(),
                    e.arc().signum() * period,
                )?;
                let placed = Placed::new(Curve::Ellipse(full), iso);
                Ok(Self {
                    curve: SpaceCurve::Free(Arc::new(placed)),
                    valid_range: (0., period),
                    period: Some(period),
                    start_u: orig_u.rem_euclid(period),
                    sign,
                    max_travel_override: None,
                    source: CurveSource::Continued(KeptContinuation::Stored),
                })
            }
            Curve::Nurbs(n) => {
                let spline = n.spline();
                if spline.knots().is_closed() {
                    let period = n.span();
                    let placed = Placed::new(Curve::Nurbs(n.clone()), iso);
                    return Ok(Self {
                        curve: SpaceCurve::Free(Arc::new(placed)),
                        valid_range: (0., period),
                        period: Some(period),
                        start_u: orig_u.rem_euclid(period),
                        sign,
                        max_travel_override: None,
                        source: CurveSource::Continued(KeptContinuation::Stored),
                    });
                }
                extend_nurbs_one_sided_stepped(
                    n,
                    iso,
                    orig_u,
                    sign,
                    (range_lo, range_hi),
                    search_box,
                    faces,
                )
            }
            _ => Err(OpError::RemoveFailed {
                reason: RemoveReason::NotExtended,
                faces: faces.to_vec(),
            }),
        }
    }

    /// Builds a walk curve running strictly inward along `kept_edge`'s existing range from
    /// `corner_vertex`, without extending any spline.
    pub fn inward_from_kept_edge(
        part: &Part,
        kept_edge: EdgeKey,
        corner_vertex: golf_core::part::VertexKey,
        faces: [FaceKey; 2],
    ) -> Result<Self, OpError> {
        let edge = part.edge_record(kept_edge)?;
        let corner = kept_edge_corner_info(part, kept_edge, corner_vertex, faces)?;
        let (at_end, span) = (corner.at_end, corner.span);
        let (range_lo, range_hi) = (edge.range().0.0, edge.range().1.0);
        let (orig_u, sign) = match at_end {
            true => (range_hi, -1.),
            false => (range_lo, 1.),
        };
        let curve_ref = edge.curve_local();
        if let Some((geom, iso)) = curve_ref.as_free() {
            match geom.as_ref() {
                Curve::Circle(c) => {
                    let period = c.period();
                    let full = if c.arc() < 0. {
                        Circle::new(c.radius(), -period)?
                    } else {
                        Circle::full(c.radius())?
                    };
                    let placed = Placed::new(Curve::Circle(full), iso);
                    return Ok(Self {
                        curve: SpaceCurve::Free(Arc::new(placed)),
                        valid_range: (0., period),
                        period: Some(period),
                        start_u: orig_u.rem_euclid(period),
                        sign,
                        max_travel_override: Some(span),
                        source: CurveSource::Continued(KeptContinuation::Stored),
                    });
                }
                Curve::Ellipse(e) => {
                    let period = e.period();
                    let full = Ellipse::new(
                        e.x_radius(),
                        e.y_radius(),
                        e.start(),
                        e.arc().signum() * period,
                    )?;
                    let placed = Placed::new(Curve::Ellipse(full), iso);
                    return Ok(Self {
                        curve: SpaceCurve::Free(Arc::new(placed)),
                        valid_range: (0., period),
                        period: Some(period),
                        start_u: orig_u.rem_euclid(period),
                        sign,
                        max_travel_override: Some(span),
                        source: CurveSource::Continued(KeptContinuation::Stored),
                    });
                }
                Curve::Nurbs(n) if n.spline().knots().is_closed() => {
                    let period = n.span();
                    let placed = Placed::new(Curve::Nurbs(n.clone()), iso);
                    return Ok(Self {
                        curve: SpaceCurve::Free(Arc::new(placed)),
                        valid_range: (0., period),
                        period: Some(period),
                        start_u: orig_u.rem_euclid(period),
                        sign,
                        max_travel_override: Some(span),
                        source: CurveSource::Continued(KeptContinuation::Stored),
                    });
                }
                _ => {}
            }
        }
        Ok(Self {
            curve: (*edge.owned_curve_local()).clone(),
            valid_range: (range_lo, range_hi),
            period: None,
            start_u: orig_u,
            sign,
            max_travel_override: Some(span),
            source: CurveSource::Continued(KeptContinuation::Stored),
        })
    }

    /// Builds a walk curve on an intersection `branch` between `surfaces` inside `search_box`,
    /// starting at `start_point` in direction `sign` (`+1.0` or `-1.0`). Returns `None` if
    /// `start_point` does not lie on `branch` within `tolerance`.
    pub fn from_branch(
        branch: &Branch,
        surfaces: [&Placed<Surface>; 2],
        faces: [FaceKey; 2],
        search_box: &Aabb<Vector3>,
        start_point: Point3,
        sign: f64,
        tolerance: f64,
    ) -> Result<Option<Self>, OpError> {
        let ranges = branch.ranges(search_box);
        for (arc, (s0, s1)) in ranges {
            if !(s0.is_finite() && s1.is_finite() && s0 < s1) {
                continue;
            }
            let Some(walk) =
                branch_to_walk_space_curve(arc.as_ref(), surfaces, faces, (s0, s1), tolerance)?
            else {
                continue;
            };
            let Ok(u_proj) = walk.curve.project(&start_point, None) else {
                continue;
            };
            if (walk.curve.point(u_proj) - start_point).length() > tolerance {
                continue;
            }
            let start_u = match walk.period {
                Some(p) => u_proj.0.rem_euclid(p),
                None => u_proj.0.clamp(walk.valid_range.0, walk.valid_range.1),
            };
            return Ok(Some(Self {
                curve: walk.curve,
                valid_range: walk.valid_range,
                period: walk.period,
                start_u,
                sign,
                max_travel_override: None,
                source: CurveSource::Intersection {
                    branch: arc.into_owned(),
                    s_offset: walk.s_offset,
                    s_scale: walk.s_scale,
                },
            }));
        }
        Ok(None)
    }

    /// The same curve traveled in the opposite direction from `start_u`.
    pub fn reversed(&self) -> Self {
        Self {
            sign: -self.sign,
            max_travel_override: None,
            ..self.clone()
        }
    }

    /// Maximum positive travel parameter along this curve inside its valid range.
    pub fn max_travel(&self) -> f64 {
        let natural = match self.period {
            Some(p) => p,
            None => match self.sign > 0. {
                true => (self.valid_range.1 - self.start_u).max(0.),
                false => (self.start_u - self.valid_range.0).max(0.),
            },
        };
        match self.max_travel_override {
            Some(limit) => natural.min(limit.max(0.)),
            None => natural,
        }
    }

    /// Curve parameter `u` at positive travel distance `travel` from `start_u`.
    pub fn u_at_travel(&self, travel: f64) -> f64 {
        let raw = self.start_u + self.sign * travel;
        match self.period {
            Some(p) => raw.rem_euclid(p),
            None => raw,
        }
    }

    /// Point at positive travel distance `travel` from `start_u`.
    pub fn point_at_travel(&self, travel: f64) -> Point3 {
        self.curve.point(Umm(self.u_at_travel(travel)))
    }

    /// Unit travel tangent at positive travel distance `travel` from `start_u`.
    pub fn tangent_at_travel(&self, travel: f64) -> Option<Vector3> {
        let u = Umm(self.u_at_travel(travel));
        let t = self.curve.tangent(u) * self.sign;
        let (v0, v1) = self.valid_range;
        let p0 = self.curve.point(Umm(v0));
        let p1 = self.curve.point(Umm(v1));
        let pm = self.curve.point(Umm(0.5 * (v0 + v1)));
        let extent = (p1 - p0).length().max((pm - p0).length());
        let zero = rounding::to_t(rounding::of(extent), v1 - v0).unwrap_or(rounding::of(1.));
        let len = t.length();
        (len > zero).then(|| t / len)
    }

    /// Converts a spatial tolerance in millimetres to curve parameter units at `travel`.
    pub fn param_tol_at(&self, travel: f64, spatial_tol: f64) -> f64 {
        let speed = self.curve.tangent(Umm(self.u_at_travel(travel))).length();
        let fallback = rounding::of(
            self.period
                .unwrap_or_else(|| rounding::range_size(self.valid_range.0, self.valid_range.1)),
        );
        rounding::to_t(spatial_tol, speed).unwrap_or(fallback)
    }

    /// Finds the travel distance `travel > min_travel` where this curve passes within `tolerance`
    /// of `point`. Returns `None` if `point` is not on the curve ahead of `min_travel`.
    pub fn travel_to_point(&self, point: Point3, min_travel: f64, tolerance: f64) -> Option<f64> {
        let u = self.curve.project(&point, None).ok()?;
        if (self.curve.point(u) - point).length() > tolerance {
            return None;
        }
        let travel = self.u_to_travel(u.0, min_travel)?;
        let end_tol = self.param_tol_at(self.max_travel(), tolerance);
        (travel > min_travel && travel <= self.max_travel() + end_tol).then_some(travel)
    }

    /// Maps a parameter `u` on `self.curve` to positive travel distance `> min_travel`.
    pub fn u_to_travel(&self, u: f64, min_travel: f64) -> Option<f64> {
        let limit = self.max_travel();
        match self.period {
            Some(p) => {
                let raw = (u - self.start_u) * self.sign;
                let mut d = raw.rem_euclid(p);
                if d <= min_travel {
                    d += p;
                }
                (d <= limit).then_some(d)
            }
            None => {
                let d = (u - self.start_u) * self.sign;
                (d > min_travel && d <= limit).then_some(d)
            }
        }
    }

    /// Finds where this curve ahead of `min_travel` meets `surface`, ordered by increasing travel.
    pub fn meetings_with_surface<'s>(
        &self,
        surface: impl Into<PlacedOwnerRef<'s, Surface>>,
        min_travel: f64,
        tolerance: f64,
    ) -> Vec<TravelMeeting> {
        let surface = surface.into();
        let search_range = match self.period {
            Some(p) => (0., p),
            None => match self.sign > 0. {
                true => (self.start_u, self.valid_range.1),
                false => (self.valid_range.0, self.start_u),
            },
        };
        if search_range.0 >= search_range.1 {
            return Vec::new();
        }
        let raw = intersect::curve_surface(self.curve.borrowed(), search_range, surface, tolerance);
        let mut out = Vec::new();
        for m in raw {
            match m {
                CurveSurfaceMeeting::Point(cm) => {
                    if let Some(travel) = self.u_to_travel(cm.t, min_travel) {
                        out.push(TravelMeeting::Point {
                            travel,
                            point: cm.point,
                        });
                    }
                }
                CurveSurfaceMeeting::Stretch { t, .. } => {
                    if let Some(travel_start) = self.stretch_travel_start(t, min_travel) {
                        out.push(TravelMeeting::Stretch { travel_start });
                    }
                }
            }
        }
        out.sort_by(|a, b| {
            let ta = match a {
                TravelMeeting::Point { travel, .. } => *travel,
                TravelMeeting::Stretch { travel_start } => *travel_start,
            };
            let tb = match b {
                TravelMeeting::Point { travel, .. } => *travel,
                TravelMeeting::Stretch { travel_start } => *travel_start,
            };
            ta.total_cmp(&tb)
        });
        if self.period.is_some() {
            // A periodic curve searched over `(0., p)` can report the same crossing at both
            // `u = 0` and `u = p`, which map to the same travel distance and point.
            let mut deduped: Vec<TravelMeeting> = Vec::with_capacity(out.len());
            for item in out {
                let is_dup = match (deduped.last(), item) {
                    (
                        Some(TravelMeeting::Point {
                            travel: prev_t,
                            point: prev_p,
                        }),
                        TravelMeeting::Point { travel, point },
                    ) => {
                        let param_tol = self.param_tol_at(travel, tolerance);
                        (travel - *prev_t).abs() <= param_tol
                            && (point - *prev_p).length() <= tolerance
                    }
                    _ => false,
                };
                if !is_dup {
                    deduped.push(item);
                }
            }
            return deduped;
        }
        out
    }

    /// Maps a coincident parameter stretch `t` on `self.curve` to its earliest forward travel
    /// distance (`0.` when already overlapping at the walk's start), or `None` when the stretch
    /// does not enter `(min_travel, max_travel]`.
    fn stretch_travel_start(&self, t: (f64, f64), min_travel: f64) -> Option<f64> {
        let (u_lo, u_hi) = (t.0.min(t.1), t.0.max(t.1));
        let limit = self.max_travel();
        match self.period {
            Some(p) => {
                let span = u_hi - u_lo;
                if span <= min_travel {
                    return None;
                }
                if span >= p - min_travel {
                    return (limit > min_travel).then_some(0.);
                }
                let s_rel = (self.start_u - u_lo).rem_euclid(p);
                let start = if self.sign > 0. {
                    if s_rel < span && span - s_rel > min_travel {
                        0.
                    } else {
                        let d = (u_lo - self.start_u).rem_euclid(p);
                        if d <= min_travel { 0. } else { d }
                    }
                } else if s_rel > min_travel && s_rel <= span {
                    0.
                } else {
                    let d = (self.start_u - u_hi).rem_euclid(p);
                    if d <= min_travel { 0. } else { d }
                };
                (start <= limit).then_some(start)
            }
            None => {
                let d0 = (u_lo - self.start_u) * self.sign;
                let d1 = (u_hi - self.start_u) * self.sign;
                let (d_lo, d_hi) = (d0.min(d1), d0.max(d1));
                let overlap_lo = d_lo.max(0.);
                let overlap_hi = d_hi.min(limit);
                (overlap_hi > min_travel && overlap_lo <= overlap_hi).then_some(overlap_lo)
            }
        }
    }

    /// Checks that sampled points along `[0, end_travel]` lie within `tolerance` of both surfaces.
    pub fn lies_on_surfaces(
        &self,
        end_travel: f64,
        sa: &Placed<Surface>,
        sb: &Placed<Surface>,
        tolerance: f64,
    ) -> bool {
        (0..=ON_SURFACE_SAMPLES).all(|k| {
            let d = end_travel * k as f64 / ON_SURFACE_SAMPLES as f64;
            let p = self.point_at_travel(d);
            let on = |s: &Placed<Surface>| {
                s.project(&p, None)
                    .is_ok_and(|uv| (s.point(uv) - p).length() <= tolerance)
            };
            on(sa) && on(sb)
        })
    }

    /// Parameter range `(lo, hi)` on `self.curve` (ordered `lo < hi`, possibly wrapping past
    /// `period` when periodic) covered by traveling `0..=end_travel`.
    pub fn curve_range_for_travel(&self, end_travel: f64) -> (f64, f64) {
        let u0 = self.start_u;
        let u1 = self.start_u + self.sign * end_travel;
        if u0 <= u1 { (u0, u1) } else { (u1, u0) }
    }

    /// Maps `[0, end_travel]` to the branch parameter range `(s0, s1)` with `s0 < s1` when this
    /// walk curve came from an intersection `Branch`.
    pub fn branch_range_for_travel(
        &self,
        end_travel: f64,
        p_start: Point3,
        p_end: Point3,
    ) -> Option<(&Branch, (f64, f64), bool)> {
        let CurveSource::Intersection {
            branch,
            s_offset,
            s_scale,
        } = &self.source
        else {
            return None;
        };
        if matches!(branch, Branch::Hyperbola { .. }) {
            let s_a = project_hyperbola_s(branch, p_start)?;
            let s_b = project_hyperbola_s(branch, p_end)?;
            return if s_a <= s_b {
                Some((branch, (s_a, s_b), true))
            } else {
                Some((branch, (s_b, s_a), false))
            };
        }
        let u_a = self.start_u;
        let u_b = self.start_u + self.sign * end_travel;
        let s_a = s_offset + u_a * s_scale;
        let s_b = s_offset + u_b * s_scale;
        if s_a <= s_b {
            Some((branch, (s_a, s_b), true))
        } else {
            Some((branch, (s_b, s_a), false))
        }
    }
}

struct BranchWalkData {
    curve: SpaceCurve,
    valid_range: (f64, f64),
    period: Option<f64>,
    s_offset: f64,
    s_scale: f64,
}

/// Converts a `Branch` over `(s0, s1)` into a `SpaceCurve` suitable for `curve_surface` and
/// walking.
fn branch_to_walk_space_curve(
    branch: &Branch,
    surfaces: [&Placed<Surface>; 2],
    faces: [FaceKey; 2],
    (s0, s1): (f64, f64),
    tolerance: f64,
) -> Result<Option<BranchWalkData>, OpError> {
    match branch {
        Branch::Line { .. } => {
            let p0 = branch.point(s0);
            let p1 = branch.point(s1);
            let Ok((line, iso)) = Line::between(&p0, &p1) else {
                return Ok(None);
            };
            let len = line.length();
            let placed = Placed::new(Curve::Line(line), Rigid::new(iso)?);
            Ok(Some(BranchWalkData {
                curve: SpaceCurve::Free(Arc::new(placed)),
                valid_range: (0., len),
                period: None,
                s_offset: s0,
                s_scale: 1.,
            }))
        }
        Branch::Circle {
            centre,
            normal,
            radius,
        } => {
            let period = core::f64::consts::TAU * radius;
            let start = branch.point(0.);
            let towards = normal.cross(start - centre);
            let (circle, iso) = Circle::from_centre(centre, &start, &towards, period)?;
            let placed = Placed::new(Curve::Circle(circle), Rigid::new(iso)?);
            Ok(Some(BranchWalkData {
                curve: SpaceCurve::Free(Arc::new(placed)),
                valid_range: (0., period),
                period: Some(period),
                s_offset: 0.,
                s_scale: 1.,
            }))
        }
        Branch::Ellipse {
            centre,
            major,
            normal,
            radii,
            start,
        } => {
            let scale = 0.5 * (radii.0 + radii.1);
            let period = core::f64::consts::TAU * scale;
            let ellipse = Ellipse::new(radii.0, radii.1, *start, period)?;
            let iso = isometry_from_axes(*centre, *normal, *major)?;
            let placed = Placed::new(Curve::Ellipse(ellipse), Rigid::new(iso)?);
            Ok(Some(BranchWalkData {
                curve: SpaceCurve::Free(Arc::new(placed)),
                valid_range: (0., period),
                period: Some(period),
                s_offset: 0.,
                s_scale: 1. / scale,
            }))
        }
        Branch::Hyperbola { .. } => {
            let (nurbs, isometry) = build_hyperbola_nurbs(branch, (s0, s1))?;
            let span = nurbs.span();
            let placed = Placed::new(Curve::Nurbs(nurbs), isometry);
            Ok(Some(BranchWalkData {
                curve: SpaceCurve::Free(Arc::new(placed)),
                valid_range: (0., span),
                period: None,
                s_offset: s0,
                s_scale: 1.,
            }))
        }
        Branch::Points { points, closed, .. } => {
            if points.len() < 2 {
                return Ok(None);
            }
            let fitted = intersect::fit_branch_points(
                branch,
                (s0, s1),
                surfaces[0],
                surfaces[1],
                [None, None],
                tolerance,
            )
            .map_err(|_| OpError::RemoveFailed {
                reason: RemoveReason::NotExtended,
                faces: faces.to_vec(),
            })?;
            if !fitted.met {
                return Err(OpError::RemoveFailed {
                    reason: RemoveReason::NotExtended,
                    faces: faces.to_vec(),
                });
            }
            let span = fitted.curve.span();
            let placed = Placed::new(fitted.curve, fitted.isometry);
            let period = closed.then_some(span);
            let s_scale = if span > 0. { (s1 - s0) / span } else { 1. };
            Ok(Some(BranchWalkData {
                curve: SpaceCurve::Free(Arc::new(placed)),
                valid_range: (0., span),
                period,
                s_offset: s0,
                s_scale,
            }))
        }
    }
}

/// Builds a standardised NURBS representation of a `Branch::Hyperbola` over `(s0, s1)`.
fn build_hyperbola_nurbs(
    branch: &Branch,
    range: (f64, f64),
) -> Result<(NurbsCurve, Rigid<Isometry3>), OpError> {
    let Branch::Hyperbola {
        centre,
        major,
        normal,
        radii,
        start,
    } = branch
    else {
        return Err(OpError::Invalid("expected a hyperbola branch"));
    };
    let arc = intersect::hyperbola_arc((centre, major, normal), *radii, *start, range)?;
    let (nurbs, iso) = NurbsCurve::standardised(arc)?;
    Ok((nurbs, Rigid::new(iso)?))
}

/// Projects `point` onto a `Branch::Hyperbola` to recover its hyperbolic parameter `s`.
fn project_hyperbola_s(branch: &Branch, point: Point3) -> Option<f64> {
    let Branch::Hyperbola {
        centre,
        major,
        normal,
        radii,
        start,
    } = branch
    else {
        return None;
    };
    let minor = normal.cross(*major);
    let d = point - *centre;
    let y = d.dot(minor) / radii.1;
    Some(real::asinh(y) - *start)
}

/// Computes a safe line parameter interval `[lo, hi]` covering both `search_box` and `orig_u`.
fn line_box_range(
    origin: Point3,
    dir: Vector3,
    search_box: &Aabb<Vector3>,
    orig_u: f64,
    pad: f64,
) -> (f64, f64) {
    let corners = (0..8).map(|i| {
        let pick = |bit: usize, a: f64, b: f64| if (i >> bit) & 1 == 0 { a } else { b };
        Point3::new(
            pick(0, search_box.min.x, search_box.max.x),
            pick(1, search_box.min.y, search_box.max.y),
            pick(2, search_box.min.z, search_box.max.z),
        )
    });
    let (mut lo, mut hi) = (orig_u, orig_u);
    for c in corners {
        let t = (c - origin).dot(dir);
        lo = lo.min(t);
        hi = hi.max(t);
    }
    (lo - pad, hi + pad)
}

fn slowest_curve_speed(curve: &Curve<Vector3>, lo: f64, hi: f64) -> f64 {
    let mid = 0.5 * (lo + hi);
    let zero = rounding::of(rounding::size_of([curve.point(Umm(mid))]));
    let mut least = f64::INFINITY;
    for k in 0..=ON_SURFACE_SAMPLES {
        let u = lo + (hi - lo) * k as f64 / ON_SURFACE_SAMPLES as f64;
        let speed = curve.tangent(Umm(u)).length();
        if speed > zero {
            least = least.min(speed);
        }
    }
    least
}

/// Lazy per-opening cache of surface-surface intersections.
pub(super) struct PairCache {
    search_box: Aabb<Vector3>,
    base_tolerance: f64,
    cache: BTreeMap<(FaceKey, FaceKey), Result<SurfaceIntersection, OpError>>,
}

impl PairCache {
    pub fn new(search_box: Aabb<Vector3>, base_tolerance: f64) -> Self {
        Self {
            search_box,
            base_tolerance,
            cache: BTreeMap::new(),
        }
    }

    /// Returns the cached surface intersection of `a` and `b`, computing it on first request.
    pub fn get(
        &mut self,
        a: FaceKey,
        b: FaceKey,
        sa: &PreparedSurface,
        sb: &PreparedSurface,
    ) -> Result<&SurfaceIntersection, OpError> {
        let key = if a <= b { (a, b) } else { (b, a) };
        if !self.cache.contains_key(&key) {
            let tol = self.base_tolerance.max(sa.tolerance).max(sb.tolerance);
            let res = intersect::surfaces(&sa.surface, &sb.surface, &self.search_box, tol).map_err(
                |_| OpError::RemoveFailed {
                    reason: RemoveReason::TraceFailed,
                    faces: vec![key.0, key.1],
                },
            );
            self.cache.insert(key, res);
        }
        match self.cache.get(&key) {
            Some(Ok(hit)) => Ok(hit),
            Some(Err(err)) => Err(err.clone()),
            None => unreachable!("key was inserted above"),
        }
    }
}

/// Stored 3D curve and its two pcurves built from an intersection branch.
#[derive(Clone, Debug)]
pub(super) struct BuiltBranchCurve {
    pub curve: Curve<Vector3>,
    pub isometry: Rigid<Isometry3>,
    pub range: (Umm, Umm),
    pub pcurves: [Pcurve; 2],
    pub tolerance: f64,
}

/// Converts a piece `(s0, s1)` (with `s0 < s1`) of an intersection `branch` between `sa` and `sb`
/// into a stored curve with pcurves on both surfaces. Refuses with `NotExtended` if a traced
/// branch stopped short or its adaptive fit missed `tolerance`.
pub(super) fn build_branch_curve(
    branch: &Branch,
    range: (f64, f64),
    ends: [Option<Point3>; 2],
    faces: [FaceKey; 2],
    surfaces: [&PreparedSurface; 2],
    base_tolerance: f64,
) -> Result<BuiltBranchCurve, OpError> {
    let (s0, s1) = range;
    let tol = base_tolerance
        .max(surfaces[0].tolerance)
        .max(surfaces[1].tolerance);
    let mut joint: [Option<Pcurve>; 2] = [None, None];
    let (curve, isometry) = match branch {
        Branch::Line { .. } => {
            let p0 = ends[0].unwrap_or_else(|| branch.point(s0));
            let p1 = ends[1].unwrap_or_else(|| branch.point(s1));
            let (line, iso) = Line::between(&p0, &p1)?;
            (Curve::Line(line), Rigid::new(iso)?)
        }
        Branch::Circle {
            centre,
            normal,
            radius,
        } => {
            let start = ends[0].unwrap_or_else(|| branch.point(s0));
            let towards = normal.cross(start - centre);
            let period = core::f64::consts::TAU * radius;
            let len = (s1 - s0).min(period);
            let (circle, iso) = Circle::from_centre(centre, &start, &towards, len)?;
            (Curve::Circle(circle), Rigid::new(iso)?)
        }
        Branch::Ellipse {
            centre,
            major,
            normal,
            radii,
            start,
        } => {
            let scale = 0.5 * (radii.0 + radii.1);
            let arc = (s1 - s0) * scale;
            let ellipse = Ellipse::new(radii.0, radii.1, start + s0, arc)?;
            let iso = isometry_from_axes(*centre, *normal, *major)?;
            (Curve::Ellipse(ellipse), Rigid::new(iso)?)
        }
        Branch::Hyperbola { .. } => {
            let (nurbs, isometry) = build_hyperbola_nurbs(branch, (s0, s1))?;
            (Curve::Nurbs(nurbs), isometry)
        }
        Branch::Points { stopped, .. } => {
            if stopped.iter().any(Stop::short) {
                return Err(OpError::RemoveFailed {
                    reason: RemoveReason::NotExtended,
                    faces: faces.to_vec(),
                });
            }
            let fitted = intersect::fit_branch_points(
                branch,
                (s0, s1),
                &surfaces[0].surface,
                &surfaces[1].surface,
                ends,
                tol,
            )
            .map_err(|_| OpError::RemoveFailed {
                reason: RemoveReason::NotExtended,
                faces: faces.to_vec(),
            })?;
            if !fitted.met {
                return Err(OpError::RemoveFailed {
                    reason: RemoveReason::NotExtended,
                    faces: faces.to_vec(),
                });
            }
            for (i, pc) in fitted.pcurves.into_iter().enumerate() {
                joint[i] = pc.map(|(p, _)| p);
            }
            (fitted.curve, fitted.isometry)
        }
    };

    let span = curve.span();
    let curve_range = (Umm(0.), Umm(span));
    let space_curve = SpaceCurve::Free(Arc::new(Placed::new(curve.clone(), isometry)));

    let mut fit_one = |i: usize| -> Result<Pcurve, OpError> {
        if let Some(pc) = joint[i].take() {
            return Ok(pc);
        }
        let surf = surfaces[i];
        let uncertainty = Uncertainty {
            curve: tol,
            surface: surf.tolerance,
        };
        let (pc, error) = pcurve_over(&surf.surface, &space_curve, curve_range, tol, uncertainty)
            .map_err(|_| OpError::RemoveFailed {
            reason: RemoveReason::NotExtended,
            faces: faces.to_vec(),
        })?;
        if error > tol {
            return Err(OpError::RemoveFailed {
                reason: RemoveReason::NotExtended,
                faces: faces.to_vec(),
            });
        }
        Ok(pc)
    };
    let pa = fit_one(0)?;
    let pb = fit_one(1)?;
    Ok(BuiltBranchCurve {
        curve,
        isometry,
        range: curve_range,
        pcurves: [pa, pb],
        tolerance: tol,
    })
}

/// Extends a non-periodic NURBS edge only past its walking end in doubling steps up to
/// `search_box`, keeping the longest positive-weight extension and stopping once the curve leaves
/// `search_box`.
fn extend_nurbs_one_sided_stepped(
    n: &NurbsCurve,
    iso: Rigid<Isometry3>,
    orig_u: f64,
    sign: f64,
    (range_lo, range_hi): (f64, f64),
    search_box: &Aabb<Vector3>,
    faces: [FaceKey; 2],
) -> Result<WalkCurve, OpError> {
    let spline = n.spline();
    // `NurbsCurve::new` shifts its spline's domain to start at 0, so `orig_u` and
    // `spline.domain()` share the same parameterisation.
    let (dom_lo, dom_hi) = spline.domain();
    let box_diag = (search_box.max - search_box.min).length().max(1.);
    let geom = Curve::Nurbs(n.clone());
    let speed = slowest_curve_speed(&geom, range_lo, range_hi);
    if !speed.is_finite() || speed <= 0. {
        return Err(OpError::RemoveFailed {
            reason: RemoveReason::NotExtended,
            faces: faces.to_vec(),
        });
    }
    let tip_outside_box = |sp: &golf_core::nurbs::Spline<Vector3>| -> bool {
        let (lo, hi) = sp.domain();
        let tip = iso * sp.point(if sign > 0. { hi } else { lo });
        tip.x < search_box.min.x
            || tip.x > search_box.max.x
            || tip.y < search_box.min.y
            || tip.y > search_box.max.y
            || tip.z < search_box.min.z
            || tip.z > search_box.max.z
    };

    // If the stored spline's unextended walking end already lies outside `search_box`, reuse it.
    if (sign > 0. && orig_u < dom_hi || sign < 0. && orig_u > dom_lo) && tip_outside_box(spline) {
        let span = n.span();
        let placed = Placed::new(Curve::Nurbs(n.clone()), iso);
        return Ok(WalkCurve {
            curve: SpaceCurve::Free(Arc::new(placed)),
            valid_range: (0., span),
            period: None,
            start_u: orig_u,
            sign,
            max_travel_override: None,
            source: CurveSource::Continued(KeptContinuation::ExtendedNurbs {
                nurbs: n.clone(),
                shift: 0.,
            }),
        });
    }

    let edge_span = (range_hi - range_lo).max(dom_hi - dom_lo);
    let max_margin = (box_diag / speed).max(edge_span);
    let try_extend = |reach: f64| -> Option<golf_core::nurbs::Spline<Vector3>> {
        let (before, after) = match sign > 0. {
            true => (0., reach),
            false => (reach, 0.),
        };
        super::surfaces::extend_spline_in_pieces(spline, before, after).ok()
    };

    let initial_step = (edge_span * INITIAL_NURBS_STEP_FRAC).min(max_margin);
    let mut best: Option<(golf_core::nurbs::Spline<Vector3>, f64)> = None;
    let mut failed_reach: Option<f64> = None;

    if let Some(ext) = try_extend(initial_step) {
        let outside = tip_outside_box(&ext);
        best = Some((ext, initial_step));
        if !outside && initial_step < max_margin {
            let mut reach = (initial_step * 2.).min(max_margin);
            loop {
                if let Some(next_ext) = try_extend(reach) {
                    let next_outside = tip_outside_box(&next_ext);
                    best = Some((next_ext, reach));
                    if next_outside || reach >= max_margin {
                        break;
                    }
                    reach = (reach * 2.).min(max_margin);
                } else {
                    failed_reach = Some(reach);
                    break;
                }
            }
        }
    } else {
        failed_reach = Some(initial_step);
        let mut step = initial_step * 0.5;
        for _ in 0..NURBS_SHRINK_STEPS {
            if let Some(ext) = try_extend(step) {
                best = Some((ext, step));
                break;
            }
            failed_reach = Some(step);
            step *= 0.5;
        }
    }

    if let (Some((_, ok_reach)), Some(mut hi_fail)) = (&best, failed_reach) {
        let mut lo_ok = *ok_reach;
        for _ in 0..NURBS_REFINE_STEPS {
            let mid = 0.5 * (lo_ok + hi_fail);
            if let Some(ext) = try_extend(mid) {
                let outside = tip_outside_box(&ext);
                best = Some((ext, mid));
                lo_ok = mid;
                if outside {
                    break;
                }
            } else {
                hi_fail = mid;
            }
        }
    }

    let Some((extended, _)) = best else {
        return Err(OpError::RemoveFailed {
            reason: RemoveReason::NotExtended,
            faces: faces.to_vec(),
        });
    };
    let shift = dom_lo - extended.domain().0;
    let nurbs = NurbsCurve::new(extended).map_err(|_| OpError::RemoveFailed {
        reason: RemoveReason::NotExtended,
        faces: faces.to_vec(),
    })?;
    let span = nurbs.span();
    let placed = Placed::new(Curve::Nurbs(nurbs.clone()), iso);
    Ok(WalkCurve {
        curve: SpaceCurve::Free(Arc::new(placed)),
        valid_range: (0., span),
        period: None,
        start_u: orig_u + shift,
        sign,
        max_travel_override: None,
        source: CurveSource::Continued(KeptContinuation::ExtendedNurbs { nurbs, shift }),
    })
}
