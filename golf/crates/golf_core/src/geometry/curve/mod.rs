/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Curves in `D` dimensions, each in a standard position and running from `u = 0` to its span.
//! Lines, circles and ellipses lie in the plane of the first two coordinates.

mod approximate;
mod circle;
mod collapse;
mod continuity;
mod coordinates;
mod degenerate;
mod ellipse;
mod flatness;
pub(in crate::geometry) mod hierarchy;
mod kind;
mod line;
mod lsq;
mod mapped;
mod nurbs;
mod offset;
mod plan;
mod polyline;
mod recognise;
mod search;
mod sinusoid;
mod spiral;
mod swept;

pub use approximate::Approximation;
pub use approximate::MOST_APPROXIMATION_SPANS;
pub use circle::Circle;
pub use continuity::Continuity;
pub use continuity::ContinuityTolerance;
pub use coordinates::Coordinates;
pub use ellipse::Ellipse;
use golf_spaces::Coords;
use golf_spaces::Vector2;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;
pub use hierarchy::CIRCLE_LIMITS;
pub use hierarchy::ChordBounds;
pub use hierarchy::ChordLeaf;
pub use hierarchy::CurveHierarchy;
pub use hierarchy::ESTIMATED_LIMITS;
pub use hierarchy::HELIX_LIMITS;
pub(in crate::geometry) use hierarchy::KeptHierarchy;
pub use hierarchy::LeafLimits;
pub use hierarchy::NURBS_LIMITS;
pub use hierarchy::WAVE_LIMITS;
pub(in crate::geometry) use hierarchy::polyline_leaves;
pub use kind::CurveKind;
pub use line::Line;
pub use mapped::Angle;
pub use mapped::Map;
pub use mapped::Mapped;
pub use mapped::NurbsMap;
pub use mapped::Piece;
pub use mapped::Turning;
pub use nurbs::NurbsCurve;
pub use offset::OffsetCurve;
pub use plan::MOST_STEPS;
pub use polyline::Polyline;
pub use search::project_nurbs;
pub use search::project_nurbs_for;
pub use search::project_nurbs_for_or;
pub use sinusoid::Sinusoid;
pub use spiral::Spiral;

use crate::geometry::ProjectError;
use crate::geometry::ProjectionRequest;
use crate::geometry::Umm;

/// A curve in its standard position, running from `u = 0` to its [`span`](Self::span), with `u`
/// an [`Umm`].
///
/// `V` is the space the curve is in: [`Vector3`] for a curve in space, or
/// [`Vector2`] for a curve in a surface's parameters, as a [`Pcurve`](crate::geometry::Pcurve)
/// holds. A [`Placed`](crate::geometry::Placed) curve puts one in a part.
///
/// # Examples
///
/// ```
/// use golf_core::geometry::{Circle, Curve, Umm};
/// use golf_spaces::Vector3;
///
/// let circle: Curve = Curve::Circle(Circle::full(2.)?);
/// assert!((circle.span() - 4. * std::f64::consts::PI).abs() < 1e-12);
/// assert_eq!(circle.point(Umm(0.)), Vector3::new(2., 0., 0.));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug, PartialEq)]
pub enum Curve<V: Coords = Vector3> {
    /// A straight line from the origin along the first axis.
    Line(Line),
    /// An arc of a circle about the origin, in the plane of the first two coordinates.
    Circle(Circle),
    /// An arc of an ellipse about the origin, in the plane of the first two coordinates.
    Ellipse(Ellipse),
    /// A NURBS curve.
    Nurbs(NurbsCurve<V>),
    /// The curve `d·u + a·cos(ωu) + b·sin(ωu)`, such as a helix.
    Sinusoid(Sinusoid<V>),
    /// A sinusoid whose amplitudes grow linearly with `u`, such as a conical helix or a flat
    /// spiral.
    Spiral(Spiral<V>),
    /// Another curve, with `u` running along it at a rate of its own.
    Mapped(Mapped<V>),
    /// A curve with each coordinate a separate function of `u`.
    Coordinates(Coordinates<V>),
    /// Points joined by straight segments.
    Polyline(Polyline<V>),
}

