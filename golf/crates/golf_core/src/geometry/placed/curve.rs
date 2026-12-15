/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::borrow::Cow;
use std::sync::Arc;

use golf_spaces::Coords;
use golf_spaces::Isometry3;
use golf_spaces::MeshTolerance;
use golf_spaces::Point3;
use golf_spaces::Toleranced;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::quadrature::doubling_rule;
use golf_spaces::real;
use golf_spaces::rounding;

use crate::geometry::Axis;
use crate::geometry::Curve;
use crate::geometry::CurveKind;
use crate::geometry::GeometryError;
use crate::geometry::Isometry;
use crate::geometry::MAX_DEPTH;
use crate::geometry::Pcurve;
use crate::geometry::Placed;
use crate::geometry::PlacedRef;
use crate::geometry::ProjectError;
use crate::geometry::ProjectionRequest;
use crate::geometry::Stored;
use crate::geometry::Surface;
use crate::geometry::UVmm;
use crate::geometry::Umm;

/// The share of the chord tolerance a curve on a surface gives its pcurve's chords, where the
/// surface's bend between them needs the rest.
const PCURVE_SHARE: f64 = 0.5;

/// The most times a curve on a surface's range is halved to plan each part by the surface's bounds
/// over that part alone.
const PLAN_HALVINGS: u32 = 32;
/// The share of a range's steps the pieces it is split into, each planned by the surface's bounds
/// over it, must need less than for the range to be planned in them. A design value: a surface
/// whose bounds are the same along the range keeps one piece.
const SPLIT_SHARE: f64 = 0.75;
/// The most steps a range of a curve on a surface may need and be planned whole without looking at
/// its halves. A design value: a feature much shorter than the range adds at most this many steps
/// to the range it is in.
const EXPLORED_STEPS: f64 = 64.;

/// The most Newton steps a projection onto a curve on a surface takes.
const PROJECT_STEPS: usize = 32;

/// A Newton step at most this, relative to the parameter, ends a projection onto a curve on a
/// surface.
const PROJECT_STEP: f64 = 1e-14;

/// Relative convergence target for adaptive Gauss–Legendre arc-length quadrature.
const LENGTH_REL_TOL: f64 = 1e-10;

/// Absolute length floor (in mm) preventing sub-millimetre panels from subdividing to rounding noise.
const LENGTH_ABS_FLOOR: f64 = 1.0;

/// How many nested Gauss–Legendre rules, of 8 to 64 nodes, are tried per panel before subdividing.
const LENGTH_QUAD_RULES: usize = 4;

/// Maximum panel bisections for adaptive Gauss–Legendre arc-length quadrature.
const MAX_LENGTH_QUAD_DEPTH: u8 = 12;

/// Estimates `∫_a^b speed(u) du` by nested Gauss–Legendre quadrature with adaptive panel bisection
/// up to [`MAX_LENGTH_QUAD_DEPTH`]. Not a proven error bound; returns the finest panel estimate if
/// the depth cap is reached.
fn integrate_smooth(a: f64, b: f64, speed: &impl Fn(f64) -> f64) -> f64 {
    if !a.is_finite() || !b.is_finite() || a >= b {
        return 0.;
    }
    let mut total = 0.;
    let mut stack = vec![(a, b, 0u8)];
    while let Some((lo, hi, depth)) = stack.pop() {
        let mut estimates = (0..)
            .map_while(doubling_rule)
            .take(LENGTH_QUAD_RULES)
            .map(|rule| rule.integrate(lo, hi, speed));
        let mut prev = estimates.next().unwrap_or(0.);
        let mut converged = false;
        for cur in estimates {
            if (cur - prev).abs() <= LENGTH_REL_TOL * cur.abs().max(LENGTH_ABS_FLOOR) {
                total += cur;
                converged = true;
                break;
            }
            prev = cur;
        }
        if !converged {
            let mid = 0.5 * (lo + hi);
            if depth < MAX_LENGTH_QUAD_DEPTH && mid > lo && mid < hi {
                stack.push((mid, hi, depth + 1));
                stack.push((lo, mid, depth + 1));
            } else {
                total += prev;
            }
        }
    }
    total
}

fn nurbs_length_between(n: &crate::geometry::NurbsCurve<Vector3>, lo: f64, hi: f64) -> f64 {
    let inner = n.spline();
    let (dom_lo, dom_hi) = inner.domain();
    let speed = |u: f64| inner.derivatives::<2>(u)[1].length();
    let integrate_in_domain = |a: f64, b: f64| -> f64 {
        let raw_knots = inner.knots().knots();
        inner
            .knots()
            .spans()
            .filter_map(|span| {
                let s_lo = a.max(raw_knots[span]);
                let s_hi = b.min(raw_knots[span + 1]);
                (s_lo < s_hi).then(|| integrate_smooth(s_lo, s_hi, &speed))
            })
            .sum()
    };
    if let Some(period) = n.period().filter(|&p| p.is_finite() && p > 0.) {
        let full_laps = ((hi - lo) / period).floor();
        let mut total = 0.;
        let rem_lo = lo + full_laps * period;
        if full_laps >= 1. {
            total += full_laps * integrate_in_domain(dom_lo, dom_hi);
        }
        if rem_lo < hi {
            let first_turn = (rem_lo / period).floor() as i64;
            let last_turn = (hi / period).floor() as i64;
            for turn in first_turn..=last_turn {
                let lap = turn as f64 * period;
                let a = (rem_lo.max(lap) - lap).clamp(dom_lo, dom_hi);
                let b = (hi.min(lap + period) - lap).clamp(dom_lo, dom_hi);
                if a < b {
                    total += integrate_in_domain(a, b);
                }
            }
        }
        return total;
    }
    let mut total = 0.;
    if lo < dom_lo {
        total += (hi.min(dom_lo) - lo) * speed(dom_lo);
    }
    let mid_lo = lo.max(dom_lo);
    let mid_hi = hi.min(dom_hi);
    if mid_lo < mid_hi {
        total += integrate_in_domain(mid_lo, mid_hi);
    }
    if hi > dom_hi {
        total += (hi - lo.max(dom_hi)) * speed(dom_hi);
    }
    total
}

impl<S: Stored<Curve<Vector3>>> Placed<Curve<Vector3>, S> {
    /// The length of the curve's parameter domain.
    pub fn span(&self) -> f64 {
        self.as_geometry().span()
    }

    /// The point at `u`, in the part frame.
    pub fn point(&self, u: Umm) -> Point3 {
        self.isometry * self.as_geometry().point(u)
    }

    /// The derivative of [`Self::point`] by `u`, in the part frame.
    pub fn tangent(&self, u: Umm) -> Vector3 {
        self.isometry.rotation() * self.as_geometry().tangent(u)
    }

    /// The parameter of the nearest point to `p`, found to the accuracy `request` asks for, as
    /// [`Curve::project_for`] finds it.
    ///
    /// # Errors
    ///
    /// The [`ProjectError`] of [`Curve::project_for`].
    pub fn project_for(
        &self,
        p: &Point3,
        hint: Option<Umm>,
        request: ProjectionRequest,
    ) -> Result<Umm, ProjectError> {
        self.as_geometry()
            .project_for(&self.isometry.inverse_transform_point(*p), hint, request)
    }

    /// The parameter of the nearest point to `p`, as [`Curve::project`] finds it.
    pub fn project(&self, p: &Point3, hint: Option<Umm>) -> Result<Umm, ProjectError> {
        self.as_geometry()
            .project(&self.isometry.inverse_transform_point(*p), hint)
    }

    /// [`Curve::derivatives`], placed.
    pub fn derivatives<const COUNT: usize>(&self, u: Umm) -> Option<[Vector3; COUNT]> {
        let values = self.as_geometry().derivatives::<COUNT>(u)?;
        Some(std::array::from_fn(|i| match i {
            0 => self.isometry.transform_point(values[i]),
            _ => self.isometry.rotation() * values[i],
        }))
    }
}

/// An edge's curve in the part frame: one of its own, or a pcurve raised through a surface.
#[derive(Clone, Debug)]
pub enum SpaceCurve {
    /// A curve of its own, placed in the part frame.
    Free(Arc<Placed<Curve<Vector3>>>),
    /// A pcurve on a surface, exactly on the surface.
    OnSurface {
        /// The surface, placed in the part frame.
        surface: Arc<Placed<Surface>>,
        /// The curve in the surface's parameters; its `u` is this curve's `u`.
        pcurve: Arc<Pcurve>,
        /// How deep the curve is built on other geometry, as [`Depth`](crate::geometry::Depth)
        /// counts it: at least one more than the surface's depth.
        depth: u8,
        /// The same curve over the pcurve's span, with the same `u`.
        free: Option<Arc<Placed<Curve<Vector3>>>>,
    },
}

