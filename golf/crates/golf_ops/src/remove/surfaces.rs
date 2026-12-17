/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Neighbour surface preparation, extension, and opening search boxes.

use std::collections::BTreeMap;

use golf_bvh::Aabb;
use golf_core::geometry::Curve;
use golf_core::geometry::Extrusion;
use golf_core::geometry::GeometryError;
use golf_core::geometry::NurbsCurve;
use golf_core::geometry::NurbsSurface;
use golf_core::geometry::Placed;
use golf_core::geometry::Surface;
use golf_core::nurbs::Spline;
use golf_core::part::FaceKey;
use golf_core::part::Part;
use golf_spaces::Point2;
use golf_spaces::Vector2;
use golf_spaces::Vector3;

use super::RemoveReason;
use crate::OpError;

/// Multiplier applied to an opening's raw bounding box diagonal when growing the search box.
/// A design value, not rounding.
pub(super) const SEARCH_BOX_FACTOR: f64 = 1.0;

/// Multiplier applied to the search box diagonal to set the target spatial reach for extending
/// bounded NURBS surfaces and extrusions. Kept separate from [`SEARCH_BOX_FACTOR`]. A design
/// value, not rounding.
pub(super) const NURBS_MARGIN_FACTOR: f64 = 1.0;

/// Maximum span count tried when extending a NURBS extrusion section in pieces to keep weights
/// positive. Matches `NurbsSurface::extended_smoothly`.
const MOST_EXTENSION_PIECES: usize = 64;

/// A neighbour face's surface prepared for intersection and closure planning.
#[derive(Clone, Debug)]
pub(super) struct PreparedSurface {
    pub surface: Placed<Surface>,
    /// Parameter shift `[du, dv]` from the original surface to `surface`: old `uv` moves to
    /// `uv + shift`.
    pub shift: [f64; 2],
    /// Whether `surface` is a newly extended replacement for the face's stored surface.
    pub replaced: bool,
    pub same_sense: bool,
    pub tolerance: f64,
}

/// Prepared surfaces for every neighbour face in the body's openings.
///
/// Surfaces start un-extended; bounded non-analytic surfaces are extended lazily per neighbour
/// only when a walk or whole-loop intersection needs them beyond their present face.
#[derive(Clone, Debug, Default)]
pub(super) struct NeighbourSurfaces {
    base: BTreeMap<FaceKey, PreparedSurface>,
    reaches: BTreeMap<FaceKey, f64>,
    param_boxes: BTreeMap<FaceKey, [Point2; 2]>,
    extended: BTreeMap<FaceKey, PreparedSurface>,
}

impl NeighbourSurfaces {
    /// Reads each neighbour's un-extended surface and parameter box without extending any surface.
    pub fn new(part: &Part, reaches: BTreeMap<FaceKey, f64>) -> Result<Self, OpError> {
        let mut base = BTreeMap::new();
        let mut param_boxes = BTreeMap::new();
        for &face_key in reaches.keys() {
            let face = part.face(face_key)?;
            let tolerance = face.record().tolerance();
            let same_sense = face.record().same_sense();
            let (placed, param_box) = match face.parametric_geometry_local() {
                Some(geometry) => (
                    geometry.surface.retained(),
                    crate::surfaces::parameter_box(&geometry.domain),
                ),
                None => (face.surface_local().retained(), None),
            };
            if let Some(pbox) = param_box {
                param_boxes.insert(face_key, pbox);
            }
            base.insert(
                face_key,
                PreparedSurface {
                    surface: placed,
                    shift: [0., 0.],
                    replaced: false,
                    same_sense,
                    tolerance,
                },
            );
        }
        Ok(Self {
            base,
            reaches,
            param_boxes,
            extended: BTreeMap::new(),
        })
    }

    /// Returns the active surface for `face`: its extended surface if extension was requested,
    /// otherwise its untouched original surface.
    pub fn get(&self, face: FaceKey) -> Option<&PreparedSurface> {
        self.extended.get(&face).or_else(|| self.base.get(&face))
    }

    /// Returns the untouched original surface for `face`.
    pub fn base(&self, face: FaceKey) -> Option<&PreparedSurface> {
        self.base.get(&face)
    }