impl Curve<Vector2> {
    /// The curve in the plane z = 0 of space, with the same parameters. Fails only where a
    /// constructor refuses the new curve.
    pub fn in_xy_plane(&self) -> Result<Curve<Vector3>, crate::geometry::GeometryError> {
        Ok(match self {
            Curve::Line(c) => Curve::Line(*c),
            Curve::Circle(c) => Curve::Circle(*c),
            Curve::Ellipse(c) => Curve::Ellipse(*c),
            Curve::Nurbs(n) => Curve::Nurbs(NurbsCurve::new(
                crate::nurbs::NurbsCurve::from_homogeneous(
                    n.nurbs().knots().clone(),
                    n.nurbs()
                        .homogeneous()
                        .iter()
                        .map(|h| crate::nurbs::Homogeneous {
                            weighted: Vector3::new(h.weighted.x, h.weighted.y, 0.),
                            weight: h.weight,
                        })
                        .collect(),
                )?,
            )?),
            Curve::Sinusoid(s) => {
                let [d, a, b] = [s.d(), s.a(), s.b()].map(|p| Vector3::new(p.x, p.y, 0.));
                Curve::Sinusoid(Sinusoid::new(d, a, b, s.omega(), s.span())?)
            }
            Curve::Spiral(s) => Curve::Spiral(s.extended()),
            Curve::Polyline(p) => Curve::Polyline(Polyline::new(
                p.points()
                    .iter()
                    .map(|q| Vector3::new(q.x, q.y, 0.))
                    .collect(),
            )?),
            Curve::Mapped(m) => Curve::Mapped(m.reshaped(m.shape().in_xy_plane()?)?),
            Curve::Coordinates(c) => {
                let span = c.span();
                let zero = crate::nurbs::NurbsCurve::new(
                    crate::nurbs::KnotVector::new(vec![0., 0., span, span], 1, false)?,
                    vec![golf_spaces::Vector1::new(0.); 2],
                    None,
                )?;
                let maps = c
                    .maps()
                    .iter()
                    .cloned()
                    .chain([Map::nurbs(zero)?])
                    .collect();
                Curve::Coordinates(Coordinates::new(maps)?)
            }
        })
    }
}

impl Curve<Vector3> {
    /// A helix about z from `(start_radius, 0, 0)`, rising `pitch` each turn over `turns` turns,
    /// anticlockwise about z where `turns` is positive, its radius changing evenly with the angle
    /// to `end_radius`: [`Sinusoid::helix`] where the radii are equal, else [`Spiral::helix`].
    pub fn helix_tapered(
        start_radius: f64,
        end_radius: f64,
        pitch: f64,
        turns: f64,
    ) -> Result<Self, crate::geometry::GeometryError> {
        Ok(match start_radius == end_radius {
            true => Curve::Sinusoid(Sinusoid::helix(start_radius, pitch, turns)?),
            false => Curve::Spiral(Spiral::helix(start_radius, end_radius, pitch, turns)?),
        })
    }
}

impl<V: Coords> Curve<V> {
    /// The point and the next `COUNT - 1` derivatives at `u`, for lines, conics, sinusoids,
    /// spirals and NURBS; `None` for other kinds and for `COUNT` above
    /// `crate::nurbs::MAX_DEGREE + 1`. At an interior knot of a NURBS the derivatives are those to
    /// its right.
    pub fn derivatives<const COUNT: usize>(&self, u: Umm) -> Option<[V; COUNT]> {
        if COUNT > crate::nurbs::MAX_DEGREE + 1 {
            return None;
        }
        match self {
            Curve::Nurbs(n) => Some(n.nurbs().derivatives(u.0)),
            Curve::Spiral(s) => Some(s.derivatives(u)),
            _ => self.sinusoid().map(|s| s.derivatives(u)),
        }
    }