impl SpaceCurve {
    /// `curve`, placed in the part frame by `isometry`.
    pub fn free(curve: Curve<Vector3>, isometry: golf_spaces::Rigid<Isometry<3>>) -> Self {
        SpaceCurve::Free(Arc::new(Placed::new(curve, isometry)))
    }

    /// The pcurve raised through `surface`, one deeper than the surface.
    ///
    /// # Errors
    ///
    /// - [`GeometryError::Start`] when `pcurve` has a nonzero parameter origin.
    /// - [`GeometryError::Depth`] when the depth would pass [`MAX_DEPTH`].
    pub fn on_surface(
        surface: Arc<Placed<Surface>>,
        pcurve: Pcurve,
    ) -> Result<Self, GeometryError> {
        if pcurve.origin() != 0. {
            return Err(GeometryError::Start(pcurve.origin()));
        }
        let depth = surface.depth().saturating_add(1);
        Self::on_surface_at_depth(surface, Arc::new(pcurve), depth)
    }

    /// The pcurve raised through `surface`, with the given depth, as when reading saved records.
    ///
    /// # Errors
    ///
    /// - [`GeometryError::Start`] when `pcurve` has a nonzero parameter origin.
    /// - [`GeometryError::Depth`] when `depth` is past [`MAX_DEPTH`].
    /// - [`GeometryError::ShallowDepth`] when `depth` is not more than the surface's.
    pub fn on_surface_at_depth(
        surface: Arc<Placed<Surface>>,
        pcurve: Arc<Pcurve>,
        depth: u8,
    ) -> Result<Self, GeometryError> {
        if pcurve.origin() != 0. {
            return Err(GeometryError::Start(pcurve.origin()));
        }
        if depth > MAX_DEPTH {
            return Err(GeometryError::Depth(depth));
        }
        let least = surface.depth().saturating_add(1);
        if depth < least {
            return Err(GeometryError::ShallowDepth { depth, least });
        }
        let free = crate::geometry::meet::Raised {
            surface: &surface,
            pcurve: &pcurve,
        }
        .as_free()
        .map(|(curve, isometry)| Arc::new(Placed::new(curve, isometry)));
        Ok(SpaceCurve::OnSurface {
            surface,
            pcurve,
            depth,
            free,
        })
    }

    /// How deep the curve is built on other geometry, as [`SpaceCurveRef::depth`] gives it.
    pub fn depth(&self) -> u8 {
        self.borrowed().depth()
    }

    /// The length of the curve's parameter domain, as [`SpaceCurveRef::span`] gives it.
    pub fn span(&self) -> f64 {
        self.borrowed().span()
    }

    /// The period of the curve where it is closed, as [`SpaceCurveRef::period`] gives it.
    pub fn period(&self) -> Option<f64> {
        self.borrowed().period()
    }

    /// Whether both are the same stored curve, as [`SpaceCurveRef::same_curve`] decides.
    pub fn same_curve(&self, other: &SpaceCurve) -> bool {
        self.borrowed().same_curve(&other.borrowed())
    }

    /// An equivalent free curve and its placement, where one is available, as
    /// [`SpaceCurveRef::as_free`] gives it.
    pub fn as_free(&self) -> Option<(Cow<'_, Curve<Vector3>>, golf_spaces::Rigid<Isometry<3>>)> {
        self.borrowed().as_free()
    }

    /// The same curve as a [`SpaceCurveRef`], which borrows its parts.
    pub fn borrowed(&self) -> SpaceCurveRef<'_> {
        match self {
            Self::Free(curve) => SpaceCurveRef::Free(curve.as_ref().as_ref()),
            Self::OnSurface {
                surface,
                pcurve,
                depth,
                free,
            } => SpaceCurveRef::OnSurface {
                surface: surface.as_ref().as_ref(),
                pcurve,
                depth: *depth,
                free: free.as_deref().map(Placed::as_ref),
            },
        }
    }

    /// The point at `u`, in the part frame.
    pub fn point(&self, u: Umm) -> Point3 {
        self.borrowed().point(u)
    }

    /// The derivative of [`Self::point`] by `u`, in the part frame.
    pub fn tangent(&self, u: Umm) -> Vector3 {
        self.borrowed().tangent(u)
    }

    /// The parameter of the nearest point to `point`, as [`SpaceCurveRef::project`] finds it.
    ///
    /// # Errors
    ///
    /// The [`ProjectError`] of [`SpaceCurveRef::project`].
    pub fn project(&self, point: &Point3, hint: Option<Umm>) -> Result<Umm, ProjectError> {
        self.borrowed().project(point, hint)
    }

    /// The parameter of the nearest point to `p`, to the accuracy `request` asks for, as
    /// [`SpaceCurveRef::project_for`] finds it.
    ///
    /// # Errors
    ///
    /// The [`ProjectError`] of [`SpaceCurveRef::project_for`].
    pub fn project_for(
        &self,
        p: &Point3,
        hint: Option<Umm>,
        request: ProjectionRequest,
    ) -> Result<Umm, ProjectError> {
        self.borrowed().project_for(p, hint, request)
    }

    /// The parameters of the mesh points over `range` the tolerance needs, as
    /// [`SpaceCurveRef::plan`] gives them.
    pub fn plan(&self, range: (Umm, Umm), tolerance: &MeshTolerance) -> Toleranced<Vec<f64>> {
        self.borrowed().plan(range, tolerance)
    }
}

/// A [`SpaceCurve`] that borrows its parts: an edge's curve in the part frame.
#[derive(Clone, Copy, Debug)]
pub enum SpaceCurveRef<'a> {
    /// A curve of its own, placed in the part frame.
    Free(PlacedRef<'a, Curve<Vector3>>),
    /// A pcurve on a surface, exactly on the surface.
    OnSurface {
        /// The surface, placed in the part frame.
        surface: PlacedRef<'a, Surface>,
        /// The curve in the surface's parameters; its `u` is this curve's `u`.
        pcurve: &'a Pcurve,
        /// How deep the curve is built on other geometry, as [`Depth`](crate::geometry::Depth)
        /// counts it.
        depth: u8,
        /// An equivalent free curve over the pcurve's span, using the same parameter.
        free: Option<PlacedRef<'a, Curve<Vector3>>>,
    },
}

impl<'a> SpaceCurveRef<'a> {
    /// The isometry that places the curve, or for a curve on a surface, the surface, in the part
    /// frame.
    pub fn placement(&self) -> golf_spaces::Rigid<Isometry<3>> {
        match self {
            Self::Free(curve) => curve.isometry,
            Self::OnSurface { surface, .. } => surface.isometry,
        }
    }

    /// The same curve, moved in the part frame by `isometry` after its own placement.
    ///
    /// # Errors
    ///
    /// The [`PlacementError`](golf_spaces::PlacementError) of composing the placements.
    pub fn moved(
        &self,
        isometry: golf_spaces::Rigid<Isometry<3>>,
    ) -> Result<Self, golf_spaces::PlacementError> {
        Ok(match self {
            Self::Free(curve) => Self::Free(curve.moved(isometry)?),
            Self::OnSurface {
                surface,
                pcurve,
                depth,
                free,
            } => Self::OnSurface {
                surface: surface.moved(isometry)?,
                pcurve,
                depth: *depth,
                free: free.map(|curve| curve.moved(isometry)).transpose()?,
            },
        })
    }

    /// An equivalent free curve over this curve's span, with the same `u`, where one is available.
    /// The curve is borrowed where the curve holds a free form, and made from the pcurve on a
    /// plane.
    pub fn as_free(&self) -> Option<(Cow<'a, Curve<Vector3>>, golf_spaces::Rigid<Isometry<3>>)> {
        match self {
            SpaceCurveRef::Free(placed) => Some((Cow::Borrowed(placed.geometry), placed.isometry)),
            SpaceCurveRef::OnSurface {
                pcurve,
                free: Some(placed),
                ..
            } if pcurve.origin() == 0. => Some((Cow::Borrowed(placed.geometry), placed.isometry)),
            SpaceCurveRef::OnSurface {
                surface, pcurve, ..
            } if pcurve.origin() == 0. && matches!(surface.geometry, Surface::Plane(_)) => {
                let curve = pcurve.curve().in_xy_plane().ok()?;
                let isometry = pcurve.isometry();
                let shift = isometry.translation();
                let lifted = Isometry3::from_parts(
                    golf_spaces::Vector3::new(shift.x, shift.y, 0.),
                    real::rotation3(Vector3::Z, real::angle2(isometry.rotation())),
                );
                Some((
                    Cow::Owned(curve),
                    surface
                        .isometry
                        .compose(golf_spaces::Rigid::new(lifted).ok()?)
                        .ok()?,
                ))
            }
            SpaceCurveRef::OnSurface { .. } => None,
        }
    }

