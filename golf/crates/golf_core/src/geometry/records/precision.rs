/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! How far apart things that should coincide were found to be.
//!
//! Each value is a distance in millimetres between two named things, found by measuring at
//! samples, so it is an estimate, never negative:
//!
//! | Value | Between | Kept by |
//! | --- | --- | --- |
//! | [`EdgePrecision::curve_to_vertex`] | an edge's curve, at each end of its range, and the vertex there | the edge record, from [`Edge::new`](crate::geometry::Edge::new) |
//! | [`CoedgePrecision::curve_to_surface`] | an edge's curve, over its range, and the surface of a face that uses it | the face's [`FacePrepared`](crate::geometry::FacePrepared) |
//! | [`CoedgePrecision::pcurve_to_curve`] | a coedge's pcurve, raised onto the face's surface, and the edge's curve at the same parameter | as `curve_to_surface` |
//!
//! A face's coedge values are made with its domain. Where the domain fitted a coedge's pcurve over
//! the whole interval the edge's range covers, `curve_to_surface` is the furthest the curve was
//! found from the surface at the fit's samples, each found to the precision of the fit's target
//! rather than to 1e-9; otherwise it is measured by [`measure_coedge`] over the range. For a pcurve
//! the domain fitted, `pcurve_to_curve` is measured at [`SAMPLES`] parameters, against the pcurve
//! as fitted, before closing the domain moves it onto its covertices, splits it at period cuts or
//! leaves out a seam. The two are not made consistent with [`CoedgePrecision::ordered`], which
//! applies only to values from the same samples.
//!
//! A coedge value is `None` where it was not measured or could not be; a reader then takes the
//! edge's tolerance.

use golf_spaces::Point3;
use golf_spaces::Vector3;

use crate::geometry::Pcurve;
use crate::geometry::PlacedRef;
use crate::geometry::SpaceCurveRef;
use crate::geometry::Surface;
use crate::geometry::UVmm;
use crate::geometry::Umm;

/// Parameters, evenly spaced over an edge's range with both ends, at which [`measure_coedge`]
/// measures.
pub const SAMPLES: usize = 33;

/// How closely each sample's nearest point on a surface is found, in millimetres.
const PROJECTION: f64 = 1e-9;

/// What was measured between an edge's curve and its vertices, in millimetres.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EdgePrecision {
    /// From the curve's point at the start of the range to the first vertex, and from its point at
    /// the end of the range to the second.
    pub curve_to_vertex: [f64; 2],
}

impl EdgePrecision {
    /// The two distances for a curve whose range ends at `ends` and vertices at `vertices`.
    pub fn between(ends: [Point3; 2], vertices: [Point3; 2]) -> Self {
        Self {
            curve_to_vertex: [0, 1].map(|k| (ends[k] - vertices[k]).length()),
        }
    }
}

/// Trim-to-edge strip samples in surface coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StripSamples {
    /// Sum of oriented strip elements, in square millimetres.
    pub vector: Vector3,
    /// Sum of strip element magnitudes, in square millimetres.
    pub area: f64,
}

/// What was measured between an edge and a face that uses it, in millimetres.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CoedgePrecision {
    /// The furthest the edge's curve was found from the face's surface over the edge's range.
    pub curve_to_surface: Option<f64>,
    /// The furthest the coedge's pcurve, raised onto the surface, was found from the edge's curve
    /// at the same parameter. `None` where there is no pcurve.
    pub pcurve_to_curve: Option<f64>,
    /// Whether these values were measured, so that a `None` is one that could not be.
    pub measured: bool,
    /// The trim strip in surface coordinates, before closing the domain.
    pub strip: Option<StripSamples>,
}

impl CoedgePrecision {
    /// Not measured.
    pub const UNKNOWN: Self = Self {
        curve_to_surface: None,
        pcurve_to_curve: None,
        measured: false,
        strip: None,
    };

    /// With `pcurve_to_curve` at least `curve_to_surface` where both are known: a pcurve lies on
    /// the surface, so it is no nearer the curve than the surface is.
    pub fn ordered(self) -> Self {
        Self {
            pcurve_to_curve: self
                .pcurve_to_curve
                .map(|p| self.curve_to_surface.map_or(p, |s| p.max(s))),
            ..self
        }
    }
}

