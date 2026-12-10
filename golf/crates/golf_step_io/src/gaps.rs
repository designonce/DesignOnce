/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! How far an edge read from a file is from the faces it bounds, which can be more than the
//! file's tolerance says.

use golf_core::geometry::Curve;
use golf_core::geometry::PlacedRef;
use golf_core::geometry::ProjectError;
use golf_core::geometry::ProjectionRequest;
use golf_core::geometry::Surface;
use golf_core::geometry::UVmm;
use golf_core::geometry::Umm;
use golf_spaces::Point3;
use golf_spaces::Vector3;

/// Samples in each span between a NURBS edge's knots, where a curve fitted through points of a
/// surface can stray from it.
const SAMPLES_PER_SPAN: usize = 8;
/// Samples along an edge whose curve has no knots, at least.
const LEAST_SAMPLES: usize = 32;
/// How closely, as a share of the edge's tolerance, each sample's nearest point on a face is
/// found.
const PROJECTION_SHARE: f64 = 0.1;

/// The furthest an edge on `curve` over `range`, at `tolerance`, was found from the surfaces of the
/// faces that use it, at its samples, or `tolerance` where no sample is further; `None` where there
/// is no surface to measure against but meshes. Samples whose nearest point is not found are
/// skipped. Fails where a search for a nearest point examines more than `limit` parts of a surface.
pub(crate) fn face_gap<'a>(
    curve: PlacedRef<'_, Curve<Vector3>>,
    range: (Umm, Umm),
    tolerance: f64,
    surfaces: impl IntoIterator<Item = PlacedRef<'a, Surface>>,
    limit: usize,
) -> Result<Option<f64>, ProjectError> {
    let params = samples(curve.geometry, range);
    let precision = PROJECTION_SHARE * tolerance;
    let mut furthest = None;
    for surface in surfaces {
        if matches!(surface.geometry, Surface::Mesh(_)) {
            continue;
        }
        let mut hint = None;
        let mut largest = furthest.unwrap_or(tolerance);
        let mut samples = params
            .iter()
            .filter_map(|&t| {
                let local = surface
                    .isometry
                    .inverse_transform_point(curve.isometry * curve.geometry.point(Umm(t)));
                let uv = match witness(surface.geometry, &local, hint, precision, limit) {
                    Ok(uv) => uv?,
                    Err(e) => return Some(Err(e)),
                };
                hint = Some(uv);
                let upper = surface.geometry.point(uv).distance(local);
                (upper > largest).then_some(Ok((upper, local, uv)))
            })
            .collect::<Result<Vec<_>, _>>()?;
        // Each witness bounds the nearest distance from above. Once the next bound is
        // below the largest measured gap, the remaining samples cannot raise the tolerance.
        samples.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
        for (upper, local, uv) in samples {
            if upper <= largest {
                break;
            }
            let request = ProjectionRequest::Distance(precision);
            let gap = match surface
                .geometry
                .project_for_limited(&local, Some(uv), request, limit)
            {
                Ok(on) => upper.min(surface.geometry.point(on).distance(local)),
                Err(e @ ProjectError::SearchLimit(_)) => return Err(e),
                Err(_) => upper,
            };
            largest = largest.max(gap);
        }
        furthest = Some(largest);
    }
    Ok(furthest)
}

/// The parameters at which an edge over `range` of `curve` is sampled: 8 in each span between a
/// NURBS curve's knots, otherwise 32 evenly, and its end.
fn samples(curve: &Curve, (from, to): (Umm, Umm)) -> Vec<f64> {
    let (from, to) = (from.0, to.0);
    let spans = match curve {
        Curve::Nurbs(n) => [from]
            .into_iter()
            .chain(
                n.spline()
                    .knots()
                    .breakpoints()
                    .filter(|&k| k > from && k < to),
            )
            .chain([to])
            .collect::<Vec<_>>(),
        _ => vec![from, to],
    };
    let each = match curve {
        Curve::Nurbs(_) => SAMPLES_PER_SPAN,
        _ => LEAST_SAMPLES,
    };
    spans
        .windows(2)
        .flat_map(|w| (0..each).map(move |k| w[0] + (w[1] - w[0]) * k as f64 / each as f64))
        .chain([to])
        .collect()
}