    /// Whether both are the same stored curve: the same allocation and exactly equal placements,
    /// or for curves on a surface, the same pcurve, depth and surface. Geometric equivalence is
    /// not tested.
    pub fn same_curve(&self, other: &SpaceCurveRef<'_>) -> bool {
        match (self, other) {
            (Self::Free(a), SpaceCurveRef::Free(b)) => a.same_geometry(b),
            (
                Self::OnSurface {
                    surface: a,
                    pcurve: ap,
                    depth: ad,
                    ..
                },
                SpaceCurveRef::OnSurface {
                    surface: b,
                    pcurve: bp,
                    depth: bd,
                    ..
                },
            ) => std::ptr::eq(*ap, *bp) && ad == bd && a.same_geometry(b),
            _ => false,
        }
    }

    /// How deep the curve is built on other geometry, as [`Depth`](crate::geometry::Depth)
    /// counts it.
    pub fn depth(&self) -> u8 {
        match self {
            SpaceCurveRef::Free(c) => c.depth(),
            SpaceCurveRef::OnSurface { depth, .. } => *depth,
        }
    }

    /// The length of the curve's parameter domain.
    pub fn span(&self) -> f64 {
        match self {
            SpaceCurveRef::Free(c) => c.geometry.span(),
            SpaceCurveRef::OnSurface { pcurve, .. } => pcurve.span(),
        }
    }

    /// The period of the whole curve this one is part of, where it is closed. A curve on a
    /// surface shares its pcurve's `u`, so it has its pcurve's period.
    pub fn period(&self) -> Option<f64> {
        match self {
            SpaceCurveRef::Free(c) => c.geometry.period(),
            SpaceCurveRef::OnSurface { pcurve, .. } => pcurve.curve().period(),
        }
    }

    /// The point at `u`, in the part frame.
    pub fn point(&self, u: Umm) -> Point3 {
        match self {
            SpaceCurveRef::Free(c) => c.point(u),
            SpaceCurveRef::OnSurface {
                free: Some(c),
                pcurve,
                ..
            } if pcurve.origin() == 0. && (0. ..=pcurve.span()).contains(&u.0) => c.point(u),
            SpaceCurveRef::OnSurface {
                surface, pcurve, ..
            } => surface.isometry * surface.geometry.point(pcurve.point(u)),
        }
    }

    /// The derivative of [`Self::point`] by `u`, in the part frame.
    pub fn tangent(&self, u: Umm) -> Vector3 {
        match self {
            SpaceCurveRef::Free(c) => c.tangent(u),
            SpaceCurveRef::OnSurface {
                free: Some(c),
                pcurve,
                ..
            } if pcurve.origin() == 0. && (0. ..=pcurve.span()).contains(&u.0) => c.tangent(u),
            SpaceCurveRef::OnSurface {
                surface, pcurve, ..
            } => {
                let [su, sv] = surface.geometry.derivatives(pcurve.point(u));
                let d = pcurve.tangent(u);
                surface.isometry.rotation() * (su * d.x + sv * d.y)
            }
        }
    }

    fn search_seed(&self, p: &Point3, origin: f64, span: f64, period: Option<f64>) -> Umm {
        let range = match period {
            Some(period) => (origin, origin + period),
            None => (origin, origin + span),
        };
        Umm(crate::geometry::meet::nearest(self, range, *p).u)
    }

    fn direct_free_delegation(
        free: Option<PlacedRef<'a, Curve<Vector3>>>,
        origin: f64,
        span: f64,
        period: Option<f64>,
    ) -> Option<(PlacedRef<'a, Curve<Vector3>>, bool)> {
        if origin != 0. {
            return None;
        }
        let c = free?;
        match c.geometry {
            Curve::Line(_) if period.is_none() => Some((c, true)),
            Curve::Circle(_)
                if period.is_some()
                    && period == c.geometry.period()
                    && period.is_some_and(|per| rounding::is_whole_period(0., span, per)) =>
            {
                Some((c, false))
            }
            _ => None,
        }
    }

    /// The parameter of the nearest point to `p`, from the hint where there is one. On a curve
    /// with a period it is in the period nearest the hint, or in `[origin, origin + period)`
    /// without a hint, where `origin` is the pcurve's parameter origin.
    ///
    /// # Errors
    ///
    /// The [`ProjectError`] of projecting onto the free curve, for a free curve or where a curve on
    /// a surface uses its free form.
    pub fn project(&self, p: &Point3, hint: Option<Umm>) -> Result<Umm, ProjectError> {
        match self {
            SpaceCurveRef::Free(c) => c.project(p, hint),
            SpaceCurveRef::OnSurface {
                surface,
                pcurve,
                free,
                ..
            } => {
                let origin = pcurve.origin();
                let span = pcurve.span();
                let period = self.period();
                if let Some((c, clamp)) = Self::direct_free_delegation(*free, origin, span, period)
                {
                    let found = c.project(p, hint)?;
                    return Ok(if clamp {
                        Umm(found.0.clamp(0., span))
                    } else {
                        found
                    });
                }
                if origin == 0.
                    && free.is_none()
                    && matches!(surface.geometry, Surface::Plane(_))
                    && match pcurve.curve() {
                        Curve::Line(_) => period.is_none(),
                        Curve::Circle(_) => {
                            period.is_some_and(|per| rounding::is_whole_period(0., span, per))
                        }
                        _ => false,
                    }
                {
                    let local_3d = surface.isometry.inverse_transform_point(*p);
                    let curve_pt = pcurve
                        .isometry()
                        .inverse_transform_point(Vector2::new(local_3d.x, local_3d.y));
                    if let Ok(found) = pcurve.curve().project(&curve_pt, hint) {
                        return Ok(if period.is_none() {
                            Umm(found.0.clamp(0., span))
                        } else {
                            found
                        });
                    }
                }
                let refine = |seed: f64| -> f64 {
                    let mut u = match period {
                        Some(_) => seed,
                        None => seed.clamp(origin, origin + span),
                    };
                    for _ in 0..PROJECT_STEPS {
                        let (r, t) = (self.point(Umm(u)) - p, self.tangent(Umm(u)));
                        let step = r.dot(t) / t.length_squared();
                        if !step.is_finite() {
                            break;
                        }
                        u = match period {
                            Some(_) => u - step,
                            None => (u - step).clamp(origin, origin + span),
                        };
                        if step.abs() <= PROJECT_STEP * (1. + u.abs()) {
                            break;
                        }
                    }
                    u
                };
                let u = match hint {
                    Some(h) => refine(h.0),
                    None => {
                        if origin == 0.
                            && let Some(c) = free
                            && let Ok(free_u) = c.project(p, None)
                        {
                            let in_span = (0. ..=span).contains(&free_u.0);
                            if period.is_some()
                                || in_span
                                || matches!(c.geometry, Curve::Line(_) | Curve::Circle(_))
                            {
                                let mut best_u = refine(free_u.0);
                                if period.is_none() && !in_span {
                                    let mut best_d = self.point(Umm(best_u)).distance_squared(*p);
                                    for end in [0., span] {
                                        let d = self.point(Umm(end)).distance_squared(*p);
                                        if d < best_d {
                                            best_u = end;
                                            best_d = d;
                                        }
                                    }
                                }
                                best_u
                            } else {
                                let seed_u = refine(self.search_seed(p, origin, span, period).0);
                                let cand = refine(free_u.0);
                                if self.point(Umm(cand)).distance_squared(*p)
                                    < self.point(Umm(seed_u)).distance_squared(*p)
                                {
                                    cand
                                } else {
                                    seed_u
                                }
                            }
                        } else {
                            refine(self.search_seed(p, origin, span, period).0)
                        }
                    }
                };
                Ok(Umm(match (period, hint) {
                    (Some(period), Some(h)) => {
                        h.0 + (u - h.0 + period / 2.).rem_euclid(period) - period / 2.
                    }
                    (Some(period), None) => origin + (u - origin).rem_euclid(period),
                    (None, _) => u,
                }))
            }
        }
    }

