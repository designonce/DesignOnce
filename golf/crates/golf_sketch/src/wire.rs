/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::num::NonZeroUsize;

use golf_core::geometry::CoedgeKind;
use golf_core::geometry::Curve;
use golf_core::geometry::Domain;
use golf_core::geometry::DomainCoedge;
use golf_core::geometry::DomainCovertex;
use golf_core::geometry::DomainLoop;
use golf_core::geometry::EdgeId;
use golf_core::geometry::Location;
use golf_core::geometry::LoopKind;
use golf_core::geometry::Pcurve;
use golf_core::geometry::Placement;
use golf_core::geometry::UVmm;
use golf_core::geometry::Umm;
use golf_spaces::Point2;
use golf_spaces::Vector2;
use golf_spaces::quadrature::GaussLegendre;

use crate::EntityId;
use crate::Sketch;
use crate::SketchError;
use crate::graph;

/// Gauss–Legendre points per knot span for the area along a rational spline, and per piece for
/// curves with no closed form.
const ESTIMATE_POINTS: usize = 16;
/// Pieces a curve with no closed form and no knot spans is cut into for the area along it.
const ESTIMATE_PIECES: usize = 16;

/// One curve of a wire, and whether the wire runs along it from its end to its start.
#[derive(Clone, Debug)]
pub struct WireCurve {
    /// The curve, in the sketch's coordinates, running its own way.
    pub pcurve: Pcurve,
    /// Whether the wire runs along the curve from its end to its start.
    pub reversed: bool,
}

impl WireCurve {
    /// Where the wire enters and leaves the curve.
    pub fn ends(&self) -> [Point2; 2] {
        let (from, to) = self.pcurve.domain();
        let [a, b] = [from, to].map(|u| self.pcurve.point(u).0);
        match self.reversed {
            false => [a, b],
            true => [b, a],
        }
    }

    /// The unit direction the wire runs along the curve, at its end where `end`, else at its
    /// start.
    pub(crate) fn heading(&self, end: bool) -> Vector2 {
        let (from, to) = self.pcurve.domain();
        let u = match end != self.reversed {
            true => to,
            false => from,
        };
        let t = self.pcurve.tangent(u);
        let t = if self.reversed { -t } else { t };
        t.normalize()
    }

    /// Half the integral of `x dy - y dx` along the curve in the wire's direction.
    fn swept(&self) -> f64 {
        match self.reversed {
            false => Self::swept_by(&self.pcurve),
            true => -Self::swept_by(&self.pcurve),
        }
    }

    /// [`Self::swept`] for `pcurve` run forwards: exact for lines, arcs, polylines and polynomial
    /// splines, and by Gauss–Legendre quadrature for other curves.
    fn swept_by(pcurve: &Pcurve) -> f64 {
        let (Umm(from), Umm(to)) = pcurve.domain();
        let origin = pcurve.origin();
        let span = pcurve.span();
        let at = |u: f64| pcurve.point(Umm(u)).0;
        let along = |u: f64| at(u).perp_dot(pcurve.tangent(Umm(u)));
        let rule = |points: usize| {
            GaussLegendre::new(NonZeroUsize::new(points).unwrap_or(NonZeroUsize::MIN))
        };
        let isometry = pcurve.isometry();
        let twice = match pcurve.curve() {
            Curve::Line(_) => at(from).perp_dot(at(to)),
            Curve::Polyline(polyline) => polyline
                .points()
                .windows(2)
                .map(|w| (isometry * w[0]).perp_dot(isometry * w[1]))
                .sum(),
            Curve::Circle(circle) => {
                let centre = isometry * Point2::ZERO;
                circle.radius() * circle.arc() + centre.perp_dot(at(to) - at(from))
            }
            Curve::Nurbs(nurbs) => {
                let curve = nurbs.spline();
                let rule = rule(match curve.is_rational() {
                    true => ESTIMATE_POINTS,
                    false => curve.degree(),
                });
                let knots = curve.knots().knots();
                curve
                    .knots()
                    .spans()
                    .map(|i| rule.integrate(origin + knots[i], origin + knots[i + 1], along))
                    .sum()
            }
            _ => {
                let rule = rule(ESTIMATE_POINTS);
                let piece = span / ESTIMATE_PIECES as f64;
                (0..ESTIMATE_PIECES)
                    .map(|k| {
                        rule.integrate(
                            origin + k as f64 * piece,
                            origin + (k + 1) as f64 * piece,
                            along,
                        )
                    })
                    .sum()
            }
        };
        twice / 2.
    }
}