    /// Whether `face` has already been extended into the active surface cache.
    pub fn is_extended(&self, face: FaceKey) -> bool {
        self.extended.contains_key(&face)
    }

    /// Tries extending `face` for a read-only coincidence probe without recording a replacement.
    pub fn try_extended_surface(&self, face: FaceKey) -> Option<Placed<Surface>> {
        if let Some(ext) = self.extended.get(&face) {
            return Some(ext.surface.clone());
        }
        let base = self.base.get(&face)?;
        let param_box = self.param_boxes.get(&face).copied()?;
        let reach = NURBS_MARGIN_FACTOR * self.reaches.get(&face).copied()?;
        let (surface, _, replaced) = extend_surface(&base.surface, param_box, reach).ok()?;
        replaced.then_some(surface)
    }

    /// Lazily extends `face`'s surface by its recorded search reach, caching the result.
    pub fn ensure_extended(&mut self, face: FaceKey) -> Result<&PreparedSurface, OpError> {
        if !self.extended.contains_key(&face) {
            let base = self.base.get(&face).ok_or_else(|| OpError::RemoveFailed {
                reason: RemoveReason::NotExtended,
                faces: vec![face],
            })?;
            let param_box =
                self.param_boxes
                    .get(&face)
                    .copied()
                    .ok_or_else(|| OpError::RemoveFailed {
                        reason: RemoveReason::NotExtended,
                        faces: vec![face],
                    })?;
            let reach = NURBS_MARGIN_FACTOR
                * self
                    .reaches
                    .get(&face)
                    .copied()
                    .ok_or_else(|| OpError::RemoveFailed {
                        reason: RemoveReason::NotExtended,
                        faces: vec![face],
                    })?;
            let (surface, shift, replaced) = extend_surface(&base.surface, param_box, reach)
                .map_err(|_| OpError::RemoveFailed {
                    reason: RemoveReason::NotExtended,
                    faces: vec![face],
                })?;
            self.extended.insert(
                face,
                PreparedSurface {
                    surface,
                    shift,
                    replaced,
                    same_sense: base.same_sense,
                    tolerance: base.tolerance,
                },
            );
        }
        self.extended
            .get(&face)
            .ok_or_else(|| OpError::RemoveFailed {
                reason: RemoveReason::NotExtended,
                faces: vec![face],
            })
    }
}

/// Why [`extend_surface`] refused to prepare a surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SurfaceExtendError {
    /// Surface kind or profile is not supported for extension.
    UnsupportedKind,
    /// Parameter speed is zero or polynomial extension failed (such as non-positive weights).
    ExtendFailed,
}

/// Whether `surface` is handled in closed form as an analytic surface (requiring no extension).
pub(super) fn is_analytic(surface: &Surface) -> bool {
    match surface {
        Surface::Plane(_)
        | Surface::Cylinder(_)
        | Surface::Cone(_)
        | Surface::Sphere(_)
        | Surface::Torus(_) => true,
        Surface::Revolution(r) => matches!(r.profile(), Curve::Line(_) | Curve::Circle(_)),
        Surface::Extrusion(e) => matches!(e.section(), Curve::Line(_) | Curve::Circle(_)),
        Surface::Loft(_)
        | Surface::Sweep(_)
        | Surface::Helicoid(_)
        | Surface::Offset(_)
        | Surface::Mesh(_)
        | Surface::Nurbs(_) => false,
    }
}

/// Grows an opening's raw bounding box by [`SEARCH_BOX_FACTOR`] times its diagonal.
pub(super) fn search_box_from(raw: &Aabb<Vector3>) -> Aabb<Vector3> {
    let diagonal = (raw.max - raw.min).length();
    raw.grown(SEARCH_BOX_FACTOR * diagonal)
}