    /// [`Self::project_for`], or where the request cannot be met, [`Self::project`], the ordinary
    /// projection.
    pub fn project_for_or(
        &self,
        p: &Point3,
        hint: Option<Umm>,
        request: ProjectionRequest,
    ) -> Result<Umm, ProjectError> {
        match self.project_for(p, hint, request) {
            Err(ProjectError::Unsettled) => self.project(p, hint),
            found => found,
        }
    }

    /// The parameter of the nearest point to `p`, found to the accuracy `request` asks for. On a
    /// curve with a period it is in the period nearest the hint, as [`Self::project`] gives it.
    ///
    /// # Errors
    ///
    /// [`ProjectError::Unsettled`] when the search cannot meet `request`; for a free curve, the
    /// errors of [`Curve::project_for`].
    pub fn project_for(
        &self,
        p: &Point3,
        hint: Option<Umm>,
        request: ProjectionRequest,
    ) -> Result<Umm, ProjectError> {
        let (surface, pcurve, free) = match self {
            Self::Free(c) => return c.project_for(p, hint, request),
            Self::OnSurface {
                surface,
                pcurve,
                free,
                ..
            } => (surface, pcurve, free),
        };
        let origin = pcurve.origin();
        let span = pcurve.span();
        let period = self.period();
        if let Some((c, clamp)) = Self::direct_free_delegation(*free, origin, span, period) {
            let found = c.project_for(p, hint, request)?;
            return Ok(if clamp {
                Umm(found.0.clamp(0., span))
            } else {
                found
            });
        }
        let derivatives = |local: Umm| -> Option<[Point3; 3]> {
            if let Some(c) = free
                && origin == 0.
                && (0. ..=span).contains(&local.0)
            {
                let [point, d, dd] = c.geometry.projection_derivatives(local)?;
                return Some([
                    c.isometry * point,
                    c.isometry.rotation() * d,
                    c.isometry.rotation() * dd,
                ]);
            }
            let [uv, d, dd] = pcurve.curve().projection_derivatives(local)?;
            let placement = pcurve.isometry();
            let jet = surface
                .geometry
                .partial_derivatives::<3>(UVmm(placement * uv))?;
            let (d, dd) = (placement.rotation() * d, placement.rotation() * dd);
            let tangent = jet[1][0] * d.x + jet[0][1] * d.y;
            let second = jet[2][0] * (d.x * d.x)
                + jet[1][1] * (2. * d.x * d.y)
                + jet[0][2] * (d.y * d.y)
                + jet[1][0] * dd.x
                + jet[0][1] * dd.y;
            Some([
                surface.isometry * jet[0][0],
                surface.isometry.rotation() * tangent,
                surface.isometry.rotation() * second,
            ])
        };
        let refine = |seed: Umm| {
            crate::geometry::curve::refine_projection(
                *p,
                Umm(seed.0 - origin),
                period.unwrap_or(span),
                period.is_none(),
                request,
                derivatives,
            )
            .map(|local| Umm(local.0 + origin))
        };
        let u = hint
            .and_then(refine)
            .or_else(|| {
                let mut candidates = vec![self.search_seed(p, origin, span, period)];
                if origin == 0.
                    && let Some(c) = free
                    && let Ok(free_u) = c.project(p, hint)
                {
                    candidates.push(free_u);
                }
                candidates.into_iter().filter_map(refine).min_by(|a, b| {
                    self.point(*a)
                        .distance_squared(*p)
                        .total_cmp(&self.point(*b).distance_squared(*p))
                })
            })
            .ok_or(ProjectError::Unsettled)?;
        let u = match (period, hint) {
            (Some(period), Some(hint)) => u.nearest_period(hint, period),
            (Some(period), None) => Umm(origin + (u.0 - origin).rem_euclid(period)),
            _ => u,
        };
        if origin != 0. {
            let local = Umm(u.0 - origin);
            let bounded = period.is_none();
            if bounded && !(0. ..=span).contains(&local.0) {
                return Err(ProjectError::Unsettled);
            }
            let [point, tangent, second] = derivatives(local).ok_or(ProjectError::Unsettled)?;
            let r = point - *p;
            let slope = r.dot(tangent);
            let size = rounding::size_of([*p, point]);
            let speed = tangent.length();
            let slope_error = rounding::floor(size) * speed;
            let at_boundary = bounded
                && ((local.0 == 0. && slope > slope_error)
                    || (local.0 == span && slope < -slope_error));
            if !at_boundary {
                let full = tangent.length_squared() + r.dot(second);
                let ok = full > 0.
                    && request.curve_ending(
                        slope,
                        speed,
                        full,
                        [size, span.max(u.0.abs())],
                        crate::nurbs::Ending::Minimum,
                    ) == Some(crate::nurbs::Ending::Minimum);
                if !ok {
                    return Err(ProjectError::Unsettled);
                }
            }
        }
        Ok(u)
    }

    /// The parameters of the mesh points over `range` the tolerance needs, as [`Curve::plan`]
    /// gives them. The error is a bound, in millimetres, on how far a chord between neighbouring
    /// points strays from the curve.
    pub fn plan(&self, range: (Umm, Umm), tolerance: &MeshTolerance) -> Toleranced<Vec<f64>> {
        match self {
            SpaceCurveRef::Free(c) => c.geometry.plan(range, tolerance),
            SpaceCurveRef::OnSurface {
                surface, pcurve, ..
            } => {
                let surface = surface.geometry;
                let steps = |(from, to): (Umm, Umm)| {
                    let (lo, hi) = crate::geometry::domain::pcurve_range_box(pcurve, from, to);
                    let [u, v] = surface
                        .spacing_and_speed(UVmm(lo), UVmm(hi), tolerance)
                        .wanted;
                    (hi - lo).length() / u.min(v)
                };
                plan_pieces(&steps, range, steps(range), PLAN_HALVINGS)
                    .0
                    .into_iter()
                    .map(|piece| plan_on_surface(surface, pcurve, piece, tolerance))
                    .fold(Toleranced::exact(Vec::new()), |mut joined, next| {
                        // Each piece after the first starts where the one before it ends.
                        let skip = usize::from(!joined.value.is_empty());
                        joined.value.extend(next.value.into_iter().skip(skip));
                        Toleranced::new(joined.value, joined.error.max(next.error))
                    })
            }
        }
    }
}

/// The pieces of `range` to plan apart, each by the surface's bounds over it alone, and the steps
/// they need together. A range that needs more than [`EXPLORED_STEPS`] is halved, up to `halvings`
/// times, and kept in the pieces its halves are planned in where those need fewer than
/// [`SPLIT_SHARE`] of its steps. `steps` counts the steps a range needs; `whole` is its count for
/// `range`.
fn plan_pieces(
    steps: &impl Fn((Umm, Umm)) -> f64,
    range: (Umm, Umm),
    whole: f64,
    halvings: u32,
) -> (Vec<(Umm, Umm)>, f64) {
    let (from, to) = (range.0.0, range.1.0);
    let middle = from + (to - from) / 2.;
    if halvings == 0
        || whole.is_nan()
        || whole <= EXPLORED_STEPS
        || !(from.min(to) < middle && middle < from.max(to))
    {
        return (vec![range], whole);
    }
    let [(mut low, low_steps), (high, high_steps)] =
        [(range.0, Umm(middle)), (Umm(middle), range.1)]
            .map(|half| plan_pieces(steps, half, steps(half), halvings - 1));
    let split = low_steps + high_steps;
    match split < SPLIT_SHARE * whole {
        true => {
            low.extend(high);
            (low, split)
        }
        false => (vec![range], whole),
    }
}

