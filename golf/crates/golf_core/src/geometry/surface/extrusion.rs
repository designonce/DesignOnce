/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_spaces::Isometry3;
use golf_spaces::Matrix3;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Rotation3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::rounding;

use super::Cylinder;
use super::Plane;
use super::Recognised;
use super::Surface;
use super::profile::ProfileBounds;
use super::recognise::across;
use crate::geometry::Curve;
use crate::geometry::GeometryError;
use crate::geometry::Isometry;
use crate::geometry::NurbsCurve;
use crate::geometry::Pcurve;
use crate::geometry::ProjectError;
use crate::geometry::ProjectionRequest;
use crate::geometry::Sinusoid;
use crate::geometry::UVmm;
use crate::geometry::Umm;
use crate::nurbs::Homogeneous;
use crate::nurbs::SpanBound;

/// A curve in the plane z = 0, moved along z without end. The section, placed by its isometry,
/// gives `x` and `y`; `u` is the section's `u` and `v` the height.
#[derive(Clone, Debug)]
pub struct Extrusion {
    section: Curve<Vector2>,
    placed: golf_spaces::Rigid<Isometry<2>>,
    /// A proven bound on a NURBS section's speed, from its spans' control points.
    nurbs_speed: Option<f64>,
}

impl Extrusion {
    /// `section` placed in the plane z = 0 by `placed`, moved along z. An isometry that is not a
    /// rigid motion is [`GeometryError::Placement`]; otherwise as
    /// [`from_placed`](Self::from_placed).
    pub fn new(section: Curve<Vector2>, placed: Isometry<2>) -> Result<Self, GeometryError> {
        Self::from_placed(section, golf_spaces::Rigid::new(placed)?)
    }

    /// `section` placed in the plane z = 0 by `placed`, moved along z. A section nested deeper than
    /// [`MAX_DEPTH`](crate::geometry::MAX_DEPTH) is [`GeometryError::Depth`].
    pub fn from_placed(
        section: Curve<Vector2>,
        placed: golf_spaces::Rigid<Isometry<2>>,
    ) -> Result<Self, GeometryError> {
        let depth = crate::geometry::Depth::depth(&section).saturating_add(1);
        if depth > crate::geometry::MAX_DEPTH {
            return Err(GeometryError::Depth(depth));
        }
        let nurbs_speed = match &section {
            Curve::Nurbs(_) => ProfileBounds::new(&Pcurve::new(section.clone(), placed))
                .ok()
                .map(|bounds| bounds.speed),
            _ => None,
        };
        Ok(Self {
            section,
            placed,
            nurbs_speed,
        })
    }

    /// An extrusion of a zero-origin line, circle, ellipse or smooth NURBS section; returns
    /// [`UnsupportedCurve`](GeometryError::UnsupportedCurve) for other kinds and
    /// [`Start`](GeometryError::Start) for nonzero origins.
    pub fn regular(section: Pcurve) -> Result<Self, GeometryError> {
        if section.origin() != 0. {
            return Err(GeometryError::Start(section.origin()));
        }
        ProfileBounds::new(&section)?;
        let tangent_jumps = section
            .curve()
            .derivative_breaks()
            .iter()
            .any(|&(_, continuity)| continuity < 1);
        if tangent_jumps {
            return Err(GeometryError::UnsupportedCurve);
        }
        Self::from_placed(section.curve().clone(), section.isometry())
    }

    /// The section, before it is placed.
    pub fn section(&self) -> &Curve<Vector2> {
        &self.section
    }

    /// The rigid motion that places the section in the plane z = 0.
    pub fn placed(&self) -> golf_spaces::Rigid<Isometry<2>> {
        self.placed
    }

    /// The section's period along `u`, where it is closed, and `None` along `v`.
    pub fn periods(&self) -> [Option<f64>; 2] {
        [self.section.period(), None]
    }

    /// For an open NURBS section, whose projections stay on it: its span along `u`, and every `v`.
    pub fn clamped_rectangle(&self) -> Option<[UVmm; 2]> {
        match &self.section {
            Curve::Nurbs(_) if self.section.period().is_none() => Some([
                UVmm::new(0., f64::NEG_INFINITY),
                UVmm::new(self.section.span(), f64::INFINITY),
            ]),
            _ => None,
        }
    }

    /// The point at `uv`.
    pub fn point(&self, uv: UVmm) -> Point3 {
        let p = self.placed * self.section.point(Umm(uv.u()));
        Point3::new(p.x, p.y, uv.v())
    }