/// A projected point on the surface, using any longitude where the distance is independent of it;
/// `None` where the search does not settle.
fn witness(
    surface: &Surface,
    p: &Point3,
    hint: Option<UVmm>,
    precision: f64,
    limit: usize,
) -> Result<Option<UVmm>, ProjectError> {
    let project = |hint| match surface.project_within_limited(p, hint, precision, limit) {
        Err(ProjectError::Unsettled) => {
            surface.project_for_limited(p, hint, ProjectionRequest::Distance(precision), limit)
        }
        result => result,
    };
    match project(hint) {
        Ok(uv) => Ok(Some(uv)),
        Err(ProjectError::Ambiguous) => match project(Some(UVmm::new(0., 0.))) {
            Ok(uv) => Ok(Some(uv)),
            Err(e @ ProjectError::SearchLimit(_)) => Err(e),
            Err(_) => Ok(None),
        },
        Err(ProjectError::Unsettled) => Ok(None),
        Err(e @ ProjectError::SearchLimit(_)) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use golf_core::geometry::Circle;
    use golf_core::geometry::Cylinder;
    use golf_core::geometry::Line;
    use golf_core::geometry::Placed;
    use golf_core::geometry::Plane;
    use golf_spaces::real;

    use super::*;

    /// The tolerance the file gives every record.
    const FILE: f64 = 1e-5;
    /// How far the arc's middle is above the plane.
    const SAGITTA: f64 = 1e-3;
    /// How near a gap found must be to the true one: the furthest point is sampled, so the two
    /// differ by rounding.
    const ROUNDING: f64 = 1e-9;

    fn line(a: Point3, b: Point3) -> Placed<Curve<Vector3>> {
        let (line, isometry) = Line::between(&a, &b).expect("apart");
        Placed::new(
            Curve::Line(line),
            golf_spaces::Rigid::new(isometry).expect("finite fixture placement"),
        )
    }

    /// How far `curve`, over the whole of it, is from `surface` in its standard position.
    fn gap(curve: &Placed<Curve<Vector3>>, surface: Surface) -> Option<f64> {
        let surface = Placed::new(surface, golf_spaces::Rigid::IDENTITY);
        let range = (Umm(0.), Umm(curve.geometry.span()));
        face_gap(
            curve.as_ref(),
            range,
            FILE,
            [surface.as_ref()],
            golf_core::geometry::SEARCH_LIMIT,
        )
        .expect("the search ends within its limit")
    }

    #[test]
    fn an_edge_further_from_its_face_than_the_file_says_is_found_that_far_from_it() {
        // An arc in the plane x = 1 from (1, 0, 0) to (1, 1, 0), rising 1e-3 above the plane
        // z = 0 between its ends, which are on it; and a line in the plane.
        let (start, end) = (Point3::new(1., 0., 0.), Point3::new(1., 1., 0.));
        let radius = (0.25 + SAGITTA * SAGITTA) / (2. * SAGITTA);
        let centre = Point3::new(1., 0.5, SAGITTA - radius);
        let towards = (start - centre).cross(Vector3::X).normalize();
        let half = real::asin(0.5 / radius);
        let (arc, isometry) =
            Circle::from_centre(&centre, &start, &towards, 2. * half * radius).expect("an arc");
        let arc = Placed::new(
            Curve::Circle(arc),
            golf_spaces::Rigid::new(isometry).expect("finite fixture placement"),
        );
        let span = arc.geometry.span();
        let arc_end: Point3 = arc.isometry * arc.geometry.point(Umm(span));
        assert!((arc_end - end).length() <= ROUNDING);
        let found = gap(&arc, Surface::Plane(Plane)).expect("the plane");
        assert!((found - SAGITTA).abs() <= ROUNDING, "{found}");
        let on = gap(&line(Point3::new(0., 0., 0.), start), Surface::Plane(Plane));
        assert_eq!(on, Some(FILE));
    }

    #[test]
    fn a_planar_patch_within_the_edge_tolerance_needs_no_raise() {
        let linear = golf_core::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, false)
            .expect("linear knots");
        let quadratic = golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 1., 1., 1.], 2, false)
            .expect("quadratic knots");
        let points = [0., 1.]
            .into_iter()
            .flat_map(|x| [0., 0.125, 1.].map(|y| Point3::new(x, y, 0.)))
            .collect();
        let patch = golf_core::nurbs::SplineSurface::new(linear, quadratic, points, None)
            .expect("a regular planar patch");
        let surface = Surface::from(golf_core::geometry::NurbsSurface::new(patch));
        let height = FILE * (1. - 1e-10);
        let corners = [(0.1, 0.1), (0.9, 0.1), (0.9, 0.9), (0.1, 0.9)]
            .map(|(x, y)| Point3::new(x, y, height));
        (0..4).for_each(|i| {
            let edge = line(corners[i], corners[(i + 1) % 4]);
            assert_eq!(gap(&edge, surface.clone()), Some(FILE), "edge {i}");
        });
    }

    #[test]
    fn an_edge_along_a_cylinders_axis_is_a_radius_from_it() {
        // A cylinder of radius 1 about the z axis: its axis from z = 0 to 1, and a line along it.
        let cylinder = || Surface::Cylinder(Cylinder::new(1.).expect("a radius"));
        let axis = gap(
            &line(Point3::new(0., 0., 0.), Point3::new(0., 0., 1.)),
            cylinder(),
        );
        assert!(
            (axis.expect("the cylinder") - 1.).abs() <= ROUNDING,
            "{axis:?}"
        );
        let along = gap(
            &line(Point3::new(1., 0., 1.), Point3::new(1., 0., 0.)),
            cylinder(),
        );
        assert_eq!(along, Some(FILE));
    }

    #[test]
    fn an_edge_with_no_face_to_measure_against_has_no_gap() {
        let edge = line(Point3::new(0., 0., 0.), Point3::new(1., 0., 0.));
        let none = Vec::<PlacedRef<'_, Surface>>::new();
        let gap = face_gap(
            edge.as_ref(),
            (Umm(0.), Umm(1.)),
            FILE,
            none,
            golf_core::geometry::SEARCH_LIMIT,
        );
        assert_eq!(gap, Ok(None));
    }
}