/// Curves joined end to end.
#[derive(Clone, Debug)]
pub struct Wire {
    /// The curves, in the order the wire runs through them.
    pub curves: Vec<WireCurve>,
    /// Whether the last curve's end meets the first curve's start.
    pub closed: bool,
}

impl Wire {
    /// The same wire, run the other way.
    pub fn reversed(&self) -> Self {
        Self {
            curves: self
                .curves
                .iter()
                .rev()
                .map(|c| WireCurve {
                    pcurve: c.pcurve.clone(),
                    reversed: !c.reversed,
                })
                .collect(),
            closed: self.closed,
        }
    }

    /// How far each curve's start, where the wire enters it, is from the end of the curve before
    /// it, which joining allowed within its tolerance. An open wire's first curve has none before
    /// it, and its gap is zero.
    pub fn gaps(&self) -> Vec<f64> {
        let n = self.curves.len();
        (0..n)
            .map(|j| match (j, self.closed) {
                (0, false) => 0.,
                _ => (self.curves[j].ends()[0] - self.curves[(j + n - 1) % n].ends()[1]).length(),
            })
            .collect()
    }

    /// The area a closed wire encloses, with each gap closed by a straight segment, positive where
    /// it runs anticlockwise.
    pub fn signed_area(&self) -> f64 {
        let n = self.curves.len();
        let gaps = (0..n)
            .map(|j| {
                let [_, end] = self.curves[j].ends();
                end.perp_dot(self.curves[(j + 1) % n].ends()[0])
            })
            .sum::<f64>();
        self.curves.iter().map(WireCurve::swept).sum::<f64>() + gaps / 2.
    }

    /// A point inside the closed wire further than `tolerance` from it, and whether the wire runs
    /// anticlockwise round it; `None` where the wire encloses no such point.
    pub fn inside(&self, tolerance: f64) -> Option<(Point2, bool)> {
        let domain = self.domain();
        let p = domain.interior_point()?;
        match domain.placement(p, tolerance) {
            Placement::Inside(_) => Some((p.0, domain.winding(p) > 0)),
            Placement::On | Placement::Outside(_) => None,
        }
    }

    /// Whether `point` is inside the closed wire, by its curves themselves. A point on the wire
    /// is inside or not by rounding.
    pub fn contains(&self, point: Point2) -> bool {
        self.domain().locate(UVmm(point), 0.) == Location::Inside
    }

    /// The closed wire as the domain of a face with one loop.
    pub fn domain(&self) -> Domain {
        domain_of(&[self])
    }
}

/// The closed wires as the loops of one face's domain.
pub(crate) fn domain_of(wires: &[&Wire]) -> Domain {
    let mut edge = 0;
    let loops = wires
        .iter()
        .map(|w| DomainLoop {
            kind: LoopKind::Outer,
            coedges: w
                .curves
                .iter()
                .map(|c| {
                    edge += 1;
                    DomainCoedge {
                        kind: CoedgeKind::Edge {
                            edge: EdgeId(edge),
                            reversed: c.reversed,
                            range: None,
                        },
                        pcurve: c.pcurve.clone(),
                        start: DomainCovertex {
                            uv: c.ends()[0],
                            vertex: None,
                        },
                    }
                })
                .collect(),
        })
        .collect();
    Domain::new(loops)
}

/// The sketch's curves joined end to end where their ends are within `tolerance`, in any order and
/// either way round: chains that lead to an end no other curve meets as open wires, and the rest as
/// closed wires that touch at vertices without crossing. Wires are ordered by their first curve in
/// the sketch, and each runs that curve forwards; a closed wire starts with it.
pub fn wires(sketch: &Sketch, tolerance: f64) -> Result<Vec<Wire>, SketchError> {
    let (ids, curves): (Vec<_>, Vec<_>) = (0..sketch.entities.len())
        .map(|i| Ok(sketch.pcurve(EntityId(i))?.map(|p| (EntityId(i), p))))
        .filter_map(Result::transpose)
        .collect::<Result<Vec<_>, SketchError>>()?
        .into_iter()
        .unzip();
    if curves.is_empty() {
        return Err(SketchError::Empty);
    }
    joined(&curves, tolerance).map_err(|e| match e {
        SketchError::Short(EntityId(i)) => SketchError::Short(ids[i]),
        SketchError::NoWidth(EntityId(i)) => SketchError::NoWidth(ids[i]),
        e => e,
    })
}