    /// The derivatives of the point by `u` and by `v` at `uv`.
    pub fn derivatives(&self, uv: UVmm) -> [Vector3; 2] {
        let along = self.placed.rotation() * self.section.tangent(Umm(uv.u()));
        [along.extend(0.), Vector3::Z]
    }

    /// The point and its mixed derivatives by `u` and `v` up to order `COUNT - 1` together, those
    /// of higher order zero; `None` where the section's kind has no derivatives.
    pub fn partial_derivatives<const COUNT: usize>(
        &self,
        uv: UVmm,
    ) -> Option<[[Vector3; COUNT]; COUNT]> {
        let along = self.section.derivatives::<COUNT>(Umm(uv.u()))?;
        Some(std::array::from_fn(|i| {
            std::array::from_fn(|j| {
                if i + j >= COUNT {
                    return Vector3::ZERO;
                }
                match (i, j) {
                    (0, 0) => {
                        let p = self.placed * along[0];
                        Point3::new(p.x, p.y, uv.v())
                    }
                    (0, 1) => Vector3::Z,
                    (_, 0) => (self.placed.rotation() * along[i]).extend(0.),
                    _ => Vector3::ZERO,
                }
            })
        }))
    }

    /// The nearest point is level with `p`, at the section's nearest point to `p`'s foot on the
    /// plane z = 0.
    pub(super) fn project(
        &self,
        p: &Point3,
        hint: Option<UVmm>,
        request: Option<ProjectionRequest>,
    ) -> Result<UVmm, ProjectError> {
        let foot = self.placed.inverse_transform_point(p.truncate());
        let hint = hint.map(|h| Umm(h.u()));
        let u = match request {
            Some(request) => self.section.project_for(&foot, hint, request)?,
            None => self.section.project(&foot, hint)?,
        };
        Ok(UVmm::new(u.0, p.z))
    }

    /// A proven bound on `|S_uu|` for `u` from `lo` to `hi`, the only second derivative that is not
    /// zero, where the section's kind has one. A non-periodic NURBS has one only within its span.
    pub(super) fn second_bound(&self, lo: f64, hi: f64) -> Option<f64> {
        match &self.section {
            Curve::Line(_) => Some(0.),
            Curve::Circle(c) => Some(1. / c.radius()),
            Curve::Ellipse(e) => Some(e.x_radius().max(e.y_radius()) / (e.scale() * e.scale())),
            Curve::Sinusoid(s) => Some(s.second_most_by_sum()),
            Curve::Spiral(s) => Some(s.second_most((lo, hi))),
            Curve::Nurbs(n) => {
                let most = |spans: &mut dyn Iterator<Item = &SpanBound>| {
                    spans.map(|s| s.bound).fold(0., f64::max)
                };
                match (0. <= lo && hi <= n.span(), n.period()) {
                    (true, _) => Some(most(
                        &mut n
                            .span_bounds()
                            .iter()
                            .filter(|s| s.domain.1 >= lo && s.domain.0 <= hi),
                    )),
                    // Every `u` is some span's, a whole number of periods away.
                    (false, Some(_)) => Some(most(&mut n.span_bounds().iter())),
                    (false, None) => None,
                }
            }
            // A polyline turns at its corners, which no bound on `|C''|` holds.
            Curve::Polyline(_) | Curve::Mapped(_) | Curve::Coordinates(_) => None,
        }
    }

    /// A bound on `|S_u|` and `|S_v|` for `u` from `lo` to `hi`, where the section's speed has a
    /// closed form.
    pub(super) fn speed_bound(&self, lo: f64, hi: f64) -> Option<f64> {
        let section = match &self.section {
            Curve::Line(_) | Curve::Circle(_) => 1.,
            Curve::Ellipse(e) => e.x_radius().max(e.y_radius()) / e.scale(),
            Curve::Sinusoid(s) => s.d().length() + s.omega() * (s.a().length() + s.b().length()),
            Curve::Spiral(s) => s.speed_most((lo, hi)),
            Curve::Nurbs(_) => self.nurbs_speed?,
            Curve::Mapped(_) | Curve::Coordinates(_) | Curve::Polyline(_) => {
                return None;
            }
        };
        Some(section.max(1.))
    }