/// The edge's curve, placed in the part, over `range`, measured against `surface`, placed, at
/// [`SAMPLES`] evenly spaced parameters, and `pcurve`, where given, raised onto the surface at the
/// same parameters. A value is `None` where any of its samples is not found or not finite. A curve
/// that lies on `surface` by construction is zero from it.
pub fn measure_coedge(
    curve: SpaceCurveRef<'_>,
    range: (Umm, Umm),
    surface: PlacedRef<'_, Surface>,
    pcurve: Option<&Pcurve>,
) -> CoedgePrecision {
    let on_surface = matches!(curve, SpaceCurveRef::OnSurface { surface: own, .. }
        if own.same_geometry(&surface));
    if on_surface && pcurve.is_none() {
        return CoedgePrecision {
            curve_to_surface: Some(0.),
            pcurve_to_curve: None,
            measured: true,
            strip: None,
        };
    }
    let mut hint: Option<UVmm> = None;
    let mut to_surface = Some(0.);
    let strip = strip_samples(range, surface.geometry, pcurve, |u| {
        let local = surface.isometry.inverse_transform_point(curve.point(u));
        if !on_surface {
            to_surface = to_surface.and_then(|most| {
                let uv = surface
                    .geometry
                    .project_within(&local, hint, PROJECTION)
                    .ok()?;
                hint = Some(uv);
                let gap = surface.geometry.point(uv).distance(local);
                gap.is_finite().then_some(f64::max(most, gap))
            });
        }
        local
    });
    let (pcurve_to_curve, strip) = strip.unzip();
    CoedgePrecision {
        curve_to_surface: to_surface,
        pcurve_to_curve,
        strip,
        measured: true,
    }
    .ordered()
}

/// Largest sampled gap and strip area before closure. Calls `edge` at every sample even without a
/// trim.
pub(in crate::geometry) fn strip_samples(
    range: (Umm, Umm),
    surface: &Surface,
    pcurve: Option<&Pcurve>,
    edge: impl FnMut(Umm) -> Point3,
) -> Option<(f64, StripSamples)> {
    strip_samples_by(range, surface, |u| pcurve.map(|trim| trim.point(u)), edge)
}

/// [`strip_samples`] across ordered cut pieces covering `range`; `None` if empty or non-finite.
pub(in crate::geometry) fn strip_samples_pieces(
    range: (Umm, Umm),
    surface: &Surface,
    pieces: &[((f64, f64), &Pcurve)],
    edge: impl FnMut(Umm) -> Point3,
) -> Option<(f64, StripSamples)> {
    if pieces.is_empty() {
        return None;
    }
    strip_samples_by(
        range,
        surface,
        |u| {
            let (_, pcurve) = pieces
                .iter()
                .find(|&((_, hi), _)| u.0 <= *hi)
                .unwrap_or(&pieces[pieces.len() - 1]);
            Some(pcurve.point(u))
        },
        edge,
    )
}

fn strip_samples_by(
    range: (Umm, Umm),
    surface: &Surface,
    uv_at: impl Fn(Umm) -> Option<UVmm>,
    mut edge: impl FnMut(Umm) -> Point3,
) -> Option<(f64, StripSamples)> {
    let (from, to) = (range.0.0, range.1.0);
    let mut strip = StripSamples::default();
    let mut gap = 0_f64;
    let mut previous: Option<(Point3, Vector3)> = None;
    for k in 0..SAMPLES {
        let u = Umm(from + (to - from) * k as f64 / (SAMPLES - 1) as f64);
        let point = edge(u);
        if let Some(uv) = uv_at(u) {
            let offset = surface.point(uv) - point;
            let length = offset.length();
            if !length.is_finite() {
                gap = f64::INFINITY;
            }
            gap = gap.max(length);
            if let Some((start, start_offset)) = previous {
                let chord = point - start;
                let a = start_offset.cross(chord);
                let b = offset.cross(chord);
                strip.vector += (a + b) / 2.;
                strip.area += (a.length() + b.length()) / 2.;
            }
            previous = Some((point, offset));
        }
    }
    (previous.is_some() && gap.is_finite() && strip.area.is_finite() && strip.vector.is_finite())
        .then_some((gap, strip))
}

#[cfg(test)]
mod tests {
    use golf_spaces::Isometry2;
    use golf_spaces::Isometry3;
    use golf_spaces::Rotation3;
    use golf_spaces::Vector2;
    use golf_spaces::Vector3;