/// Prepares `surface` for intersection over `reach` millimetres beyond `param_box`.
/// Returns `(prepared_surface, [du, dv], replaced)`.
pub(super) fn extend_surface(
    surface: &Placed<Surface>,
    param_box: [Point2; 2],
    reach: f64,
) -> Result<(Placed<Surface>, [f64; 2], bool), SurfaceExtendError> {
    match surface.as_geometry() {
        Surface::Plane(_)
        | Surface::Cylinder(_)
        | Surface::Cone(_)
        | Surface::Sphere(_)
        | Surface::Torus(_) => Ok((surface.clone(), [0., 0.], false)),
        Surface::Revolution(r) => match r.profile() {
            Curve::Line(_) | Curve::Circle(_) => Ok((surface.clone(), [0., 0.], false)),
            _ => Err(SurfaceExtendError::UnsupportedKind),
        },
        Surface::Extrusion(e) => match e.section() {
            Curve::Line(_) | Curve::Circle(_) => Ok((surface.clone(), [0., 0.], false)),
            Curve::Nurbs(section) => extend_nurbs_extrusion(surface, e, section, param_box, reach),
            _ => Err(SurfaceExtendError::UnsupportedKind),
        },
        Surface::Nurbs(n) => extend_nurbs_surface(surface, n, param_box, reach),
        Surface::Loft(_)
        | Surface::Sweep(_)
        | Surface::Helicoid(_)
        | Surface::Offset(_)
        | Surface::Mesh(_) => Err(SurfaceExtendError::UnsupportedKind),
    }
}

fn extend_nurbs_surface(
    surface: &Placed<Surface>,
    nurbs: &NurbsSurface,
    [lo, hi]: [Point2; 2],
    reach: f64,
) -> Result<(Placed<Surface>, [f64; 2], bool), SurfaceExtendError> {
    let spline = nurbs.spline();
    let closed = [spline.u_knots().is_closed(), spline.v_knots().is_closed()];
    if closed == [true, true] || reach <= 0. {
        return Ok((surface.clone(), [0., 0.], false));
    }
    let slowest = crate::surfaces::slowest_speeds(surface, lo, hi);
    let mut margins = [(0., 0.); 2];
    for axis in 0..2 {
        if closed[axis] {
            continue;
        }
        let speed = slowest[axis];
        if !speed.is_finite() || speed <= 0. {
            return Err(SurfaceExtendError::ExtendFailed);
        }
        let step = reach / speed;
        if !step.is_finite() {
            return Err(SurfaceExtendError::ExtendFailed);
        }
        margins[axis] = (step, step);
    }
    let extended = spline
        .extended_smoothly(margins[0], margins[1])
        .map_err(|_| SurfaceExtendError::ExtendFailed)?;
    Ok((
        Placed::new(
            Surface::Nurbs(NurbsSurface::new(extended)),
            surface.isometry,
        ),
        [0., 0.],
        true,
    ))
}

fn extend_nurbs_extrusion(
    surface: &Placed<Surface>,
    extrusion: &Extrusion,
    section: &NurbsCurve<Vector2>,
    [lo, hi]: [Point2; 2],
    reach: f64,
) -> Result<(Placed<Surface>, [f64; 2], bool), SurfaceExtendError> {
    let spline = section.spline();
    if spline.knots().is_closed() || reach <= 0. {
        return Ok((surface.clone(), [0., 0.], false));
    }
    let slowest = crate::surfaces::slowest_speeds(surface, lo, hi);
    let speed = slowest[0];
    if !speed.is_finite() || speed <= 0. {
        return Err(SurfaceExtendError::ExtendFailed);
    }
    let step = reach / speed;
    if !step.is_finite() {
        return Err(SurfaceExtendError::ExtendFailed);
    }
    let old_min = spline.domain().0;
    let longer = extend_spline_in_pieces(spline, step, step)
        .map_err(|_| SurfaceExtendError::ExtendFailed)?;
    let new_min = longer.domain().0;
    let shift_u = old_min - new_min;
    let new_curve = NurbsCurve::new(longer).map_err(|_| SurfaceExtendError::ExtendFailed)?;
    let new_extrusion = Extrusion::from_placed(Curve::Nurbs(new_curve), extrusion.placed())
        .map_err(|_| SurfaceExtendError::ExtendFailed)?;
    Ok((
        Placed::new(
            Surface::Extrusion(Box::new(new_extrusion)),
            surface.isometry,
        ),
        [shift_u, 0.],
        true,
    ))
}