    /// The section as a curve in space at `v = 0`, with the isometry that places it in the
    /// extrusion's frame; `None` for a kind that cannot be moved into space unchanged.
    pub fn profile(&self) -> Option<(Curve<Vector3>, Isometry<3>)> {
        let curve = match &self.section {
            Curve::Line(c) => Curve::Line(*c),
            Curve::Circle(c) => Curve::Circle(*c),
            Curve::Ellipse(c) => Curve::Ellipse(*c),
            Curve::Sinusoid(s) => Curve::Sinusoid(
                Sinusoid::new(
                    s.d().extend(0.),
                    s.a().extend(0.),
                    s.b().extend(0.),
                    s.omega(),
                    s.span(),
                )
                .ok()?,
            ),
            Curve::Spiral(s) => Curve::Spiral(s.extended()),
            Curve::Nurbs(n) => {
                let nurbs = n.nurbs();
                let points = nurbs
                    .homogeneous()
                    .iter()
                    .map(|h| Homogeneous::new(h.point().extend(0.), h.weight))
                    .collect();
                let lifted =
                    crate::nurbs::NurbsCurve::from_homogeneous(nurbs.knots().clone(), points)
                        .ok()?;
                Curve::Nurbs(NurbsCurve::new(lifted).ok()?)
            }
            Curve::Mapped(_) | Curve::Coordinates(_) | Curve::Polyline(_) => {
                return None;
            }
        };
        let x = (self.placed.rotation() * Vector2::X).extend(0.);
        let rotation =
            Rotation3::from_mat3(&Matrix3::from_cols(x, Vector3::Z.cross(x), Vector3::Z));
        Some((
            curve,
            Isometry3::from_parts(self.placed.translation().extend(0.), rotation),
        ))
    }
}

impl From<Extrusion> for Surface {
    fn from(s: Extrusion) -> Self {
        Surface::Extrusion(Box::new(s))
    }
}

impl Surface {
    /// `profile` moved along `along` without end: a plane where the profile is straight across
    /// `along` to within a tenth of `tolerance`, a cylinder where it is round about `along`, and
    /// otherwise an [`Extrusion`] of its section across `along`, as an ellipse where
    /// [`Curve::recognised`] finds one. The error is how far the section was found from what it
    /// was recognised as. A section no longer than `tolerance` is [`GeometryError::Length`].
    pub fn extruded(
        profile: &crate::nurbs::NurbsCurve<Vector3>,
        along: Vector3,
        tolerance: f64,
    ) -> Result<Recognised, GeometryError> {
        let (low, high) = profile.domain();
        let frame = crate::geometry::isometry_from_axes(profile.point(low), along, across(&along))?;
        // Moving each control point along `along` onto the plane moves the whole curve.
        let section = profile
            .homogeneous()
            .iter()
            .map(|h| {
                let local = frame.inverse_transform_point(h.point());
                Homogeneous::new(local.truncate(), h.weight)
            })
            .collect();
        let section = crate::nurbs::NurbsCurve::from_homogeneous(profile.knots().clone(), section)?;
        let (section, placed, apart) = Curve::recognised(section, tolerance)?;
        // A profile along `along` sweeps no area.
        let span = section.span();
        if span.is_nan() || span <= tolerance {
            return Err(GeometryError::Length(span));
        }
        let to_space = |v: Vector2| frame.rotation * v.extend(0.);
        let at = |p: Point2| frame * p.extend(0.);
        let axis = frame.rotation * Vector3::Z;
        let (surface, isometry) = match section {
            Curve::Line(_) => {
                let x = to_space(placed.rotation * Vector2::X);
                let (plane, isometry) = Plane::about(at(placed.translation), x.cross(axis), x)?;
                (Surface::Plane(plane), isometry)
            }
            Curve::Circle(c) => {
                let x = to_space(placed.rotation * Vector2::X);
                let (cylinder, isometry) =
                    Cylinder::about(at(placed.translation), axis, x, c.radius())?;
                (Surface::Cylinder(cylinder), isometry)
            }
            section => (Extrusion::new(section, placed)?.into(), frame),
        };
        // Whether the normals differ, where the profile is half way along its domain.
        let [middle, tangent] = profile.derivatives::<2>((low + high) / 2.);
        let isometry = golf_spaces::Rigid::new(isometry)?;
        let local = isometry.inverse_transform_point(middle);
        let request = ProjectionRequest::Parameter(rounding::of(span));
        let reversed = surface
            .project_for_or_within(&local, None, request, 0.)
            .or_else(|_| {
                surface.project_for_or_within(&local, Some(UVmm::new(0., 0.)), request, 0.)
            })
            .is_ok_and(|uv| {
                let [du, dv] = surface.derivatives(uv);
                (isometry.rotation() * du.cross(dv)).dot(tangent.cross(along)) < 0.
            });
        Ok(Recognised {
            surface,
            isometry,
            reversed,
            apart,
        })
    }
}