    /// The parameters inside the span where the curve's derivatives may jump, each with the order
    /// of its continuity there, negative where the curve itself breaks: a NURBS's knots; a
    /// polyline's corners and a map's breaks, of order 0; a mapped curve's shape's breaks, with
    /// their orders, at each `u` the map reaches them; none for lines, conics, sinusoids and
    /// spirals.
    pub fn derivative_breaks(&self) -> Vec<(Umm, isize)> {
        let inside = |breaks: Vec<(f64, isize)>| {
            let span = self.span();
            let mut breaks = breaks
                .into_iter()
                .filter(|&(u, _)| 0. < u && u < span)
                .collect::<Vec<_>>();
            breaks.sort_by(|a, b| a.0.total_cmp(&b.0));
            breaks.dedup_by(|later, kept| {
                let same = later.0 == kept.0;
                if same {
                    kept.1 = kept.1.min(later.1);
                }
                same
            });
            breaks.into_iter().map(|(u, k)| (Umm(u), k)).collect()
        };
        match self {
            Curve::Polyline(p) => inside(p.corners().iter().map(|&u| (u, 0)).collect()),
            Curve::Coordinates(c) => inside(
                c.maps()
                    .iter()
                    .flat_map(|m| m.breaks().map(|u| (u, 0)))
                    .collect(),
            ),
            Curve::Mapped(m) => {
                let span = self.span();
                // A map that is not monotone reaches one shape break at more than one `u`.
                let shape = m
                    .shape()
                    .derivative_breaks()
                    .into_iter()
                    .flat_map(|(s, k)| {
                        let at = |lo: f64, hi: f64| {
                            if lo <= s.0 && s.0 <= hi {
                                vec![s.0]
                            } else {
                                Vec::new()
                            }
                        };
                        m.map()
                            .preimages_in(0., span, &at)
                            .into_iter()
                            .map(move |u| (u, k))
                    });
                inside(m.map().breaks().map(|u| (u, 0)).chain(shape).collect())
            }
            Curve::Nurbs(n) => {
                let knots = n.nurbs().knots();
                let (min, max) = knots.domain();
                knots
                    .knots()
                    .chunk_by(|a, b| a == b)
                    .filter(|run| min < run[0] && run[0] < max)
                    .map(|run| (Umm(run[0]), knots.degree() as isize - run.len() as isize))
                    .collect()
            }
            Curve::Line(_)
            | Curve::Circle(_)
            | Curve::Ellipse(_)
            | Curve::Sinusoid(_)
            | Curve::Spiral(_) => Vec::new(),
        }
    }

    /// The curve scaled by `by` about its origin, at the same `u`: a line, circle or ellipse as a
    /// sinusoid. A polyline is [`crate::geometry::GeometryError::UnsupportedCurve`].
    pub fn scaled(&self, by: f64) -> Result<Curve<V>, crate::geometry::GeometryError> {
        match self {
            Curve::Nurbs(c) => Ok(Curve::Nurbs(NurbsCurve::new(c.nurbs().scaled(by)?)?)),
            Curve::Sinusoid(c) => Ok(Curve::Sinusoid(c.scaled(by)?)),
            Curve::Spiral(c) => Ok(Curve::Spiral(c.scaled(by)?)),
            Curve::Coordinates(c) => Ok(Curve::Coordinates(c.scaled(by)?)),
            Curve::Mapped(c) => Ok(Curve::Mapped(c.scaled(by)?)),
            Curve::Line(_) | Curve::Circle(_) | Curve::Ellipse(_) => self
                .sinusoid()
                .ok_or(crate::geometry::GeometryError::UnsupportedCurve)
                .and_then(|wave| Ok(Curve::Sinusoid(wave.scaled(by)?))),
            Curve::Polyline(_) => Err(crate::geometry::GeometryError::UnsupportedCurve),
        }
    }

    /// The curve with its lengths times `by` about its origin, its `u` running `by` times as far:
    /// a line, circle, ellipse, sinusoid, spiral or NURBS curve of the same kind;
    /// [`crate::geometry::GeometryError::UnsupportedCurve`] for other kinds.
    pub fn sized(&self, by: f64) -> Result<Curve<V>, crate::geometry::GeometryError> {
        Ok(match self {
            Curve::Nurbs(c) => {
                let scaled = c.nurbs().scaled(by)?;
                let (min, max) = scaled.domain();
                Curve::Nurbs(NurbsCurve::new(
                    scaled.reparameterized(min * by, max * by)?,
                )?)
            }
            Curve::Sinusoid(c) => Curve::Sinusoid(Sinusoid::new(
                c.d(),
                c.a() * by,
                c.b() * by,
                c.omega() / by,
                c.span() * by,
            )?),
            Curve::Spiral(c) => Curve::Spiral(c.sized(by)?),
            Curve::Line(c) => Curve::Line(Line::new(by * c.length())?),
            Curve::Circle(c) => Curve::Circle(Circle::new(by * c.radius(), by * c.arc())?),
            Curve::Ellipse(c) => Curve::Ellipse(Ellipse::new(
                by * c.x_radius(),
                by * c.y_radius(),
                c.start(),
                by * c.arc(),
            )?),
            _ => return Err(crate::geometry::GeometryError::UnsupportedCurve),
        })
    }