/// [`SpaceCurveRef::plan`] of the curve `pcurve` draws on `surface`, over `range`, spaced by the
/// surface's bounds over the whole range.
fn plan_on_surface(
    surface: &Surface,
    pcurve: &Pcurve,
    range: (Umm, Umm),
    tolerance: &MeshTolerance,
) -> Toleranced<Vec<f64>> {
    // The pcurve's own plan in the parameters, over the box the pcurve fills there, made finer by
    // the surface's spacing. A chord in the parameters strays in space by at most the surface's
    // speed times as much, so the pcurve's chord tolerance is its share of the tolerance over that
    // speed, and the plan is proven only where the speed is.
    let (lo, hi) = crate::geometry::domain::pcurve_range_box(pcurve, range.0, range.1);
    let (lo, hi) = (UVmm(lo), UVmm(hi));
    let crate::geometry::surface::Spacing {
        steps: spacing,
        speed,
        ..
    } = surface.spacing_and_speed(lo, hi, tolerance);
    let fast = speed.value.max(f64::MIN_POSITIVE);
    let step = spacing.value[0].min(spacing.value[1]);
    // The surface bends away from each chord in the parameters by at most its second derivative
    // along the chord times the chord's length squared over eight.
    let second = surface.second_bounds(lo, hi);
    let [uu, uv, vv] = second.value;
    let bending = uu.max(vv) + uv;
    let origin = pcurve.origin();
    let local_range = (Umm(range.0.0 - origin), Umm(range.1.0 - origin));
    let plan_with = |chord: f64, longest_chord: f64| {
        let step = step.min(longest_chord);
        let local = MeshTolerance {
            chord: chord / fast,
            max_length: match step.is_finite() {
                true => step,
                false => 0.,
            },
            ..*tolerance
        };
        let plan = pcurve.curve().plan(local_range, &local);
        let values = plan
            .value
            .into_iter()
            .map(|u| u + origin)
            .collect::<Vec<_>>();
        let along = golf_spaces::Error::new(
            plan.error.bound() * fast,
            plan.error.is_proven() && speed.error.is_proven(),
        );
        let longest = values
            .windows(2)
            .map(|w| (pcurve.point(Umm(w[1])).0 - pcurve.point(Umm(w[0])).0).length())
            .fold(0., f64::max);
        let bend =
            golf_spaces::Error::new(bending * longest * longest / 8., second.error.is_proven());
        Toleranced::new(values, along + bend + spacing.error)
    };
    // The whole tolerance for the pcurve's chords first; where the bend takes it past the
    // tolerance, a share for the chords and steps short enough to keep the bend within the rest.
    let plan = plan_with(tolerance.chord, f64::INFINITY);
    match tolerance.chord > 0. && plan.error.bound() > tolerance.chord {
        true => {
            let rest = tolerance.chord * (1. - PCURVE_SHARE);
            plan_with(tolerance.chord * PCURVE_SHARE, (8. * rest / bending).sqrt())
        }
        false => plan,
    }
}

impl<'a> From<&'a SpaceCurve> for SpaceCurveRef<'a> {
    fn from(curve: &'a SpaceCurve) -> Self {
        curve.borrowed()
    }
}
impl<'a> From<&'a Arc<SpaceCurve>> for SpaceCurveRef<'a> {
    fn from(curve: &'a Arc<SpaceCurve>) -> Self {
        curve.borrowed()
    }
}
impl<'a> From<&SpaceCurveRef<'a>> for SpaceCurveRef<'a> {
    fn from(curve: &SpaceCurveRef<'a>) -> Self {
        *curve
    }
}

/// Why a direction or axis of a [`SpaceCurve`] cannot be found.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum SpaceCurveError {
    /// Reading the curve's edge from a part failed; see
    /// [`AccessError`](crate::geometry::AccessError).
    #[error(transparent)]
    Access(#[from] crate::geometry::AccessError),
    /// The curve's tangent at the point asked for is zero or not finite.
    #[error("the curve has no tangent there")]
    NoTangent,
    /// A curve classed as a circle has parallel tangents at its start and a third of the way
    /// along, so its axis has no direction.
    #[error("the arc does not turn")]
    NotTurning,
    /// The axis found is not valid: [`GeometryError::ZeroAxis`].
    #[error(transparent)]
    Geometry(#[from] GeometryError),
}

impl SpaceCurveRef<'_> {
    /// The point a `share` of the way from `from` to `to` in the parameter, in the part frame.
    pub fn point_at_share(&self, (from, to): (Umm, Umm), share: f64) -> Point3 {
        self.point(Umm(from.0 + (to.0 - from.0) * share))
    }
    /// The unit tangent a `share` of the way from `from` to `to` in the parameter, in the part
    /// frame.
    ///
    /// # Errors
    ///
    /// [`SpaceCurveError::NoTangent`] when the tangent there cannot be made a unit vector.
    pub fn tangent_at_share(
        &self,
        (from, to): (Umm, Umm),
        share: f64,
    ) -> Result<Vector3, SpaceCurveError> {
        self.tangent(Umm(from.0 + (to.0 - from.0) * share))
            .try_normalize()
            .ok_or(SpaceCurveError::NoTangent)
    }
    /// The signed arc length, in millimetres, from `from` to `to`: exact for lines, circles, polylines, and
    /// constant-speed sinusoids; estimated by adaptive Gauss–Legendre quadrature over knot spans
    /// or smooth intervals between breaks for other curves.
    pub fn length_between(&self, (from, to): (Umm, Umm)) -> f64 {
        if from.0 == to.0 {
            return 0.;
        }
        let sign = (to.0 - from.0).signum();
        let (lo, hi) = (from.0.min(to.0), from.0.max(to.0));
        let free_curve = match self {
            SpaceCurveRef::Free(c) => Some(c.geometry),
            SpaceCurveRef::OnSurface {
                free: Some(c),
                pcurve,
                ..
            } if pcurve.origin() == 0. && lo >= 0. && hi <= pcurve.span() => Some(c.geometry),
            SpaceCurveRef::OnSurface { .. } => None,
        };
        let integrate_general = || -> f64 {
            let mut cuts = vec![lo];
            cuts.extend(crate::geometry::meet::Track::breaks(self, lo, hi));
            cuts.push(hi);
            let speed = |u: f64| self.tangent(Umm(u)).length();
            cuts.windows(2)
                .map(|w| integrate_smooth(w[0], w[1], &speed))
                .sum()
        };
        if let Some(curve) = free_curve {
            let len = match curve {
                Curve::Line(_) | Curve::Circle(_) => hi - lo,
                Curve::Polyline(poly) => {
                    let mut cuts = Vec::with_capacity(poly.corners().len() + 2);
                    cuts.push(lo);
                    cuts.extend(poly.corners().iter().copied().filter(|&c| lo < c && c < hi));
                    cuts.push(hi);
                    cuts.windows(2)
                        .map(|w| (poly.point(Umm(w[1])) - poly.point(Umm(w[0]))).length())
                        .sum()
                }
                Curve::Sinusoid(s) if s.constant_speed().is_some() => {
                    s.constant_speed().map_or(0., |v| v * (hi - lo))
                }
                Curve::Nurbs(n) => nurbs_length_between(n, lo, hi),
                _ => integrate_general(),
            };
            return sign * len;
        }
        if let Some((s, _)) = crate::geometry::meet::Track::sinusoid(self)
            && let Some(speed) = s.constant_speed()
        {
            return sign * speed * (hi - lo);
        }
        sign * integrate_general()
    }
    /// The kind of curve this is over `range`, with its radius for a circle. A curve on a surface
    /// is classified by its shape in space, not its pcurve's kind.
    ///
    /// `angular_tolerance`, in radians, decides whether a pcurve line runs along constant `u` or
    /// `v`; a circle with a radius, in millimetres, at most `minimum_radius` is
    /// [`CurveKind::Other`].
    pub fn shape(
        &self,
        range: (Umm, Umm),
        angular_tolerance: f64,
        minimum_radius: f64,
    ) -> (CurveKind, Option<f64>) {
        let (surface, pcurve) = match self {
            SpaceCurveRef::Free(placed) => return placed.geometry.shape(),
            SpaceCurveRef::OnSurface {
                surface, pcurve, ..
            } => (surface, pcurve),
        };
        if let Surface::Plane(_) = surface.geometry {
            return pcurve.curve().shape();
        }
        let Curve::Line(_) = pcurve.curve() else {
            return (CurveKind::Nurbs, None);
        };
        let along = pcurve.isometry().rotation() * Vector2::X;
        let constant_v = along.y.abs() < angular_tolerance;
        let constant_u = along.x.abs() < angular_tolerance;
        // A line of constant `v` on a surface of revolution is a circle about its axis, the local
        // z axis.
        let about_axis = || {
            let (from, to) = range;
            let p = self.point(Umm((from.0 + to.0) / 2.));
            let local = surface.isometry.inverse_transform_point(p);
            let radius = Vector2::new(local.x, local.y).length();
            match radius > minimum_radius {
                true => (CurveKind::Circle, Some(radius)),
                false => (CurveKind::Other, None),
            }
        };
        match (&surface.geometry, constant_v, constant_u) {
            (
                Surface::Cylinder(_)
                | Surface::Cone(_)
                | Surface::Sphere(_)
                | Surface::Torus(_)
                | Surface::Revolution(_),
                true,
                _,
            ) => about_axis(),
            (Surface::Cylinder(_) | Surface::Cone(_) | Surface::Extrusion(_), _, true) => {
                (CurveKind::Line, None)
            }
            (Surface::Sphere(s), _, true) => (CurveKind::Circle, Some(s.radius())),
            (Surface::Torus(t), _, true) => (CurveKind::Circle, Some(t.minor_radius())),
            (Surface::Revolution(r), _, true) => r.profile().shape(),
            (Surface::Sweep(_), _, true) => match crate::geometry::meet::Track::sinusoid(self) {
                // A frame's path is a circle exactly when its steady part is zero.
                Some((wave, _)) if wave.d() == Vector3::ZERO => {
                    let radius = wave.a().length();
                    match radius > minimum_radius {
                        true => (CurveKind::Circle, Some(radius)),
                        false => (CurveKind::Other, None),
                    }
                }
                Some(_) => (CurveKind::Helix, None),
                None => (CurveKind::Nurbs, None),
            },
            (Surface::Extrusion(e), true, _) => e.section().shape(),
            // Along `u` a profile point follows a circular or conical helix, and along `v` the
            // profile is turned and moved.
            (Surface::Helicoid(_), true, _) => (CurveKind::Helix, None),
            (Surface::Helicoid(h), _, true) => h.profile().curve().shape(),
            (Surface::Helicoid(_), false, false) => (CurveKind::Other, None),
            (
                Surface::Cylinder(_)
                | Surface::Cone(_)
                | Surface::Sphere(_)
                | Surface::Torus(_)
                | Surface::Revolution(_)
                | Surface::Extrusion(_),
                false,
                false,
            ) => (CurveKind::Other, None),
            _ => (CurveKind::Nurbs, None),
        }
    }
    /// The axis of a curve that [`Self::shape`] classes as a circle over `range`, through its
    /// centre and normal to its plane; `None` for other curves.
    ///
    /// # Errors
    ///
    /// - [`SpaceCurveError::NoTangent`] when a tangent used is zero.
    /// - [`SpaceCurveError::NotTurning`] when the tangents give no normal.
    /// - [`SpaceCurveError::Geometry`] when the axis cannot be made.
    pub fn axis(
        &self,
        range: (Umm, Umm),
        angular_tolerance: f64,
        minimum_radius: f64,
    ) -> Result<Option<Axis>, SpaceCurveError> {
        let (CurveKind::Circle, Some(radius)) =
            self.shape(range, angular_tolerance, minimum_radius)
        else {
            return Ok(None);
        };
        let start = self.tangent_at_share(range, 0.)?;
        let normal = start
            .cross(self.tangent_at_share(range, AXIS_SHARE)?)
            .try_normalize_over(rounding::of(1.))
            .ok_or(SpaceCurveError::NotTurning)?;
        let centre = self.point_at_share(range, 0.) + normal.cross(start) * radius;
        Ok(Some(Axis::new(centre, normal)?))
    }
    /// Whether both curves are circles over their ranges, as [`Self::axis`] finds them, whose
    /// axes stay within `tolerance`, in millimetres, of each other between the two centres and
    /// for the larger radius past each. False when either is not a circle.
    ///
    /// # Errors
    ///
    /// The [`SpaceCurveError`] of [`Self::axis`] on either curve.
    pub fn is_coaxial(
        &self,
        range: (Umm, Umm),
        other: &Self,
        other_range: (Umm, Umm),
        tolerance: f64,
        angular_tolerance: f64,
        minimum_radius: f64,
    ) -> Result<bool, SpaceCurveError> {
        let circle = |curve: &Self, range| -> Result<Option<(Axis, f64)>, SpaceCurveError> {
            Ok(
                match (
                    curve.axis(range, angular_tolerance, minimum_radius)?,
                    curve.shape(range, angular_tolerance, minimum_radius).1,
                ) {
                    (Some(axis), Some(radius)) => Some((axis, radius)),
                    _ => None,
                },
            )
        };
        let (Some((a, ra)), Some((b, rb))) = (circle(self, range)?, circle(other, other_range)?)
        else {
            return Ok(false);
        };
        let span = |axis: &Axis| {
            let [s, t] = [a.origin(), b.origin()].map(|c| axis.position_of(c));
            (s.min(t) - ra.max(rb), s.max(t) + ra.max(rb))
        };
        Ok(a.furthest_from(&b, span(&a))
            .max(b.furthest_from(&a, span(&b)))
            <= tolerance)
    }
}

