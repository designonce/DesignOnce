/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_spaces::Vector3;

use super::fit::FitError;
use super::fit::FitOptions;
use super::fit::Fitted;
use super::fit::fit_pcurve;
use crate::geometry::Curve;
use crate::geometry::Isometry;
use crate::geometry::PlacedRef;
use crate::geometry::Surface;
use crate::geometry::UVmm;
use crate::geometry::Umm;

/// An edge's curve, and whether the loop runs along it backwards.
type EdgeUse<'a> = (PlacedRef<'a, Curve<Vector3>>, bool);

/// A pcurve for each edge of `loops`, on `surface`, which `isometry` places in the edges' frame.
/// Each edge comes with whether its loop runs along it from its end to its start.
///
/// Along a loop, each pcurve is moved by whole periods to start where the one before it ends, so
/// a seam edge used twice gets a pcurve on each side of the seam. Each loop after the first
/// starts in the period nearest the middle of the first.
pub fn fit_pcurves(
    surface: &Surface,
    isometry: &golf_spaces::Rigid<Isometry<3>>,
    loops: &[Vec<EdgeUse<'_>>],
    options: &FitOptions,
) -> Result<Vec<Vec<Fitted>>, FitError> {
    let mut middle = None;
    let mut fitted = Vec::with_capacity(loops.len());
    for edges in loops {
        let fits = fit_loop(surface, isometry, edges, middle, options)?;
        middle = middle.or_else(|| middle_of(&fits));
        fitted.push(fits);
    }
    Ok(fitted)
}

/// The pcurves of one loop, each moved by whole periods to start where the one before it ends.
/// The first starts in the period nearest `near`, where there is one.
fn fit_loop(
    surface: &Surface,
    isometry: &golf_spaces::Rigid<Isometry<3>>,
    edges: &[EdgeUse<'_>],
    near: Option<UVmm>,
    options: &FitOptions,
) -> Result<Vec<Fitted>, FitError> {
    let (fits, _) = edges.iter().try_fold(
        (Vec::with_capacity(edges.len()), near),
        |(mut fits, previous_end), &(edge, reversed)| {
            let mut fitted = fit_pcurve(surface, isometry, edge, options)?;
            let (start, end) = match reversed {
                false => (Umm(0.), Umm(edge.span())),
                true => (Umm(edge.span()), Umm(0.)),
            };
            if let Some(previous) = previous_end {
                let offset = fitted
                    .point(start)
                    .period_offset(previous, surface.periods());
                fitted
                    .pcurve
                    .translate(offset)
                    .map_err(crate::geometry::GeometryError::from)?;
            }
            let end = fitted.point(end);
            fits.push(fitted);
            Ok::<_, FitError>((fits, Some(end)))
        },
    )?;
    Ok(fits)
}

/// The middle of the box around the start, middle and end of each pcurve, or `None` for no
/// pcurves.
fn middle_of(fits: &[Fitted]) -> Option<UVmm> {
    if fits.is_empty() {
        return None;
    }
    let points = fits.iter().flat_map(|f| {
        let (lo, hi) = f.pcurve.domain();
        [lo.0, (lo.0 + hi.0) / 2., hi.0].map(|u| f.point(Umm(u)))
    });
    let (min, max) = points.fold(
        (
            golf_spaces::Point2::splat(f64::INFINITY),
            golf_spaces::Point2::splat(f64::NEG_INFINITY),
        ),
        |(min, max), p| (min.min(p.0), max.max(p.0)),
    );
    Some(UVmm(min.midpoint(max)))
}

#[cfg(test)]
mod tests {
    use core::f64::consts::FRAC_PI_2;
    use core::f64::consts::PI;

    use golf_spaces::Isometry3;
    use golf_spaces::Point3;
    use golf_spaces::Vector2;
    use golf_spaces::Vector3;
    use golf_spaces::real;

    use super::*;
    use crate::geometry::Circle;
    use crate::geometry::Curve;
    use crate::geometry::Cylinder;
    use crate::geometry::Line;
    use crate::geometry::isometry_from_axes;

    struct Edge {
        curve: Curve,
        isometry: Isometry<3>,
    }

    /// A face whose loops index into its own edges.
    struct Face {
        surface: Surface,
        edges: Vec<Edge>,
        /// Each use of an edge is its index and whether the loop runs along it backwards.
        loops: Vec<Vec<(usize, bool)>>,
    }

    impl Face {
        fn edge_loops(&self) -> Vec<Vec<EdgeUse<'_>>> {
            self.loops
                .iter()
                .map(|uses| {
                    uses.iter()
                        .map(|&(index, reversed)| {
                            let edge = &self.edges[index];
                            let view = crate::geometry::Placed::borrowing(
                                &edge.curve,
                                golf_spaces::Rigid::new(edge.isometry).expect("finite placement"),
                            );
                            (view, reversed)
                        })
                        .collect()
                })
                .collect()
        }

        fn fit(&self) -> Result<Vec<Vec<Fitted>>, FitError> {
            fit_pcurves(
                &self.surface,
                &golf_spaces::Rigid::IDENTITY,
                &self.edge_loops(),
                &FitOptions::default(),
            )
        }
    }

    /// The side of a cylinder of radius 1 and height 2, cut open along one seam edge at x = -1,
    /// with a hole in it around the angle -π/2.
    fn cylinder_band() -> Face {
        let circle_at = |z: f64| Edge {
            curve: Curve::Circle(Circle::full(1.).expect("radius is positive")),
            isometry: Isometry3::from_parts(
                Vector3::new(0., 0., z),
                real::rotation3(Vector3::Z, PI),
            ),
        };
        let seam = Edge {
            curve: Curve::Line(Line::new(2.).expect("the length is positive")),
            isometry: isometry_from_axes(Point3::new(-1., 0., 0.), Vector3::X, Vector3::Z)
                .expect("z is perpendicular to x"),
        };
        let (from, to) = (-FRAC_PI_2 - 0.2, -FRAC_PI_2 + 0.2);
        let hole_arc = |z: f64| Edge {
            curve: Curve::Circle(Circle::new(1., 0.4).expect("the arc is not zero")),
            isometry: Isometry3::from_parts(
                Vector3::new(0., 0., z),
                real::rotation3(Vector3::Z, from),
            ),
        };
        let hole_side = |angle: f64| Edge {
            curve: Curve::Line(Line::new(1.).expect("the length is positive")),
            isometry: isometry_from_axes(
                Point3::new(real::cos(angle), real::sin(angle), 0.5),
                Vector3::new(real::cos(angle), real::sin(angle), 0.),
                Vector3::Z,
            )
            .expect("z is perpendicular to the radius"),
        };
        Face {
            surface: Surface::Cylinder(Cylinder::new(1.).expect("radius is positive")),
            edges: vec![
                circle_at(0.),
                seam,
                circle_at(2.),
                hole_arc(0.5),
                hole_side(to),
                hole_arc(1.5),
                hole_side(from),
            ],
            loops: vec![
                vec![(0, false), (1, false), (2, true), (1, true)],
                vec![(3, false), (4, false), (5, true), (6, true)],
            ],
        }
    }

    #[test]
    fn seam_edge_gets_a_pcurve_on_each_side() {
        // One period apart: the loop goes up the seam at 3π and comes back down it at π.
        const EXPECTED_UP: Vector2 = Vector2::new(9.42477796076938, 0.);
        const EXPECTED_DOWN: Vector2 = Vector2::new(PI, 0.);
        let fits = cylinder_band()
            .fit()
            .expect("every edge lies on the cylinder");
        assert_eq!(fits[0][1].pcurve.isometry().translation(), EXPECTED_UP);
        assert_eq!(fits[0][3].pcurve.isometry().translation(), EXPECTED_DOWN);
    }

    #[test]
    fn hole_starts_inside_its_outline() {
        // The outline covers u from π to 3π, so the hole at -π/2 is moved to 3π/2.
        const EXPECTED_START: Vector2 = Vector2::new(4.5123889803846895, 0.5);
        let fits = cylinder_band()
            .fit()
            .expect("every edge lies on the cylinder");
        assert_eq!(fits[1][0].pcurve.isometry().translation(), EXPECTED_START);
    }
}