    /// The curve runs from `u = 0` to `u = span`.
    pub fn span(&self) -> f64 {
        match self {
            Curve::Line(c) => c.length(),
            Curve::Circle(c) => c.span(),
            Curve::Ellipse(c) => c.span(),
            Curve::Nurbs(c) => c.span(),
            Curve::Sinusoid(c) => c.span(),
            Curve::Spiral(c) => c.span(),
            Curve::Mapped(c) => c.span(),
            Curve::Coordinates(c) => c.span(),
            Curve::Polyline(c) => c.span(),
        }
    }

    /// The point at `u`, in the curve's standard position.
    pub fn point(&self, u: Umm) -> V {
        match self {
            Curve::Line(_) => planar(u.0, 0.),
            Curve::Circle(c) => c.point(u),
            Curve::Ellipse(c) => c.point(u),
            Curve::Nurbs(c) => c.point(u),
            Curve::Sinusoid(c) => c.point(u),
            Curve::Spiral(c) => c.point(u),
            Curve::Mapped(c) => c.point(u),
            Curve::Coordinates(c) => c.point(u),
            Curve::Polyline(c) => c.point(u),
        }
    }

    /// The derivative of [`Self::point`] by `u`.
    pub fn tangent(&self, u: Umm) -> V {
        match self {
            Curve::Line(_) => planar(1., 0.),
            Curve::Circle(c) => c.tangent(u),
            Curve::Ellipse(c) => c.tangent(u),
            Curve::Nurbs(c) => c.tangent(u),
            Curve::Sinusoid(c) => c.tangent(u),
            Curve::Spiral(c) => c.tangent(u),
            Curve::Mapped(c) => c.tangent(u),
            Curve::Coordinates(c) => c.tangent(u),
            Curve::Polyline(c) => c.tangent(u),
        }
    }

    /// The same curve, with the same `u`, as a sinusoid, or `None` for a spiral, a NURBS, a mapped
    /// curve or one of separate coordinates.
    pub fn sinusoid(&self) -> Option<Sinusoid<V>> {
        let zero = V::ZERO;
        match self {
            Curve::Line(c) => Sinusoid::new(planar(1., 0.), zero, zero, 0., c.length()).ok(),
            Curve::Circle(c) => {
                let (radius, sign) = (c.radius(), c.arc().signum());
                let (a, b) = (planar(radius, 0.), planar(0., radius * sign));
                Sinusoid::new(zero, a, b, 1. / radius, c.span()).ok()
            }
            Curve::Ellipse(c) => {
                // `θ = start ± u / scale`, so each of `cos θ` and `sin θ` is a wave in `u`.
                let (sin, cos) = real::sin_cos(c.start());
                let (x, y, sign) = (c.x_radius(), c.y_radius(), c.arc().signum());
                let a = planar(x * cos, y * sin);
                let b = planar::<V>(-x * sin, y * cos) * sign;
                Sinusoid::new(zero, a, b, 1. / c.scale(), c.span()).ok()
            }
            Curve::Sinusoid(c) => Some(*c),
            Curve::Spiral(_)
            | Curve::Nurbs(_)
            | Curve::Mapped(_)
            | Curve::Coordinates(_)
            | Curve::Polyline(_) => None,
        }
    }

    /// The period of the whole curve this one is part of, where it is closed.
    pub fn period(&self) -> Option<f64> {
        match self {
            Curve::Line(_) => None,
            Curve::Circle(c) => Some(c.period()),
            Curve::Ellipse(c) => Some(c.period()),
            Curve::Nurbs(c) => c.period(),
            Curve::Sinusoid(c) => c.period(),
            Curve::Spiral(_) | Curve::Mapped(_) | Curve::Coordinates(_) | Curve::Polyline(_) => {
                None
            }
        }
    }