/// A third of an arc avoids the parallel start/middle tangents of a full circle.
const AXIS_SHARE: f64 = 1. / 3.;

impl crate::geometry::SpaceCurveRef<'_> {
    /// The axis through a circle's centre that it turns anticlockwise about; `None` for other
    /// curves.
    pub fn turned_about(&self) -> Option<Axis> {
        let (curve, isometry) = self.as_free()?;
        let Curve::Circle(circle) = curve.as_ref() else {
            return None;
        };
        let axis = match circle.arc() < 0. {
            true => Axis::new(Point3::ZERO, -Vector3::Z).ok()?,
            false => Axis::Z,
        };
        Some(axis.moved(isometry))
    }
}

impl SpaceCurve {
    /// The axis through a circle's centre that it turns anticlockwise about; `None` for other
    /// curves. See [`SpaceCurveRef::turned_about`].
    pub fn turned_about(&self) -> Option<Axis> {
        self.borrowed().turned_about()
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::FRAC_PI_2;
    use std::f64::consts::PI;
    use std::sync::Arc;

    use golf_spaces::Isometry3;
    use golf_spaces::Rotation3;

    use super::*;
    use crate::geometry::Circle;
    use crate::geometry::Cylinder;
    use crate::geometry::Line;
    use crate::geometry::Pcurve;
    use crate::geometry::Placed;
    use crate::geometry::SpaceCurve;

    /// Rounding allowance for circular quadrature and transformed unit vectors.
    const ROUNDING: f64 = 1e-12;

    #[test]
    fn a_requested_surface_curve_foot_uses_the_placed_curve() {
        let pose = Isometry3::translation(4., -3., 2.);
        let support = Arc::new(Placed::new(
            Surface::Cylinder(Cylinder::new(2.).expect("positive radius")),
            golf_spaces::Rigid::new(pose).expect("valid test placement"),
        ));
        let curve = SpaceCurve::on_surface(
            support,
            Pcurve::new(
                Curve::Line(Line::new(4.).expect("positive span")),
                golf_spaces::Rigid::IDENTITY,
            ),
        )
        .expect("one level of nesting");
        let expected = curve.point(Umm(1.));
        let radial = expected - pose.translation;
        for query in [expected, expected + 10. * radial] {
            let need = 1e-8;
            let u = curve
                .project_for(&query, Some(Umm(1.2)), ProjectionRequest::Foot(need))
                .expect("well-conditioned foot");
            assert!(curve.point(u).distance(expected) <= need);
        }
    }

    #[test]
    fn an_axis_requires_a_resolvable_turn() {
        let owner = SpaceCurve::free(
            Curve::Circle(Circle::full(1.).expect("positive radius")),
            golf_spaces::Rigid::IDENTITY,
        );
        let curve = owner.borrowed();
        let axis = |turn| curve.axis((Umm(0.), Umm(turn / AXIS_SHARE)), 0., 0.);
        assert_eq!(axis(0.5 * ROUNDING), Err(SpaceCurveError::NotTurning));
        assert!(axis(2. * ROUNDING).expect("distinct tangents").is_some());
    }

    #[test]
    fn bounded_circle_queries_preserve_arc_length_frame_and_coaxial_policy() {
        let pose = Isometry3::from_parts(
            Point3::new(3., 4., 5.),
            Rotation3::from_rotation_y(FRAC_PI_2),
        );
        let owner = SpaceCurve::free(
            Curve::Circle(Circle::full(2.).expect("the radius is positive")),
            golf_spaces::Rigid::new(pose).expect("finite placement"),
        );
        let curve = owner.borrowed();
        let range = (Umm(0.), Umm(owner.span() / 2.));
        assert!((curve.length_between(range) - 2. * PI).abs() <= ROUNDING);
        assert!((curve.point_at_share(range, 0.5) - Point3::new(3., 6., 5.)).length() <= ROUNDING);
        assert!(
            (curve
                .tangent_at_share(range, 0.)
                .expect("the arc has a tangent")
                - Vector3::Y)
                .length()
                <= ROUNDING
        );
        assert_eq!(
            curve.shape(range, 1e-9, 1e-6),
            (CurveKind::Circle, Some(2.))
        );
        let axis = curve
            .axis(range, 1e-9, 1e-6)
            .expect("the arc turns")
            .expect("a circle has an axis");
        assert!((axis.origin() - Point3::new(3., 4., 5.)).length() <= ROUNDING);
        assert!((axis.direction() - Vector3::X).length() <= ROUNDING);
        let axial = curve
            .moved(
                golf_spaces::Rigid::new(Isometry3::translation(1., 0., 0.))
                    .expect("finite translation"),
            )
            .expect("finite move");
        let lateral = curve
            .moved(
                golf_spaces::Rigid::new(Isometry3::translation(0., 0., 1.))
                    .expect("finite translation"),
            )
            .expect("finite move");
        assert_eq!(
            curve.is_coaxial(range, &axial, range, ROUNDING, 1e-9, 1e-6),
            Ok(true)
        );
        assert_eq!(
            curve.is_coaxial(range, &lateral, range, ROUNDING, 1e-9, 1e-6),
            Ok(false)
        );
        assert_eq!(
            curve.axis((Umm(0.), Umm(0.)), 1e-9, 1e-6),
            Err(SpaceCurveError::NotTurning)
        );
    }

    #[test]
    fn supported_curve_classification_keeps_iso_parameter_and_radius_threshold_policy() {
        let support = Arc::new(Placed::new(
            Surface::Cylinder(Cylinder::new(3.).expect("the radius is positive")),
            golf_spaces::Rigid::new(Isometry3::translation(1., 2., 3.)).expect("finite placement"),
        ));
        let owner = SpaceCurve::on_surface(
            support,
            Pcurve::new(
                Curve::Line(Line::new(4.).expect("the span is positive")),
                golf_spaces::Rigid::IDENTITY,
            ),
        )
        .expect("the supported curve is shallow");
        let curve = owner.borrowed();
        let range = (Umm(0.), Umm(4.));
        let (kind, radius) = curve.shape(range, 1e-9, 1e-6);
        assert_eq!(kind, CurveKind::Circle);
        assert!((radius.expect("a circular section has a radius") - 3.).abs() <= ROUNDING);
        assert_eq!(curve.shape(range, 1e-9, 4.), (CurveKind::Other, None));
    }

    #[test]
    fn shifted_on_surface_literal_is_consistent_across_eval_projection_and_analytic_meet() {
        const ORIGIN: f64 = 2.;
        const SPAN: f64 = 3.;
        let support = Arc::new(Placed::new(
            Surface::Plane(crate::geometry::Plane),
            golf_spaces::Rigid::IDENTITY,
        ));
        let shifted_pcurve = Arc::new(
            Pcurve::at_origin(
                Curve::Line(Line::new(SPAN).expect("positive span")),
                golf_spaces::Rigid::IDENTITY,
                ORIGIN,
            )
            .expect("valid shifted pcurve"),
        );
        let bogus_free = Arc::new(Placed::new(
            Curve::Line(Line::new(SPAN).expect("positive span")),
            golf_spaces::Rigid::new(Isometry3::translation(0., 10., 0.)).expect("rigid"),
        ));
        for free in [None, Some(bogus_free)] {
            let curve = SpaceCurve::OnSurface {
                surface: support.clone(),
                pcurve: shifted_pcurve.clone(),
                depth: 1,
                free,
            };
            assert!(curve.as_free().is_none());
            assert!((curve.point(Umm(ORIGIN)) - Point3::ZERO).length() <= ROUNDING);
            assert!(
                (curve.point(Umm(ORIGIN + 1.5)) - Point3::new(1.5, 0., 0.)).length() <= ROUNDING
            );
            assert!((curve.tangent(Umm(ORIGIN + 1.)) - Vector3::X).length() <= ROUNDING);
            let target = Point3::new(1.25, 0.5, 0.);
            let expected_u = ORIGIN + 1.25;
            let projected = curve.project(&target, None).expect("project");
            assert!((projected.0 - expected_u).abs() <= ROUNDING);
            let refined = curve
                .project_for(&target, None, ProjectionRequest::Foot(ROUNDING))
                .expect("project_for");
            assert!((refined.0 - expected_u).abs() <= ROUNDING);
            let nearest = crate::geometry::meet::nearest(&curve, (ORIGIN, ORIGIN + SPAN), target);
            assert!((nearest.u - expected_u).abs() <= ROUNDING);
            assert!((nearest.point - Point3::new(1.25, 0., 0.)).length() <= ROUNDING);
        }

        // At huge origin 2^40, rounding after adding origin loses 2^-14 precision, so a 1e-8 foot
        // request must report `Unsettled` instead of claiming false accuracy.
        const HUGE_ORIGIN: f64 = (1u64 << 40) as f64;
        const FOOT_NEED: f64 = 1e-8;
        let huge_pcurve = Arc::new(
            Pcurve::at_origin(
                Curve::Line(Line::new(4.).expect("positive span")),
                golf_spaces::Rigid::IDENTITY,
                HUGE_ORIGIN,
            )
            .expect("valid shifted pcurve"),
        );
        let huge_curve = SpaceCurve::OnSurface {
            surface: support.clone(),
            pcurve: huge_pcurve,
            depth: 1,
            free: None,
        };
        let offset_target = Point3::new(1. + 2_f64.powi(-14), 0., 0.);
        assert_eq!(
            huge_curve.project_for(&offset_target, None, ProjectionRequest::Foot(FOOT_NEED)),
            Err(ProjectError::Unsettled)
        );
        // Upper endpoint whose `origin + span` rounds past `span` must not skip the check either.
        let non_rep_span = 1. + 3. * 2_f64.powi(-14);
        let endpoint_pcurve = Arc::new(
            Pcurve::at_origin(
                Curve::Line(Line::new(non_rep_span).expect("positive span")),
                golf_spaces::Rigid::IDENTITY,
                HUGE_ORIGIN,
            )
            .expect("valid shifted pcurve"),
        );
        let endpoint_curve = SpaceCurve::OnSurface {
            surface: support,
            pcurve: endpoint_pcurve,
            depth: 1,
            free: None,
        };
        assert_eq!(
            endpoint_curve.project_for(
                &Point3::new(2., 0., 0.),
                None,
                ProjectionRequest::Foot(FOOT_NEED),
            ),
            Err(ProjectError::Unsettled)
        );
        // Query placed right on the rounded-up endpoint must also be rejected because the rounded
        // local parameter lies outside `[0, span]`.
        assert_eq!(
            endpoint_curve.project_for(
                &Point3::new(1. + 2_f64.powi(-12), 0., 0.),
                None,
                ProjectionRequest::Foot(FOOT_NEED),
            ),
            Err(ProjectError::Unsettled)
        );
    }

    #[test]
    fn raised_subarc_and_sinusoid_free_curves_stay_clamped_to_pcurve_span() {
        use core::f64::consts::FRAC_1_SQRT_2;
        use core::f64::consts::SQRT_2;

        const TOL: f64 = 1e-10;
        let cyl = Arc::new(Placed::new(
            Surface::Cylinder(Cylinder::new(1.).expect("unit cylinder")),
            golf_spaces::Rigid::IDENTITY,
        ));
        // 1. Constant-v Line pcurve on a unit Cylinder whose raised curve is a quarter-circle
        // subarc (`pcurve.period() == None`, `free: Some(Circle)`): queries past the arc end and
        // out-of-range hints must clamp to `[0, span]`.
        let subarc = Circle::new(1., FRAC_PI_2).expect("quarter circle");
        let subarc_span = subarc.span();
        let (arc_line, arc_iso) = Line::between(
            &golf_spaces::Point2::ZERO,
            &golf_spaces::Point2::new(FRAC_PI_2, 0.),
        )
        .expect("quarter-circle pcurve");
        let line_pcurve = Arc::new(Pcurve::new(
            Curve::Line(arc_line),
            golf_spaces::Rigid::new(arc_iso).expect("rigid"),
        ));
        let free_subarc = Arc::new(Placed::new(
            Curve::Circle(subarc),
            golf_spaces::Rigid::IDENTITY,
        ));
        let raised_subarc = SpaceCurve::OnSurface {
            surface: Arc::clone(&cyl),
            pcurve: line_pcurve,
            depth: 1,
            free: Some(free_subarc),
        };
        assert!(
            (raised_subarc.point(Umm(0.5)) - subarc.point::<Point3>(Umm(0.5))).length() <= TOL,
            "pcurve and cached subarc must agree"
        );
        let query_past = Point3::new(-0.5, 1.0, 0.);
        let u_unhinted = raised_subarc.project(&query_past, None).expect("project");
        assert!(
            (u_unhinted.0 - subarc_span).abs() <= TOL,
            "expected clamped end {subarc_span}, got {u_unhinted:?}"
        );
        let u_hinted = raised_subarc
            .project(&query_past, Some(Umm(subarc_span + 1.0)))
            .expect("project hinted");
        assert!(
            (u_hinted.0 - subarc_span).abs() <= TOL,
            "expected clamped end {subarc_span}, got {u_hinted:?}"
        );
        let u_for = raised_subarc
            .project_for(&query_past, None, ProjectionRequest::Foot(1e-8))
            .expect("project_for");
        assert!((u_for.0 - subarc_span).abs() <= TOL);

        // 2. Slanted Line pcurve on a unit Cylinder whose raised curve is the exact helix Sinusoid.
        let (slanted_line, slanted_iso) = Line::between(
            &golf_spaces::Point2::ZERO,
            &golf_spaces::Point2::new(1., 1.),
        )
        .expect("slanted line");
        let helix_pcurve = Arc::new(Pcurve::new(
            Curve::Line(slanted_line),
            golf_spaces::Rigid::new(slanted_iso).expect("rigid"),
        ));
        let helix = crate::geometry::Sinusoid::new(
            Vector3::new(0., 0., FRAC_1_SQRT_2),
            Vector3::X,
            Vector3::Y,
            FRAC_1_SQRT_2,
            SQRT_2,
        )
        .expect("valid helix");
        let raised_helix = SpaceCurve::OnSurface {
            surface: cyl,
            pcurve: helix_pcurve,
            depth: 1,
            free: Some(Arc::new(Placed::new(
                Curve::Sinusoid(helix),
                golf_spaces::Rigid::IDENTITY,
            ))),
        };
        assert!(
            (raised_helix.point(Umm(0.5)) - helix.point(Umm(0.5))).length() <= TOL,
            "pcurve and cached helix must agree"
        );
        let beyond = Point3::new(0., 1., 5.0);
        let h_u = raised_helix.project(&beyond, None).expect("project helix");
        assert!(
            (h_u.0 - SQRT_2).abs() <= TOL,
            "expected clamped {SQRT_2}, got {h_u:?}"
        );
        let h_for = raised_helix
            .project_for(&beyond, None, ProjectionRequest::Foot(1e-8))
            .expect("project_for helix");
        assert!((h_for.0 - SQRT_2).abs() <= TOL);
    }

    #[test]
    fn length_between_handles_nurbs_laps_reversals_shifted_origins_and_polylines() {
        use core::f64::consts::SQRT_2;
        use core::f64::consts::TAU;

        const LEN_TOL: f64 = 1e-9;

        // 1. Reversed range negates forward length on a Circle.
        let circle = SpaceCurve::free(
            Curve::Circle(Circle::full(2.).expect("circle")),
            golf_spaces::Rigid::IDENTITY,
        );
        let fwd = circle.borrowed().length_between((Umm(0.5), Umm(3.0)));
        let rev = circle.borrowed().length_between((Umm(3.0), Umm(0.5)));
        assert!((fwd - 2.5).abs() <= LEN_TOL);
        assert!((rev + 2.5).abs() <= LEN_TOL);
        assert_eq!(circle.borrowed().length_between((Umm(1.2), Umm(1.2))), 0.);

        // 2. Closed periodic degree-1 square NURBS: exact perimeter 4 * sqrt(2) checked against
        // closed form across full lap, shifted lap, seam-straddling interval, and reversed range.
        let closed_knots =
            crate::nurbs::KnotVector::new(vec![-1., 0., 1., 2., 3., 4., 5.], 1, true)
                .expect("closed linear knots");
        let square_pts = vec![
            Point3::new(1., 0., 0.),
            Point3::new(0., 1., 0.),
            Point3::new(-1., 0., 0.),
            Point3::new(0., -1., 0.),
            Point3::new(1., 0., 0.),
        ];
        let closed = SpaceCurve::free(
            Curve::Nurbs(
                crate::geometry::NurbsCurve::new(
                    crate::nurbs::Spline::new(closed_knots, square_pts, None)
                        .expect("closed nurbs"),
                )
                .expect("valid nurbs"),
            ),
            golf_spaces::Rigid::IDENTITY,
        );
        let period = closed.period().expect("closed nurbs period");
        let expected_whole = 4. * SQRT_2;
        let whole = closed.borrowed().length_between((Umm(0.), Umm(period)));
        assert!(
            (whole - expected_whole).abs() <= LEN_TOL,
            "{whole} vs {expected_whole}"
        );
        let shifted = closed
            .borrowed()
            .length_between((Umm(period + 0.5), Umm(2. * period + 0.5)));
        assert!(
            (shifted - expected_whole).abs() <= LEN_TOL,
            "{shifted} vs {expected_whole}"
        );
        let seam_a = closed
            .borrowed()
            .length_between((Umm(period - 0.5), Umm(period + 0.5)));
        assert!((seam_a - SQRT_2).abs() <= LEN_TOL, "{seam_a} vs {SQRT_2}");
        assert!(
            (closed
                .borrowed()
                .length_between((Umm(period + 0.5), Umm(period - 0.5)))
                + SQRT_2)
                .abs()
                <= LEN_TOL
        );

        // Smooth rational NURBS circle of radius 2: exact closed-form circumference `2 * TAU`.
        let w = core::f64::consts::FRAC_1_SQRT_2;
        let r = 2.0;
        let circle_nurbs = SpaceCurve::free(
            Curve::Nurbs(
                crate::geometry::NurbsCurve::new(
                    crate::nurbs::Spline::new(
                        crate::nurbs::KnotVector::new(
                            vec![0., 0., 0., 1., 1., 2., 2., 3., 3., 4., 4., 4.],
                            2,
                            false,
                        )
                        .expect("circle knots"),
                        vec![
                            Point3::new(r, 0., 0.),
                            Point3::new(r, r, 0.),
                            Point3::new(0., r, 0.),
                            Point3::new(-r, r, 0.),
                            Point3::new(-r, 0., 0.),
                            Point3::new(-r, -r, 0.),
                            Point3::new(0., -r, 0.),
                            Point3::new(r, -r, 0.),
                            Point3::new(r, 0., 0.),
                        ],
                        Some(vec![1., w, 1., w, 1., w, 1., w, 1.]),
                    )
                    .expect("rational circle"),
                )
                .expect("valid rational circle"),
            ),
            golf_spaces::Rigid::IDENTITY,
        );
        let circ_len = circle_nurbs.borrowed().length_between((Umm(0.), Umm(4.)));
        assert!(
            (circ_len - TAU * r).abs() <= LEN_TOL,
            "rational circle length {circ_len} vs {}",
            TAU * r
        );

        // 3. OnSurface with nonzero origin.
        let cyl = Arc::new(Placed::new(
            Surface::Cylinder(Cylinder::new(2.).expect("cyl")),
            golf_spaces::Rigid::IDENTITY,
        ));
        let shifted_pc = Arc::new(
            Pcurve::at_origin(
                Curve::Line(Line::new(3.).expect("line")),
                golf_spaces::Rigid::IDENTITY,
                10.,
            )
            .expect("shifted pcurve"),
        );
        let on_cyl = SpaceCurve::OnSurface {
            surface: cyl,
            pcurve: shifted_pc,
            depth: 1,
            free: None,
        };
        let on_fwd = on_cyl.borrowed().length_between((Umm(10.), Umm(12.5)));
        let on_rev = on_cyl.borrowed().length_between((Umm(12.5), Umm(10.)));
        assert!((on_fwd - 2.5).abs() <= LEN_TOL);
        assert!((on_rev + 2.5).abs() <= LEN_TOL);

        // 4. Polyline including linear extrapolation outside [0, span].
        let poly = SpaceCurve::free(
            Curve::Polyline(
                crate::geometry::Polyline::new(vec![
                    Point3::new(0., 0., 0.),
                    Point3::new(3., 0., 0.),
                    Point3::new(3., 4., 0.),
                ])
                .expect("valid polyline"),
            ),
            golf_spaces::Rigid::IDENTITY,
        );
        assert!((poly.borrowed().length_between((Umm(0.), Umm(7.))) - 7.).abs() <= LEN_TOL);
        assert!((poly.borrowed().length_between((Umm(-2.), Umm(9.))) - 11.).abs() <= LEN_TOL);
        assert!((poly.borrowed().length_between((Umm(9.), Umm(-2.))) + 11.).abs() <= LEN_TOL);
    }
}