    use super::*;
    use crate::geometry::Curve;
    use crate::geometry::Line;
    use crate::geometry::Placed;
    use crate::geometry::Plane;

    /// The furthest a value may be from its closed form through rounding.
    const ROUNDING: f64 = 1e-12;

    /// A unit line along x from the origin, on the plane z = 0 where it is not moved.
    fn line() -> Curve<Vector3> {
        Curve::Line(Line::new(1.).expect("positive length"))
    }

    /// The line's pcurve on the plane, moved `aside` along y.
    fn pcurve(aside: f64) -> Pcurve {
        Pcurve::new(
            Curve::Line(Line::new(1.).expect("positive length")),
            golf_spaces::Rigid::new(Isometry2::new(Vector2::new(0., aside), 0.))
                .expect("finite pcurve placement"),
        )
    }

    fn measure(curve: SpaceCurveRef<'_>, to: f64, pcurve: Option<&Pcurve>) -> CoedgePrecision {
        let plane = Surface::Plane(Plane);
        measure_coedge(
            curve,
            (Umm(0.), Umm(to)),
            Placed::borrowing(&plane, golf_spaces::Rigid::IDENTITY),
            pcurve,
        )
    }

    fn near(value: Option<f64>, expected: f64) -> bool {
        value.is_some_and(|value| (value - expected).abs() <= ROUNDING)
    }

    #[test]
    fn strip_area_is_independent_of_edge_direction() {
        let plane = Surface::Plane(Plane);
        let trim = pcurve(0.);
        let sample = |range| {
            strip_samples(range, &plane, Some(&trim), |u| {
                let rise = (1. - (u.0 * (SAMPLES - 1) as f64)).max(0.);
                Point3::new(u.0, rise, 0.)
            })
            .expect("finite samples")
        };
        let (gap, forward) = sample((Umm(0.), Umm(1.)));
        let (back_gap, backward) = sample((Umm(1.), Umm(0.)));
        assert_eq!(gap, back_gap);
        assert_eq!(forward.vector, -backward.vector);
        assert_eq!(forward.area, backward.area);
        assert_eq!(forward.area, 0.5 / (SAMPLES - 1) as f64);
    }

    #[test]
    fn a_gap_between_adjacent_samples_contributes_no_strip() {
        let step = 1. / (SAMPLES - 1) as f64;
        let mid = step / 2.;
        let knots = crate::nurbs::KnotVector::new(vec![0., 0., mid, step, 1., 1.], 1, false)
            .expect("piecewise linear knots");
        let points = [(0., 0.), (mid, step), (step, 0.), (1., 0.)].map(|(x, y)| Vector2::new(x, y));
        let spline =
            crate::nurbs::NurbsCurve::new(knots, points.to_vec(), None).expect("linear spans");
        let trim = Pcurve::new(
            Curve::Nurbs(crate::geometry::NurbsCurve::new(spline).expect("finite trim")),
            golf_spaces::Rigid::IDENTITY,
        );
        let line = line();
        let curve = SpaceCurveRef::Free(Placed::borrowing(&line, golf_spaces::Rigid::IDENTITY));
        assert_eq!(trim.point(Umm(mid)).0.y, step);
        let measured = measure(curve, 1., Some(&trim));
        assert_eq!(measured.strip.expect("all samples measured").area, 0.);
    }

    #[test]
    fn a_line_on_a_plane_is_zero_from_it_and_from_its_pcurve() {
        let line = line();
        let curve = SpaceCurveRef::Free(Placed::borrowing(&line, golf_spaces::Rigid::IDENTITY));
        let value = measure(curve, 1., Some(&pcurve(0.)));
        assert!(value.measured);
        assert!(near(value.curve_to_surface, 0.), "{value:?}");
        assert!(near(value.pcurve_to_curve, 0.), "{value:?}");
    }

    #[test]
    fn a_line_above_a_plane_is_its_height_from_it_and_from_a_pcurve_below_it() {
        const HEIGHT: f64 = 1e-3;
        let line = line();
        let above = Isometry3::translation(0., 0., HEIGHT);
        let curve = SpaceCurveRef::Free(Placed::borrowing(
            &line,
            golf_spaces::Rigid::new(above).expect("finite placement"),
        ));
        let value = measure(curve, 1., Some(&pcurve(0.)));
        assert!(near(value.curve_to_surface, HEIGHT), "{value:?}");
        assert!(near(value.pcurve_to_curve, HEIGHT), "{value:?}");
    }