    /// The parameter of the nearest point to `p`, on the whole curve this one is part of. On a
    /// periodic curve it is in the period nearest the hint, or without one in `[0, period)`.
    pub fn project(&self, p: &V, hint: Option<Umm>) -> Result<Umm, ProjectError> {
        self.project_within(p, hint, 0.)
    }

    pub(in crate::geometry) fn projection_derivatives(&self, u: Umm) -> Option<[V; 3]> {
        match self {
            Self::Coordinates(c) => Some([
                c.point(u),
                c.tangent(u),
                V::from_fn(|i| c.maps()[i].second(u.0)),
            ]),
            Self::Mapped(c) => {
                let [point, tangent, second] = c.shape().projection_derivatives(c.along(u))?;
                let rate = c.map().rate(u.0);
                Some([
                    point,
                    tangent * rate,
                    second * (rate * rate) + tangent * c.map().second(u.0),
                ])
            }
            Self::Polyline(c) => Some([c.point(u), c.tangent(u), V::ZERO]),
            _ => self.derivatives(u),
        }
    }

    /// The nearest parameter, with the requested local projection accuracy for iterative curves.
    pub fn project_for(
        &self,
        p: &V,
        hint: Option<Umm>,
        request: ProjectionRequest,
    ) -> Result<Umm, ProjectError> {
        let nearest = |range| {
            let whole = crate::geometry::meet::placed(self, golf_spaces::Rigid::IDENTITY);
            crate::geometry::meet::nearest(&whole, range, *p).u
        };
        let (seed, bounded) = match self {
            Self::Nurbs(nurbs) => {
                let u = nurbs.project_for(p, hint, request)?;
                return Ok(match (self.period(), hint) {
                    (Some(period), Some(hint)) => u.nearest_period(hint, period),
                    _ => u,
                });
            }
            Self::Ellipse(c) => (nearest((0., c.period())), false),
            Self::Sinusoid(c) => (nearest(c.search_range(p)), false),
            Self::Spiral(c) => (nearest((0., c.span())), true),
            Self::Coordinates(c) => (nearest((0., c.span())), true),
            Self::Mapped(c) => (c.project_with(p, hint, Some(request))?.0, true),
            _ => return self.project(p, hint),
        };
        let span = self.period().unwrap_or(self.span());
        let refine = |u| {
            refine_projection(*p, u, span, bounded, request, |u| {
                self.projection_derivatives(u)
            })
        };
        let u = [Some(Umm(seed)), hint]
            .into_iter()
            .flatten()
            .filter_map(refine)
            .min_by(|a, b| {
                self.point(*a)
                    .distance_squared(*p)
                    .total_cmp(&self.point(*b).distance_squared(*p))
            })
            .ok_or(ProjectError::Unsettled)?;
        Ok(match (self.period(), hint) {
            (Some(period), Some(hint)) => u.nearest_period(hint, period),
            (Some(period), None) => Umm(wrap(u.0, period)),
            _ => u,
        })
    }

    /// [`Self::project_for`], or where the request cannot be met, [`Self::project`], the ordinary
    /// projection.
    pub fn project_for_or(
        &self,
        p: &V,
        hint: Option<Umm>,
        request: ProjectionRequest,
    ) -> Result<Umm, ProjectError> {
        match self.project_for(p, hint, request) {
            Err(ProjectError::Unsettled) => self.project(p, hint),
            found => found,
        }
    }

    /// As [`Self::project`], where the point is known only to within `tolerance`: a curve found by
    /// searching works to the larger of that and its own, and closed forms are exact anyway.
    pub fn project_within(
        &self,
        p: &V,
        hint: Option<Umm>,
        tolerance: f64,
    ) -> Result<Umm, ProjectError> {
        let nearest = |range: (f64, f64)| {
            let whole = crate::geometry::meet::placed(self, golf_spaces::Rigid::IDENTITY);
            crate::geometry::meet::nearest(&whole, range, *p).u
        };
        let u = match self {
            Curve::Line(_) => Umm(p[0]),
            Curve::Circle(c) => c.project(p, hint)?,
            Curve::Ellipse(c) => c.project(p, hint, Umm(nearest((0., c.period())))),
            Curve::Nurbs(c) => c.project(p, hint, tolerance),
            Curve::Sinusoid(c) => c.project(p, hint, Umm(nearest(c.search_range(p)))),
            Curve::Spiral(c) => c.project(p, hint, Umm(nearest((0., c.span()))))?,
            Curve::Mapped(c) => c.project(p, hint)?,
            Curve::Coordinates(c) => c.project(p, hint, nearest((0., c.span()))),
            Curve::Polyline(c) => c.project(p),
        };
        Ok(match (self.period(), hint) {
            (Some(period), Some(hint)) => u.nearest_period(hint, period),
            _ => u,
        })
    }
}