/// Extends `spline` by `before` and `after` using the fewest power-of-two pieces up to
/// [`MOST_EXTENSION_PIECES`] that keep every weight positive.
pub(super) fn extend_spline_in_pieces<V: golf_spaces::Coords>(
    spline: &Spline<V>,
    before: f64,
    after: f64,
) -> Result<Spline<V>, GeometryError> {
    let mut pieces = 1;
    loop {
        match spline.extended_in_pieces(before, after, pieces) {
            Ok(extended) => return Ok(extended),
            Err(GeometryError::Weight { .. }) if pieces < MOST_EXTENSION_PIECES => pieces *= 2,
            Err(err) => return Err(err),
        }
    }
}

#[cfg(test)]
mod tests {
    use core::f64::consts::PI;

    use golf_core::geometry::Circle;
    use golf_core::geometry::Cylinder;
    use golf_core::geometry::Ellipse;
    use golf_core::geometry::Helicoid;
    use golf_core::geometry::Line;
    use golf_core::geometry::Pcurve;
    use golf_core::geometry::Plane;
    use golf_core::geometry::Revolution;
    use golf_core::geometry::UVmm;
    use golf_core::nurbs::KnotVector;
    use golf_core::nurbs::SplineSurface;
    use golf_spaces::Isometry2;
    use golf_spaces::Point3;
    use golf_spaces::Rigid;

    use super::*;

    /// Maximum rounding error when comparing a point evaluated on an extended NURBS surface
    /// against the original surface over its original domain.
    const EXTEND_ROUNDING: f64 = 1e-12;

    fn sample_nurbs_patch() -> Placed<Surface> {
        let knots = KnotVector::new(vec![0., 0., 0., 1., 1., 1.], 2, false)
            .expect("quadratic clamped knots are valid");
        let pts = (0..3)
            .flat_map(|i| {
                (0..3).map(move |j| {
                    let x = i as f64 * 5.;
                    let y = j as f64 * 5.;
                    let z = 0.2 * (x - 5.) * (x - 5.) * 0.04 + 0.1 * y;
                    Point3::new(x, y, z)
                })
            })
            .collect();
        let spline = SplineSurface::new(knots.clone(), knots, pts, None)
            .expect("3x3 quadratic patch is valid");
        Placed::new(Surface::Nurbs(NurbsSurface::new(spline)), Rigid::IDENTITY)
    }

    fn sample_nurbs_extrusion() -> Placed<Surface> {
        let knots = KnotVector::new(vec![0., 0., 0., 1., 1., 1.], 2, false)
            .expect("quadratic clamped knots are valid");
        let pts = vec![
            Point2::new(0., 0.),
            Point2::new(5., 2.),
            Point2::new(10., 0.),
        ];
        let spline = Spline::new(knots, pts, None).expect("quadratic 2D spline is valid");
        let curve = Curve::Nurbs(NurbsCurve::new(spline).expect("nurbs curve is valid"));
        let ext = Extrusion::new(curve, Isometry2::IDENTITY).expect("extrusion is valid");
        Placed::new(Surface::Extrusion(Box::new(ext)), Rigid::IDENTITY)
    }

    #[test]
    fn analytic_surfaces_and_line_or_circle_profiles_need_no_extension() {
        let plane = Placed::new(Surface::Plane(Plane), Rigid::IDENTITY);
        let cyl = Placed::new(
            Surface::Cylinder(Cylinder::new(5.).expect("radius 5 is valid")),
            Rigid::IDENTITY,
        );
        let line = Curve::Line(Line::new(10.).expect("line length 10 is valid"));
        let rev_line = Placed::new(
            Surface::Revolution(Box::new(
                Revolution::new(line.clone(), Isometry2::translation(3., 0.))
                    .expect("line revolution is valid"),
            )),
            Rigid::IDENTITY,
        );
        let circle = Curve::Circle(Circle::new(2., PI).expect("circle is valid"));
        let ext_circle = Placed::new(
            Surface::Extrusion(Box::new(
                Extrusion::new(circle, Isometry2::IDENTITY).expect("circle extrusion is valid"),
            )),
            Rigid::IDENTITY,
        );

        let box_uv = [Point2::new(0., 0.), Point2::new(1., 1.)];
        for surf in [&plane, &cyl, &rev_line, &ext_circle] {
            assert!(is_analytic(surf.as_geometry()));
            let (_, shift, replaced) =
                extend_surface(surf, box_uv, 10.).expect("analytic surface prepares");
            assert_eq!(shift, [0., 0.]);
            assert!(!replaced);
        }
    }