/// The curves joined into wires as [`wires`] joins a sketch's; an error names a curve by its place
/// in `curves`.
pub(crate) fn joined(curves: &[Pcurve], tolerance: f64) -> Result<Vec<Wire>, SketchError> {
    if let Some(c) = curves.iter().find(|c| c.origin() != 0.) {
        return Err(golf_core::geometry::GeometryError::Start(c.origin()).into());
    }
    if let Some(c) = curves.iter().position(|c| c.span() <= tolerance) {
        return Err(SketchError::Short(EntityId(c)));
    }
    let split = graph::split(curves, tolerance)?;
    let wire = |halves: &[usize], closed: bool| Wire {
        curves: halves
            .iter()
            .map(|&h| WireCurve {
                pcurve: curves[h / 2].clone(),
                reversed: h % 2 == 1,
            })
            .collect(),
        closed,
    };
    let mut out = split
        .chains
        .iter()
        .map(|chain| (chain.iter().min().copied(), wire(chain, false)))
        .collect::<Vec<_>>();
    for mut halves in split.loops {
        // From the first curve, run forwards.
        let first = (0..halves.len())
            .min_by_key(|&i| halves[i] / 2)
            .unwrap_or_default();
        halves.rotate_left(first);
        if halves.first().is_some_and(|h| h % 2 == 1) {
            halves.reverse();
            halves.iter_mut().for_each(|h| *h ^= 1);
            halves.rotate_right(1);
        }
        let closed = halved(wire(&halves, true))?;
        if closed.inside(tolerance).is_none() {
            return Err(SketchError::NoWidth(EntityId(halves[0] / 2)));
        }
        out.push((halves.first().copied(), closed));
    }
    out.sort_by_key(|(first, _)| first.map(|h| h / 2));
    Ok(out.into_iter().map(|(_, w)| w).collect())
}

/// `wire`, or where it is one closed curve whose parameter does not run round once, such as a
/// spline that ends where it starts, that curve cut in two: at the spline's knot nearest the
/// middle of its parameter, or at that middle. Sweeps bound the face a lone curve sweeps by that
/// curve alone, which holds only for a curve that runs round once.
fn halved(wire: Wire) -> Result<Wire, SketchError> {
    let [c] = wire.curves.as_slice() else {
        return Ok(wire);
    };
    let span = c.pcurve.span();
    if c.pcurve.curve().period() == Some(span) {
        return Ok(wire);
    }
    // Cutting at a knot adds none, where a cut just beside one would add a span of almost no
    // width.
    let middle = match c.pcurve.curve() {
        Curve::Nurbs(n) => n
            .spline()
            .knots()
            .knots()
            .iter()
            .copied()
            .filter(|&k| 0. < k && k < span)
            .min_by(|a, b| (a - span / 2.).abs().total_cmp(&(b - span / 2.).abs())),
        _ => None,
    }
    .unwrap_or(span / 2.);
    let curves = [(0., middle), (middle, span)]
        .into_iter()
        .map(|(from, to)| {
            Ok(WireCurve {
                pcurve: c.pcurve.trimmed(from, to)?,
                reversed: c.reversed,
            })
        })
        .collect::<Result<Vec<_>, golf_core::geometry::GeometryError>>()?;
    let wire = Wire {
        curves,
        closed: true,
    };
    Ok(match c.reversed {
        false => wire,
        true => Wire {
            curves: wire.curves.into_iter().rev().collect(),
            closed: true,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shifted_pcurves_are_rejected_when_joining_wires() {
        let shifted = Pcurve::at_origin(
            Curve::Line(golf_core::geometry::Line::new(2.).expect("positive length")),
            golf_spaces::Rigid::IDENTITY,
            3.,
        )
        .expect("valid shifted pcurve");
        assert_eq!(
            joined(&[shifted], 1e-6).map(|_| ()),
            Err(SketchError::Geometry(
                golf_core::geometry::GeometryError::Start(3.)
            ))
        );
    }
}