/// The most local Newton corrections tried for a requested projection.
const PROJECTION_STEPS: usize = 32;

pub(in crate::geometry) fn refine_projection<V: Coords>(
    p: V,
    mut u: Umm,
    span: f64,
    bounded: bool,
    request: ProjectionRequest,
    derivatives: impl Fn(Umm) -> Option<[V; 3]>,
) -> Option<Umm> {
    if bounded {
        u.0 = u.0.clamp(0., span);
    }
    for _ in 0..PROJECTION_STEPS {
        let [point, tangent, second] = derivatives(u)?;
        let r = point - p;
        let slope = r.dot(tangent);
        let size = rounding::size_of([p, point]);
        let speed = tangent.length();
        let slope_error = rounding::floor(size) * speed;
        if bounded && ((u.0 == 0. && slope > slope_error) || (u.0 == span && slope < -slope_error))
        {
            return Some(u);
        }
        let full = tangent.length_squared() + r.dot(second);
        if full > 0.
            && let Some(ending) = request.curve_ending(
                slope,
                speed,
                full,
                [size, span.max(u.0.abs())],
                crate::nurbs::Ending::Minimum,
            )
        {
            return (ending == crate::nurbs::Ending::Minimum).then_some(u);
        }
        let step = slope
            / if full > 0. {
                full
            } else {
                tangent.length_squared()
            };
        if !step.is_finite() {
            return None;
        }
        let next = if bounded {
            (u.0 - step).clamp(0., span)
        } else {
            u.0 - step
        };
        if next == u.0 {
            return None;
        }
        u = Umm(next);
    }
    None
}

impl<V: Coords> From<Line> for Curve<V> {
    fn from(c: Line) -> Self {
        Curve::Line(c)
    }
}

impl<V: Coords> From<Circle> for Curve<V> {
    fn from(c: Circle) -> Self {
        Curve::Circle(c)
    }
}

impl<V: Coords> From<Ellipse> for Curve<V> {
    fn from(c: Ellipse) -> Self {
        Curve::Ellipse(c)
    }
}

impl<V: Coords> From<Sinusoid<V>> for Curve<V> {
    fn from(c: Sinusoid<V>) -> Self {
        Curve::Sinusoid(c)
    }
}

impl<V: Coords> From<Spiral<V>> for Curve<V> {
    fn from(c: Spiral<V>) -> Self {
        Curve::Spiral(c)
    }
}

impl<V: Coords> From<Coordinates<V>> for Curve<V> {
    fn from(c: Coordinates<V>) -> Self {
        Curve::Coordinates(c)
    }
}

impl<V: Coords> From<Mapped<V>> for Curve<V> {
    fn from(c: Mapped<V>) -> Self {
        Curve::Mapped(c)
    }
}

impl<V: Coords> From<Polyline<V>> for Curve<V> {
    fn from(c: Polyline<V>) -> Self {
        Curve::Polyline(c)
    }
}

impl<V: Coords> From<NurbsCurve<V>> for Curve<V> {
    fn from(c: NurbsCurve<V>) -> Self {
        Curve::Nurbs(c)
    }
}

/// `(x, y)` in the first two coordinates, and zero in the rest.
fn planar<V: Coords>(x: f64, y: f64) -> V {
    let mut v = V::ZERO;
    v[0] = x;
    if V::DIM > 1 {
        v[1] = y;
    }
    v
}

/// `u` moved by whole periods into `[0, period)`.
fn wrap(u: f64, period: f64) -> f64 {
    // rem_euclid can round up to the period itself.
    match u.rem_euclid(period) {
        w if w >= period => 0.,
        w => w,
    }
}