    #[test]
    fn unsupported_surface_kinds_and_profiles_are_refused() {
        let ellipse = Curve::Ellipse(Ellipse::new(4., 2., 0., PI).expect("ellipse is valid"));
        let ext_ellipse = Placed::new(
            Surface::Extrusion(Box::new(
                Extrusion::new(ellipse.clone(), Isometry2::IDENTITY)
                    .expect("ellipse extrusion is valid"),
            )),
            Rigid::IDENTITY,
        );
        let rev_ellipse = Placed::new(
            Surface::Revolution(Box::new(
                Revolution::new(ellipse, Isometry2::translation(10., 0.))
                    .expect("ellipse revolution is valid"),
            )),
            Rigid::IDENTITY,
        );
        let helicoid = Placed::new(
            Surface::Helicoid(Box::new(
                Helicoid::new(
                    Pcurve::new(
                        Curve::Line(Line::new(4.).expect("line is valid")),
                        Rigid::new(Isometry2::translation(2., 0.)).expect("rigid"),
                    ),
                    1.,
                    1.,
                    [0., 1.],
                )
                .expect("helicoid is valid"),
            )),
            Rigid::IDENTITY,
        );

        let box_uv = [Point2::new(0., 0.), Point2::new(1., 1.)];
        for surf in [&ext_ellipse, &rev_ellipse, &helicoid] {
            assert!(!is_analytic(surf.as_geometry()));
            assert_eq!(
                extend_surface(surf, box_uv, 5.).err(),
                Some(SurfaceExtendError::UnsupportedKind)
            );
        }
    }

    #[test]
    fn nurbs_surface_extends_smoothly_preserving_original_domain() {
        let patch = sample_nurbs_patch();
        let box_uv = [Point2::new(0., 0.), Point2::new(1., 1.)];
        let reach = 10.;
        let slowest = crate::surfaces::slowest_speeds(&patch, box_uv[0], box_uv[1]);
        let expected_step = [reach / slowest[0], reach / slowest[1]];
        let (extended, shift, replaced) =
            extend_surface(&patch, box_uv, reach).expect("nurbs patch extends");
        assert!(replaced);
        assert_eq!(shift, [0., 0.]);
        let Surface::Nurbs(ref ext_nurbs) = *extended.as_geometry() else {
            panic!("expected extended NURBS surface");
        };
        let (u0, u1) = ext_nurbs.spline().u_knots().domain();
        let (v0, v1) = ext_nurbs.spline().v_knots().domain();
        assert!((u0 + expected_step[0]).abs() <= EXTEND_ROUNDING);
        assert!((u1 - (1. + expected_step[0])).abs() <= EXTEND_ROUNDING);
        assert!((v0 + expected_step[1]).abs() <= EXTEND_ROUNDING);
        assert!((v1 - (1. + expected_step[1])).abs() <= EXTEND_ROUNDING);
        for i in 0..=4 {
            for j in 0..=4 {
                let uv = UVmm::new(i as f64 / 4., j as f64 / 4.);
                let gap = (extended.point(uv) - patch.point(uv)).length();
                assert!(gap <= EXTEND_ROUNDING, "gap {gap} at {uv:?}");
            }
        }
    }

    #[test]
    fn nurbs_extrusion_extends_with_exact_u_parameter_shift() {
        let ext = sample_nurbs_extrusion();
        let box_uv = [Point2::new(0., 0.), Point2::new(1., 5.)];
        let reach = 5.;
        let expected_shift = reach / crate::surfaces::slowest_speeds(&ext, box_uv[0], box_uv[1])[0];
        let (extended, shift, replaced) =
            extend_surface(&ext, box_uv, reach).expect("nurbs extrusion extends");
        assert!(replaced);
        assert!((shift[0] - expected_shift).abs() <= EXTEND_ROUNDING);
        assert_eq!(shift[1], 0.);
        for i in 0..=4 {
            let u = i as f64 / 4.;
            let old_p = ext.point(UVmm::new(u, 2.5));
            let new_p = extended.point(UVmm::new(u + shift[0], 2.5 + shift[1]));
            let gap = (new_p - old_p).length();
            assert!(gap <= EXTEND_ROUNDING, "gap {gap} at u={u}");
        }
    }
}