    #[test]
    fn a_tilted_line_is_measured_over_its_range_only() {
        const TILT: f64 = 1e-3;
        let line = line();
        let tilted =
            Isometry3::from_parts(Vector3::ZERO, Rotation3::from_axis_angle(Vector3::Y, -TILT));
        let curve = SpaceCurveRef::Free(Placed::borrowing(
            &line,
            golf_spaces::Rigid::new(tilted).expect("finite placement"),
        ));
        let value = measure(curve, 0.5, None);
        assert!(
            near(value.curve_to_surface, 0.5 * golf_spaces::real::sin(TILT)),
            "{value:?}"
        );
        assert_eq!(value.pcurve_to_curve, None);
    }

    #[test]
    fn a_pcurve_beside_a_curve_on_its_own_surface_is_measured() {
        let plane = Surface::Plane(Plane);
        let own = pcurve(0.);
        let placed = Placed::borrowing(&plane, golf_spaces::Rigid::IDENTITY);
        let curve = SpaceCurveRef::OnSurface {
            surface: placed,
            pcurve: &own,
            depth: 0,
            free: None,
        };
        let value = measure_coedge(curve, (Umm(0.), Umm(1.)), placed, Some(&pcurve(1.)));
        assert_eq!(value.curve_to_surface, Some(0.));
        assert!(near(value.pcurve_to_curve, 1.), "{value:?}");
    }

    #[test]
    fn an_on_surface_curve_with_no_pcurve_is_zero_from_its_own_surface() {
        let plane = Surface::Plane(Plane);
        let own = pcurve(0.);
        let placed = Placed::borrowing(&plane, golf_spaces::Rigid::IDENTITY);
        let curve = SpaceCurveRef::OnSurface {
            surface: placed,
            pcurve: &own,
            depth: 0,
            free: None,
        };
        let value = measure_coedge(curve, (Umm(0.), Umm(1.)), placed, None);
        assert_eq!(
            value,
            CoedgePrecision {
                curve_to_surface: Some(0.),
                pcurve_to_curve: None,
                measured: true,
                strip: None,
            }
        );
    }

    #[test]
    fn strip_samples_pieces_matches_whole_and_breaks_cut_ties_to_lower_piece() {
        const ASIDE: f64 = 0.25;
        const HIGHER_ASIDE: f64 = 0.75;
        let plane = Surface::Plane(Plane);
        let curve = line();
        let placed = Placed::borrowing(&curve, golf_spaces::Rigid::IDENTITY);
        let whole = pcurve(ASIDE);
        let first = whole.piece(0., 0.5).expect("first half");
        let second = whole.piece(0.5, 1.).expect("second half");

        let expected = strip_samples((Umm(0.), Umm(1.)), &plane, Some(&whole), |u| {
            placed.point(u)
        });
        let from_pieces = strip_samples_pieces(
            (Umm(0.), Umm(1.)),
            &plane,
            &[((0., 0.5), &first), ((0.5, 1.), &second)],
            |u| placed.point(u),
        );
        assert_eq!(from_pieces, expected);
        assert_eq!(
            strip_samples_pieces((Umm(0.), Umm(1.)), &plane, &[], |u| placed.point(u)),
            None
        );

        // At exact sample parameter u = 0.5 (sample index 16 of 33), `u <= hi` selects the lower
        // piece: displacing only the upper piece leaves u = 0.5 evaluated on the lower piece,
        // while points strictly above 0.5 measure the upper piece.
        let displaced_upper = pcurve(HIGHER_ASIDE).piece(0.5, 1.).expect("upper half");
        let tie_check = strip_samples_pieces(
            (Umm(0.), Umm(0.5)),
            &plane,
            &[((0., 0.5), &first), ((0.5, 1.), &displaced_upper)],
            |u| placed.point(u),
        )
        .map(|(gap, _)| gap);
        assert!(near(tie_check, ASIDE), "{tie_check:?}");
        let full_displaced = strip_samples_pieces(
            (Umm(0.), Umm(1.)),
            &plane,
            &[((0., 0.5), &first), ((0.5, 1.), &displaced_upper)],
            |u| placed.point(u),
        )
        .map(|(gap, _)| gap);
        assert!(near(full_displaced, HIGHER_ASIDE), "{full_displaced:?}");
    }
}