/// The first two coordinates of `p`.
fn xy<V: Coords>(p: &V) -> (f64, f64) {
    let at = |i: usize| if i < V::DIM { p[i] } else { 0. };
    (at(0), at(1))
}

#[cfg(test)]
mod tests {
    use core::f64::consts::FRAC_PI_2;
    use core::f64::consts::PI;
    use core::f64::consts::TAU;

    use golf_spaces::Isometry2;
    use golf_spaces::Point2;
    use golf_spaces::Point3;
    use golf_spaces::Vector2;
    use golf_spaces::Vector3;

    use super::*;
    use crate::nurbs::KnotVector;

    #[test]
    fn an_ellipse_foot_near_the_axis_resolves_only_to_the_requested_accuracy() {
        let curve = Curve::<Vector2>::Ellipse(Ellipse::full(1., 1.).expect("positive radii"));
        let foot = curve.point(Umm(0.7));
        let query = foot * 1e-10;
        let hint = Some(Umm(1.));
        let need = 1e-3;
        let u = curve
            .project_for(&query, hint, ProjectionRequest::Foot(need))
            .expect("resolvable foot");
        assert!(curve.point(u).distance(foot) <= need);
        assert_eq!(
            curve.project_for(&query, hint, ProjectionRequest::Foot(1e-8)),
            Err(ProjectError::Unsettled)
        );
        let near = curve
            .project_for(&foot, hint, ProjectionRequest::Parameter(1e-8))
            .expect("well-conditioned on-curve parameter");
        assert!((near.0 - 0.7).abs() <= 1e-8);
    }

    /// Each curve's sinusoid is the curve, at the same `u`, to rounding.
    #[test]
    fn lines_circles_and_ellipses_are_sinusoids() {
        const EXPECTED: [f64; 3] = [0., 0., 4.47545209131181e-16];
        let curves: [Curve<Vector2>; 3] = [
            Line::new(3.).expect("the length is positive").into(),
            Circle::new(2., -5.).expect("the arc is not zero").into(),
            Ellipse::new(3., 1., 0.7, -4.)
                .expect("the arc is valid")
                .into(),
        ];
        let furthest = curves.map(|curve| {
            let sinusoid = curve.sinusoid().expect("the curve is not a NURBS");
            assert_eq!(sinusoid.span(), curve.span());
            (0..=16)
                .map(|i| Umm(curve.span() * i as f64 / 16.))
                .map(|u| (sinusoid.point(u) - curve.point(u)).length())
                .fold(0., f64::max)
        });
        assert_eq!(furthest, EXPECTED);
    }

    #[test]
    fn a_line_in_one_dimension_runs_along_its_one_coordinate() {
        let line =
            Curve::<golf_spaces::Vector1>::Line(Line::new(3.).expect("the length is positive"));
        assert_eq!(line.point(Umm(2.)), golf_spaces::Vector1::new(2.));
        assert_eq!(line.tangent(Umm(2.)), golf_spaces::Vector1::new(1.));
    }

    #[test]
    fn circle_projection_takes_the_period_nearest_the_hint() {
        const RADIUS: f64 = 2.;
        const EXPECTED: Umm = Umm(TAU * RADIUS);
        let circle = Curve::<Vector2>::Circle(Circle::full(RADIUS).expect("radius is positive"));
        let on_x = Point2::new(RADIUS, 0.);
        let hint = Umm(TAU * RADIUS + 0.1);
        assert_eq!(circle.project(&on_x, Some(hint)), Ok(EXPECTED));
    }

    #[test]
    fn clockwise_arc_runs_away_from_the_second_axis() {
        const EXPECTED: Umm = Umm(FRAC_PI_2);
        let arc =
            Curve::<Vector2>::Circle(Circle::new(1., -FRAC_PI_2).expect("the arc is not zero"));
        assert_eq!(arc.project(&Point2::new(0., -1.), None), Ok(EXPECTED));
    }

    #[test]
    fn ellipse_projection_from_a_far_hint_finds_the_nearest_point() {
        const EXPECTED: Umm = Umm(0.);
        let ellipse = Curve::<Vector2>::Ellipse(Ellipse::full(2., 1.).expect("radii are positive"));
        // At a hint of θ = 3 the nearest point is the far end of the ellipse.
        let hint = Umm(3. * 1.5);
        assert_eq!(
            ellipse.project(&Point2::new(3., 0.), Some(hint)),
            Ok(EXPECTED)
        );
    }

    #[test]
    fn ellipse_arc_starts_at_its_start_angle() {
        const EXPECTED: Umm = Umm(0.);
        let arc =
            Curve::<Vector2>::Ellipse(Ellipse::new(2., 1., PI, 1.).expect("the arc is valid"));
        assert_eq!(arc.project(&Point2::new(-2., 0.), None), Ok(EXPECTED));
    }

    #[test]
    fn nurbs_curve_is_standardised_by_length_and_centred() {
        // The length is integrated, which rounds it one unit in the last place below 10.
        const EXPECTED_SPAN: f64 = 9.999999999999998;
        const EXPECTED_TRANSLATION: Vector3 = Vector3::new(105., 0., 0.);
        const EXPECTED_START: Point3 = Point3::new(-5., 0., 0.);
        let knots = KnotVector::bezier(1).expect("degree 1 is valid");
        let points = vec![Point3::new(100., 0., 0.), Point3::new(110., 0., 0.)];
        let nurbs = crate::nurbs::NurbsCurve::new(knots, points, None)
            .expect("two points make a degree 1 curve");
        let (curve, isometry) = NurbsCurve::standardised(nurbs).expect("the curve has length");
        assert_eq!(curve.span(), EXPECTED_SPAN);
        assert_eq!(isometry.translation, EXPECTED_TRANSLATION);
        assert_eq!(curve.point(Umm(0.)), EXPECTED_START);
    }

    #[test]
    fn line_between_two_points_ends_at_them() {
        const EXPECTED_LENGTH: f64 = 5.;
        const EXPECTED_END: Point3 = Point3::new(4., 6., 3.);
        let (a, b) = (Point3::new(1., 2., 3.), Point3::new(4., 6., 3.));
        let (line, isometry) = Line::between(&a, &b).expect("the points differ");
        assert_eq!(line.length(), EXPECTED_LENGTH);
        assert_eq!(
            isometry * Curve::<Vector3>::Line(line).point(Umm(EXPECTED_LENGTH)),
            EXPECTED_END
        );
    }

    #[test]
    fn arc_through_three_points_turns_through_the_middle() {
        let half = |middle_y: f64| {
            let (circle, isometry) = Circle::through(
                &Point2::new(1., 0.),
                &Point2::new(0., middle_y),
                &Point2::new(-1., 0.),
            )
            .expect("the points are not on one line");
            assert_eq!(isometry, Isometry2::IDENTITY);
            circle
        };
        let expected = |arc: f64| Circle::new(1., arc).expect("the arc is not zero");
        assert_eq!(half(1.), expected(PI));
        assert_eq!(half(-1.), expected(-PI));
    }

    #[test]
    fn arc_from_a_tangent_curves_towards_its_centre() {
        const RADIUS: f64 = 2.;
        // Half way round from the origin about (0, 2, 0).
        const EXPECTED_END: Point3 = Point3::new(2.449293598294706e-16, 3.9999999999999996, 0.);
        let (circle, isometry) =
            Circle::from_tangent(&Point3::ZERO, &Vector3::X, &Vector3::Y, RADIUS, PI * RADIUS)
                .expect("the tangent is across the inside direction");
        assert_eq!(
            circle,
            Circle::new(RADIUS, PI * RADIUS).expect("the arc is not zero")
        );
        assert_eq!(
            isometry * Curve::<Vector3>::Circle(circle).point(Umm(PI * RADIUS)),
            EXPECTED_END
        );
    }

    #[test]
    fn clockwise_ellipse_in_2d_negates_its_start_and_arc() {
        let (ellipse, isometry) =
            Ellipse::from_centre(&Point2::ZERO, &Vector2::X, &-Vector2::Y, (2., 1.), 0.5, 1.)
                .expect("the axes are across each other");
        assert_eq!(isometry, Isometry2::IDENTITY);
        assert_eq!(
            ellipse,
            Ellipse::new(2., 1., -0.5, -1.).expect("the arc is valid")
        );
    }
}
