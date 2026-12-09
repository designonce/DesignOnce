/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! The face-domain part of the contract in src/geometry/CONTRACT.md.

use core::f64::consts::PI;

use golf_core::geometry::Circle;
use golf_core::geometry::Curve;
use golf_core::geometry::Cylinder;
use golf_core::geometry::DomainEdge;
use golf_core::geometry::DomainOptions;
use golf_core::geometry::DomainReport;
use golf_core::geometry::EdgeId;
use golf_core::geometry::FitOptions;
use golf_core::geometry::Limit;
use golf_core::geometry::Location;
use golf_core::geometry::LoopKind;
use golf_core::geometry::MEASURE_AGREEMENT;
use golf_core::geometry::Pcurve;
use golf_core::geometry::Plane;
use golf_core::geometry::Sphere;
use golf_core::geometry::Surface;
use golf_core::geometry::UVmm;
use golf_core::geometry::Umm;
use golf_core::geometry::VertexId;
use golf_core::geometry::area;
use golf_core::geometry::centre;
use golf_core::geometry::face_domain;
use golf_spaces::Isometry2;
use golf_spaces::Isometry3;
use golf_spaces::Point3;
use golf_spaces::Vector3;

const RADIUS: f64 = 3.;
const HEIGHT: f64 = 3.;
/// How near an angle worked out from a face's parameters must be to its closed form, in radians.
const ANGLE_ROUNDING: f64 = 1e-15;
/// How near the search for a face's furthest points comes to them, in millimetres.
const SEARCH_PRECISION: f64 = 1e-12;

fn options() -> DomainOptions {
    DomainOptions {
        fit: FitOptions::default(),
        tolerance: 1e-8,
    }
}

/// Whether `actual` is within `relative` of `expected`, relative to it.
fn close_to(actual: f64, expected: f64, relative: f64) -> bool {
    (actual - expected).abs() <= relative * expected.abs()
}

struct Band {
    circle: Curve<Vector3>,
    surface: Surface,
}

impl Band {
    fn new() -> Self {
        Band {
            circle: Curve::Circle(Circle::full(RADIUS).expect("the radius is positive")),
            surface: Surface::Cylinder(Cylinder::new(RADIUS).expect("the radius is positive")),
        }
    }

    fn edge(&self, i: usize, reversed: bool) -> DomainEdge<'_> {
        DomainEdge {
            edge: EdgeId(i as u64),
            view: Some(golf_core::geometry::Placed::borrowing(
                &self.circle,
                golf_spaces::Rigid::new(Isometry3::translation(0., 0., [0., HEIGHT][i]))
                    .expect("finite placement"),
            )),
            reversed,
            range: (Umm(0.), Umm(self.circle.span())),
            ends: [VertexId(i as u64); 2],
            known: None,
            tolerance: 0.,
            points: None,
        }
    }
}

#[test]
fn a_band_round_a_cylinder_closes_in_one_period_with_no_seam_edge() {
    let band = Band::new();
    let loops = vec![vec![band.edge(0, false)], vec![band.edge(1, true)]];
    let (domain, report) = face_domain(
        &band.surface,
        &golf_spaces::Rigid::IDENTITY,
        true,
        &loops,
        &options(),
    )
    .expect("the band closes");
    assert_eq!(report.fitted, 2);
    assert_eq!(domain.loops().len(), 1);
    assert_eq!(domain.loops()[0].kind, LoopKind::Outer);
    let periods = domain
        .limits()
        .filter(|l| matches!(l, Limit::Period { .. }))
        .count();
    assert_eq!(periods, 2);
    assert!(domain.wraps(0) && !domain.wraps(1));
    assert!(close_to(
        area(&band.surface, &domain),
        2. * PI * RADIUS * HEIGHT,
        1e-9
    ));
    let middle =
        centre(&band.surface, &golf_spaces::Rigid::IDENTITY, &domain).expect("the band has area");
    assert!((middle - Point3::new(0., 0., HEIGHT / 2.)).length() <= 1e-9);
    let mut empty = golf_core::geometry::Domain::new(Vec::new());
    assert_eq!(area(&band.surface, &empty), 0.);
    assert_eq!(
        centre(&band.surface, &golf_spaces::Rigid::IDENTITY, &empty),
        None
    );
    assert_eq!(
        empty.restore_cache(domain.snapshot_cache()),
        Err(golf_core::geometry::ContextError::Inconsistent)
    );
    let own = empty.snapshot_cache();
    assert_eq!(empty.restore_cache(own), Ok(()));
}

#[test]
fn each_pcurve_targets_ten_percent_of_its_own_edges_uncertainty() {
    const LOOSE_TARGET: f64 = 1e-4;
    let band = Band::new();
    let fit = FitOptions::default().tolerance;
    let (loose, tight) = (1e-3, fit / 100.);
    let loops = vec![
        vec![DomainEdge {
            tolerance: loose,
            ..band.edge(0, false)
        }],
        vec![DomainEdge {
            tolerance: tight,
            ..band.edge(1, true)
        }],
    ];
    let (_, report) = face_domain(
        &band.surface,
        &golf_spaces::Rigid::IDENTITY,
        true,
        &loops,
        &options(),
    )
    .expect("the band closes");
    let requested = report
        .record
        .events()
        .filter(|e| e.what == "pcurve fitted")
        .map(|e| e.requested)
        .collect::<Vec<_>>();
    assert_eq!(requested, [Some(LOOSE_TARGET), Some(fit)]);
}

#[test]
fn edges_covering_parts_of_one_curve_bound_the_face_by_their_ranges() {
    let band = Band::new();
    let half = band.circle.span() / 2.;
    // The bottom circle as two edges on one curve, meeting at a second vertex half way round.
    let piece = |range: (f64, f64), ends: [u64; 2]| DomainEdge {
        edge: EdgeId(ends[0] + 10),
        view: Some(golf_core::geometry::Placed::borrowing(
            &band.circle,
            golf_spaces::Rigid::IDENTITY,
        )),
        reversed: false,
        range: (Umm(range.0), Umm(range.1)),
        ends: ends.map(VertexId),
        known: None,
        tolerance: 0.,
        points: None,
    };
    let loops = vec![
        vec![piece((0., half), [0, 2]), piece((half, 2. * half), [2, 0])],
        vec![band.edge(1, true)],
    ];
    let (domain, _) = face_domain(
        &band.surface,
        &golf_spaces::Rigid::IDENTITY,
        true,
        &loops,
        &options(),
    )
    .expect("the band closes");
    assert!(close_to(
        area(&band.surface, &domain),
        2. * PI * RADIUS * HEIGHT,
        1e-9
    ));
}

#[test]
fn a_disc_s_area_and_centre_come_from_its_boundary() {
    let circle = Curve::Circle(Circle::full(RADIUS).expect("the radius is positive"));
    let isometry = Isometry3::translation(1., 2., 3.);
    let loops = vec![vec![DomainEdge {
        edge: EdgeId(0),
        view: Some(golf_core::geometry::Placed::borrowing(
            &circle,
            golf_spaces::Rigid::IDENTITY,
        )),
        reversed: false,
        range: (Umm(0.), Umm(circle.span())),
        ends: [VertexId(0); 2],
        known: None,
        tolerance: 0.,
        points: None,
    }]];
    let plane = Surface::Plane(Plane);
    let (domain, _) = face_domain(
        &plane,
        &golf_spaces::Rigid::IDENTITY,
        true,
        &loops,
        &options(),
    )
    .expect("the disc closes");
    assert!(close_to(area(&plane, &domain), PI * RADIUS * RADIUS, 1e-12));
    let middle = centre(
        &plane,
        &golf_spaces::Rigid::new(isometry).expect("finite placement"),
        &domain,
    )
    .expect("the disc has area");
    assert!((middle - Point3::new(1., 2., 3.)).length() <= 1e-12);
    // Between two of the circle's samples, where their chord passes inside the circle: a point just
    // inside the circle is beyond the chord, but is still in the disc.
    let between = PI / 32.;
    for (r, expected) in [
        (RADIUS - 1e-4, Location::Inside),
        (RADIUS + 1e-4, Location::Outside),
        (RADIUS, Location::On),
    ] {
        let uv = UVmm::new(r * between.cos(), r * between.sin());
        assert_eq!(domain.locate(uv, 1e-9), expected, "{r}");
    }
}

#[test]
fn a_point_of_a_band_is_inside_and_one_past_it_is_outside() {
    let band = Band::new();
    let loops = vec![vec![band.edge(0, false)], vec![band.edge(1, true)]];
    let (domain, _) = face_domain(
        &band.surface,
        &golf_spaces::Rigid::IDENTITY,
        true,
        &loops,
        &options(),
    )
    .expect("the band closes");
    let u = domain.loops()[0].coedges[0].start.uv.x + 1.;
    assert_eq!(domain.locate(UVmm::new(u, 1.), 1e-9), Location::Inside);
    assert_eq!(
        domain.locate(UVmm::new(u, HEIGHT + 1.), 1e-9),
        Location::Outside
    );
    assert_eq!(domain.locate(UVmm::new(u, 0.), 1e-9), Location::On);
}

/// A cylinder's side between the band's two circles, cut along a line from the bottom circle's
/// start to the top one's: the loop runs round the bottom, up the line, back round the top and
/// down the line again.
struct Side {
    band: Band,
    line: Curve<Vector3>,
    placement: Isometry3,
}

impl Side {
    fn new() -> Self {
        let (line, placement) = golf_core::geometry::Line::between(
            &Point3::new(RADIUS, 0., 0.),
            &Point3::new(RADIUS, 0., HEIGHT),
        )
        .expect("the ends are apart");
        Side {
            band: Band::new(),
            line: Curve::Line(line),
            placement,
        }
    }

    fn line(&self, reversed: bool) -> DomainEdge<'_> {
        DomainEdge {
            edge: EdgeId(2),
            view: Some(golf_core::geometry::Placed::borrowing(
                &self.line,
                golf_spaces::Rigid::new(self.placement).expect("valid test placement"),
            )),
            reversed,
            range: (Umm(0.), Umm(self.line.span())),
            ends: [VertexId(0), VertexId(1)],
            known: None,
            tolerance: 0.,
            points: None,
        }
    }

    fn loop_(&self) -> Vec<DomainEdge<'_>> {
        vec![
            self.band.edge(0, false),
            self.line(false),
            self.band.edge(1, true),
            self.line(true),
        ]
    }

    fn domain(&self, loops: &[Vec<DomainEdge<'_>>]) -> (golf_core::geometry::Domain, DomainReport) {
        face_domain(
            &self.band.surface,
            &golf_spaces::Rigid::IDENTITY,
            true,
            loops,
            &options(),
        )
        .expect("the side closes")
    }
}

#[test]
fn a_seam_used_twice_is_reported_for_each_use_and_left_out() {
    let side = Side::new();
    let (domain, report) = side.domain(&[side.loop_()]);
    assert_eq!(report.fitted, 4);
    assert_eq!(report.seams, [EdgeId(2)]);
    let fitted = report
        .record
        .events()
        .filter(|e| e.what == "pcurve fitted")
        .count();
    assert_eq!(fitted, 4);
    assert!(
        domain
            .loops()
            .iter()
            .flat_map(|l| &l.coedges)
            .all(|c| c.edge() != Some(EdgeId(2)))
    );
    assert!(close_to(
        area(&side.band.surface, &domain),
        2. * PI * RADIUS * HEIGHT,
        1e-9
    ));
}

#[test]
fn a_seam_with_one_use_supplied_fits_only_the_other() {
    let side = Side::new();
    let (first, _) = side.domain(&[side.loop_()]);
    let bottom = first.loops()[0]
        .coedges
        .iter()
        .find(|c| c.edge() == Some(EdgeId(0)))
        .map(|c| c.pcurve.clone())
        .expect("the bottom circle is in the domain");
    let up = straight((0., 0.), (0., HEIGHT));
    let mut edges = side.loop_();
    edges[0].known = Some(&bottom);
    edges[1].known = Some(&up);
    let (domain, report) = side.domain(&[edges]);
    assert_eq!(report.fitted, 2);
    assert_eq!(report.seams, [EdgeId(2)]);
    assert!(close_to(
        area(&side.band.surface, &domain),
        2. * PI * RADIUS * HEIGHT,
        1e-9
    ));
}

#[test]
fn a_known_pcurve_is_kept_and_only_the_others_fitted() {
    let band = Band::new();
    let first = vec![vec![band.edge(0, false)], vec![band.edge(1, true)]];
    let (fitted, _) = face_domain(
        &band.surface,
        &golf_spaces::Rigid::IDENTITY,
        true,
        &first,
        &options(),
    )
    .expect("the band closes");
    let known = fitted.loops()[0]
        .coedges
        .iter()
        .find(|c| c.edge() == Some(EdgeId(0)))
        .map(|c| c.pcurve.clone())
        .expect("the bottom circle is in the loop");
    let mut bottom = band.edge(0, false);
    bottom.known = Some(&known);
    let loops = vec![vec![bottom], vec![band.edge(1, true)]];
    let (_, report) = face_domain(
        &band.surface,
        &golf_spaces::Rigid::IDENTITY,
        true,
        &loops,
        &options(),
    )
    .expect("the band closes");
    assert_eq!(report.fitted, 1);
}

#[test]
fn a_whole_sphere_is_bounded_by_its_two_poles() {
    let sphere = Surface::Sphere(Sphere::new(2.).expect("the radius is positive"));
    let (domain, _) = face_domain(
        &sphere,
        &golf_spaces::Rigid::IDENTITY,
        true,
        &[],
        &options(),
    )
    .expect("a whole sphere closes");
    let poles = domain
        .limits()
        .filter_map(|l| match l {
            Limit::Singularity { at, .. } => Some(at),
            Limit::Period { .. } => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(poles, vec![-PI, PI]);
    assert!(domain.wraps(0) && !domain.wraps(1));
    assert!(close_to(area(&sphere, &domain), 4. * PI * 4., 1e-9));
}

/// Whether `inner` lies inside `outer`.
fn holds(outer: &golf_bvh::Aabb<Vector3>, inner: &golf_bvh::Aabb<Vector3>) -> bool {
    (0..3).all(|k| outer.min[k] <= inner.min[k] && inner.max[k] <= outer.max[k])
}

#[test]
fn a_face_s_box_holds_every_point_of_the_face_and_its_tight_box() {
    let band = Band::new();
    let loops = vec![vec![band.edge(0, false)], vec![band.edge(1, true)]];
    let (domain, _) = face_domain(
        &band.surface,
        &golf_spaces::Rigid::IDENTITY,
        true,
        &loops,
        &options(),
    )
    .expect("the band closes");
    let sphere = Surface::Sphere(Sphere::new(2.).expect("the radius is positive"));
    let (whole, _) = face_domain(
        &sphere,
        &golf_spaces::Rigid::IDENTITY,
        true,
        &[],
        &options(),
    )
    .expect("a whole sphere closes");
    // Points of each face on a grid far finer than either box's: the band's u is its length round,
    // the sphere's its angles times its radius.
    let steps = 257;
    for (surface, domain, (u, v)) in [
        (
            &band.surface,
            &domain,
            ((0., 2. * PI * RADIUS), (0., HEIGHT)),
        ),
        (&sphere, &whole, ((-2. * PI, 2. * PI), (-PI, PI))),
    ] {
        let bounds =
            golf_core::geometry::face_bounds(surface, golf_spaces::Rigid::IDENTITY, domain);
        let tight = golf_core::geometry::tight_face_bounds(
            surface,
            &golf_spaces::Rigid::IDENTITY,
            domain,
            &|_| None,
        );
        assert!(holds(&bounds, &tight), "{bounds:?} against {tight:?}");
        for i in 0..=steps {
            for j in 0..=steps {
                let uv = UVmm::new(
                    u.0 + (u.1 - u.0) * i as f64 / steps as f64,
                    v.0 + (v.1 - v.0) * j as f64 / steps as f64,
                );
                if domain.locate(uv, 0.) == Location::Outside {
                    continue;
                }
                let p = surface.point(uv);
                assert!(holds(&bounds, &golf_bvh::Aabb { min: p, max: p }), "{p:?}");
            }
        }
    }
}

/// A domain of one loop of pcurves the face's construction gives, each an edge of its own between
/// corners `0..n`.
fn known_loop(pcurves: &[golf_core::geometry::Pcurve]) -> golf_core::geometry::Domain {
    known_loops(&[pcurves])
}

/// A domain of loops of pcurves the face's construction gives, each pcurve an edge of its own and
/// each loop between corners of its own.
fn known_loops(loops: &[&[golf_core::geometry::Pcurve]]) -> golf_core::geometry::Domain {
    domain_of(loops).expect("the loops close")
}

/// [`known_loops`], or why the loops do not make a domain.
fn domain_of(
    loops: &[&[golf_core::geometry::Pcurve]],
) -> Result<golf_core::geometry::Domain, golf_core::geometry::DomainError> {
    domain_on(&Surface::Plane(Plane), loops)
}

/// The domain of a face on `surface` of loops of known pcurves, each loop's ends joined.
fn domain_on(
    surface: &Surface,
    loops: &[&[golf_core::geometry::Pcurve]],
) -> Result<golf_core::geometry::Domain, golf_core::geometry::DomainError> {
    let mut first = 0;
    let loops = loops
        .iter()
        .map(|pcurves| {
            let n = pcurves.len();
            let edges = pcurves
                .iter()
                .enumerate()
                .map(|(i, p)| DomainEdge {
                    edge: EdgeId((first + i) as u64),
                    view: None,
                    reversed: false,
                    range: (Umm(0.), Umm(p.span())),
                    ends: [
                        VertexId((first + i) as u64),
                        VertexId((first + (i + 1) % n) as u64),
                    ],
                    known: Some(p),
                    tolerance: 0.,
                    points: None,
                })
                .collect::<Vec<_>>();
            first += n;
            edges
        })
        .collect::<Vec<_>>();
    face_domain(
        surface,
        &golf_spaces::Rigid::IDENTITY,
        true,
        &loops,
        &options(),
    )
    .map(|(domain, _)| domain)
}

/// The straight pcurve from `a` to `b`.
fn straight(a: (f64, f64), b: (f64, f64)) -> golf_core::geometry::Pcurve {
    let (line, isometry) = golf_core::geometry::Line::between(
        &golf_spaces::Point2::new(a.0, a.1),
        &golf_spaces::Point2::new(b.0, b.1),
    )
    .expect("the ends are apart");
    golf_core::geometry::Pcurve::new(
        Curve::Line(line),
        golf_spaces::Rigid::new(isometry).expect("finite pcurve placement"),
    )
}

#[test]
fn enclosed_uses_the_box_centre_and_the_scale_before_placement() {
    let local = 2f64.powi(40);
    let corners = [(local, 0.), (local + 1., 0.), (local + 1., 1.), (local, 1.)];
    let sides: Vec<_> = (0..4)
        .map(|i| straight(corners[i], corners[(i + 1) % 4]))
        .collect();
    let face = golf_core::geometry::measure(
        &Surface::Plane(Plane),
        &golf_spaces::Rigid::new(Isometry3::translation(-local, 0., 2.)).expect("finite placement"),
        true,
        &known_loop(&sides),
        1e-10,
    );
    let bounds = golf_bvh::Aabb {
        min: Point3::new(0., 0., 2.),
        max: Point3::new(1., 1., 2.),
    };
    let enclosed = golf_core::geometry::FaceMeasure::enclosed([&face].into_iter(), Some(bounds));
    assert_eq!((enclosed.volume, enclosed.centre()), (0., None));
    // Unit vector area, half-diagonal radius and rounding of the placed origin.
    let expected = (golf_spaces::rounding::of(local + 0.5) + 0.5_f64.sqrt()) / 3.;
    assert!((enclosed.volume_error - expected).abs() <= golf_spaces::rounding::of(1.));
    assert!(
        golf_core::geometry::FaceMeasure::enclosed([&face].into_iter(), None)
            .volume_error
            .is_infinite()
    );
}

#[test]
fn curvature_needs_two_resolved_surface_directions() {
    let corners = [(0., 0.), (1., 0.), (1., 1.), (0., 1.)];
    let sides = (0..4)
        .map(|i| straight(corners[i], corners[(i + 1) % 4]))
        .collect::<Vec<_>>();
    let domain = known_loop(&sides);
    let bound = golf_spaces::rounding::of(1.).sqrt();
    for (slope, curvature) in [
        (bound / 2., None),
        (2. * bound, Some(golf_core::geometry::Curvature::Flat)),
    ] {
        let knots = golf_core::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, false)
            .expect("linear knots");
        let net = vec![
            Point3::ZERO,
            Point3::new(1., slope, 0.),
            Point3::X,
            Point3::new(2., slope, 0.),
        ];
        let patch = golf_core::nurbs::NurbsSurface::new(knots.clone(), knots, net, None)
            .expect("bilinear patch");
        let surface = Surface::Nurbs(Box::new(golf_core::geometry::NurbsSurface::new(patch)));
        assert_eq!(
            golf_core::geometry::curvature(&surface, true, &domain, 0.),
            curvature
        );
    }
}

#[test]
fn a_nurbs_faces_measures_agree_with_a_direct_integral_over_its_parameters() {
    // A bicubic patch bulging out of the plane, over its own parameters.
    let net = (0..4)
        .flat_map(|i| {
            (0..4).map(move |j| {
                let (u, v) = (f64::from(i), f64::from(j) * 2. / 3.);
                Point3::new(u, v, (u * 1.3).sin() + 0.4 * v * v - 0.2 * u * v)
            })
        })
        .collect::<Vec<_>>();
    let knots = |end: f64| {
        golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 0., end, end, end, end], 3, false)
            .expect("clamped cubic knots")
    };
    let nurbs = golf_core::nurbs::NurbsSurface::new(knots(3.), knots(2.), net, None)
        .expect("one point per control point");
    let (standard, _) =
        golf_core::geometry::NurbsSurface::standardised(nurbs).expect("the surface has size");
    let (lo, hi) = standard.nurbs().domain();
    let surface = Surface::Nurbs(Box::new(standard));
    let corners = [(lo.x, lo.y), (hi.x, lo.y), (hi.x, hi.y), (lo.x, hi.y)];
    let sides = (0..4)
        .map(|i| straight(corners[i], corners[(i + 1) % 4]))
        .collect::<Vec<_>>();
    let domain = known_loop(&sides);
    let measured = golf_core::geometry::measure(
        &surface,
        &golf_spaces::Rigid::IDENTITY,
        true,
        &domain,
        MEASURE_AGREEMENT,
    );
    assert!(measured.converged);
    // The same integrals straight over the rectangle, by Gauss–Legendre on a grid of cells.
    let (a, b) = ((3f64 / 5.).sqrt(), [5. / 9., 8. / 9., 5. / 9.]);
    let rule = [(-a, b[0]), (0., b[1]), (a, b[2])];
    let cells = 40;
    let mut direct = [0f64; 5];
    let (du, dv) = (
        (hi.x - lo.x) / f64::from(cells),
        (hi.y - lo.y) / f64::from(cells),
    );
    for i in 0..cells {
        for j in 0..cells {
            for &(x, wx) in &rule {
                for &(y, wy) in &rule {
                    let uv = UVmm::new(
                        lo.x + du * (f64::from(i) + (x + 1.) / 2.),
                        lo.y + dv * (f64::from(j) + (y + 1.) / 2.),
                    );
                    let [su, sv] = surface.derivatives(uv);
                    let n = su.cross(sv);
                    let p = surface.point(uv);
                    let w = wx * wy / 4. * du * dv;
                    let terms = [
                        n.length(),
                        p.dot(n) / 3.,
                        p.x * p.x * n.x / 2.,
                        p.y * p.y * n.y / 2.,
                        p.z * p.z * n.z / 2.,
                    ];
                    for k in 0..5 {
                        direct[k] += terms[k] * w;
                    }
                }
            }
        }
    }
    let ours = [
        measured.area,
        measured.volume,
        measured.moment.x,
        measured.moment.y,
        measured.moment.z,
    ];
    for k in 0..5 {
        assert!(
            (ours[k] - direct[k]).abs() <= INTEGRATED * direct[0].max(direct[k].abs()),
            "term {k}: {} against {}",
            ours[k],
            direct[k]
        );
    }
}

/// How near, relative to the area, the boundary integral and a direct one must agree.
const INTEGRATED: f64 = 1e-9;

#[test]
fn a_polyline_face_is_integrated_piece_by_piece_between_its_corners() {
    // Corners at irrational places, which no even steps along the loop would land on.
    let root2 = 2f64.sqrt();
    let corners = [
        golf_spaces::Point2::new(0., 0.),
        golf_spaces::Point2::new(1., 0.),
        golf_spaces::Point2::new(1.3, 0.7 * root2),
        golf_spaces::Point2::new(0.5, 1.9),
        golf_spaces::Point2::new(-0.2, 0.9 * 3f64.sqrt()),
        golf_spaces::Point2::new(0., 0.),
    ];
    let polygon = golf_core::geometry::Pcurve::new(
        Curve::Polyline(
            golf_core::geometry::Polyline::new(corners.to_vec()).expect("the corners are apart"),
        ),
        golf_spaces::Rigid::IDENTITY,
    );
    let domain = known_loop(std::slice::from_ref(&polygon));
    let measured = golf_core::geometry::measure(
        &Surface::Plane(Plane),
        &golf_spaces::Rigid::IDENTITY,
        true,
        &domain,
        MEASURE_AGREEMENT,
    );
    assert!(measured.converged);
    let shoelace = corners.windows(2).map(|w| w[0].perp_dot(w[1])).sum::<f64>() / 2.;
    assert!(
        (measured.area - shoelace).abs() <= ROUNDING * shoelace,
        "{} against {shoelace}",
        measured.area
    );
}

/// How near, relative to the area, a measure of a plane bounded by lines must be to its closed
/// form: rounding only, as one step of the rule is exact there.
const ROUNDING: f64 = 1e-14;

/// The lines round `corners` in order, back to the first.
fn path(corners: &[(f64, f64)]) -> Vec<golf_core::geometry::Pcurve> {
    (0..corners.len())
        .map(|i| straight(corners[i], corners[(i + 1) % corners.len()]))
        .collect()
}

#[test]
fn a_loop_run_anticlockwise_is_outer_and_one_clockwise_a_hole_that_must_be_inside_it() {
    let outer = path(&[(0., 0.), (4., 0.), (4., 4.), (0., 4.)]);
    let kinds =
        |d: &golf_core::geometry::Domain| d.loops().iter().map(|l| l.kind).collect::<Vec<_>>();
    // A hole, and one whose corner touches the outer loop's side.
    for hole in [
        path(&[(1., 1.), (1., 2.), (3., 2.), (3., 1.)]),
        path(&[(1., 1.), (3., 1.), (2., 0.)]),
    ] {
        let domain = domain_of(&[&outer, &hole]).expect("the hole is inside");
        assert_eq!(kinds(&domain), [LoopKind::Outer, LoopKind::Inner]);
    }
    // Run the other way, the square alone bounds a hole in nothing, and is kept as it is.
    let reversed = path(&[(0., 0.), (0., 4.), (4., 4.), (4., 0.)]);
    assert_eq!(kinds(&known_loop(&reversed)), [LoopKind::Inner]);
    // A clockwise loop beside the square is a hole outside it.
    let beside = path(&[(5., 1.), (5., 2.), (6., 2.), (6., 1.)]);
    assert!(matches!(
        domain_of(&[&outer, &beside]),
        Err(golf_core::geometry::DomainError::LooseInner(1))
    ));
}

#[test]
fn a_square_with_a_hole_both_run_the_wrong_way_is_kept_as_it_is() {
    let outer = path(&[(0., 0.), (0., 4.), (4., 4.), (4., 0.)]);
    let hole = path(&[(1., 1.), (3., 1.), (3., 2.), (1., 2.)]);
    let domain = domain_of(&[&outer, &hole]).expect("the loops are kept");
    let kinds = domain.loops().iter().map(|l| l.kind).collect::<Vec<_>>();
    assert_eq!(kinds, [LoopKind::Inner, LoopKind::Outer]);
    let at = |x: f64, y: f64| UVmm(golf_spaces::Point2::new(x, y));
    assert_eq!(domain.locate(at(0.5, 0.5), 0.), Location::Inside);
    assert_eq!(domain.locate(at(2., 1.5), 0.), Location::Outside);
}

#[test]
fn a_loose_hole_is_named_by_its_place_in_the_loops_given_though_closing_reorders_them() {
    // A band round a cylinder of radius 1, from v = 0 to 1, given first, and a hole above it: the
    // band's loops go round, and closed are joined after the hole.
    let round = core::f64::consts::TAU;
    let bottom = [straight((0., 0.), (round, 0.))];
    let top = [straight((round, 1.), (0., 1.))];
    let hole = path(&[(1., 2.), (1., 3.), (2., 3.), (2., 2.)]);
    let cylinder = Surface::Cylinder(Cylinder::new(1.).expect("a radius"));
    assert!(matches!(
        domain_on(&cylinder, &[&bottom, &top, &hole]),
        Err(golf_core::geometry::DomainError::LooseInner(2))
    ));
}

#[test]
fn a_plane_with_a_hole_bounded_by_lines_measures_to_its_closed_form() {
    let path = |corners: &[(f64, f64)]| {
        (0..corners.len())
            .map(|i| straight(corners[i], corners[(i + 1) % corners.len()]))
            .collect::<Vec<_>>()
    };
    let outer = path(&[(0., 0.), (4., 0.), (4., 4.), (0., 4.)]);
    let hole = path(&[(1., 1.), (1., 2.), (3., 2.), (3., 1.)]);
    let domain = known_loops(&[&outer, &hole]);
    let height = 3.;
    let isometry = Isometry3::translation(0., 0., height);
    let measured = golf_core::geometry::measure(
        &Surface::Plane(Plane),
        &golf_spaces::Rigid::new(isometry).expect("finite placement"),
        true,
        &domain,
        MEASURE_AGREEMENT,
    );
    let area = 16. - 2.;
    assert!(measured.converged);
    let near = |actual: f64, expected: f64| (actual - expected).abs() <= ROUNDING * area;
    assert!(near(measured.area, area), "{}", measured.area);
    // The square's first moment of area less the hole's, at the plane's height.
    let moment = [16. * 2. - 2. * 2., 16. * 2. - 2. * 1.5, area * height];
    for (got, expected) in measured.area_moment.to_array().iter().zip(moment) {
        assert!(near(*got, expected), "{measured:?}");
    }
    assert!(
        near(measured.volume, area * height / 3.),
        "{}",
        measured.volume
    );
    let volume_moment = [0., 0., area * height * height / 2.];
    for (got, expected) in measured.moment.to_array().iter().zip(volume_moment) {
        assert!(near(*got, expected), "{measured:?}");
    }
}

/// A rational quadratic circle of radius [`RADIUS`] in three arcs, closed, swept straight up by
/// [`HEIGHT`], standardised, with its domain's corners.
fn closed_nurbs_cylinder() -> (Surface, golf_spaces::Point2, golf_spaces::Point2) {
    // The control points are a triangle's corners and the middles of its sides, which lie on the
    // circle.
    let corners = [0., 1., 2.].map(|k: f64| {
        let angle = 2. * PI * k / 3.;
        (2. * RADIUS * angle.cos(), 2. * RADIUS * angle.sin())
    });
    let ring = (0..=6)
        .map(|i| match i % 2 {
            0 => {
                let angle = PI * i as f64 / 3. + PI / 3.;
                (RADIUS * angle.cos(), RADIUS * angle.sin())
            }
            _ => corners[(i / 2 + 1) % 3],
        })
        .collect::<Vec<_>>();
    let net = ring
        .iter()
        .flat_map(|&(x, y)| [0., HEIGHT].map(|z| Point3::new(x, y, z)))
        .collect::<Vec<_>>();
    let weights = (0..ring.len())
        .flat_map(|i| [[1., 0.5][i % 2]; 2])
        .collect::<Vec<_>>();
    let around =
        golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 1., 1., 2., 2., 3., 3., 3.], 2, true)
            .expect("closed quadratic knots");
    let up =
        golf_core::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("linear knots");
    let nurbs = golf_core::nurbs::NurbsSurface::new(around, up, net, Some(weights))
        .expect("one point and weight per control point");
    let (standard, _) =
        golf_core::geometry::NurbsSurface::standardised(nurbs).expect("the surface has size");
    let (lo, hi) = standard.nurbs().domain();
    (Surface::Nurbs(Box::new(standard)), lo, hi)
}

#[test]
fn a_face_across_the_end_of_a_closed_nurbs_cylinder_measures_to_its_closed_form() {
    let (surface, lo, hi) = closed_nurbs_cylinder();
    let period = hi.x - lo.x;
    // Once round and more, from part way into the knots to part way into the next period's.
    let (start, end) = (lo.x + 0.15 * period, lo.x + 1.85 * period);
    let corners = [(start, lo.y), (end, lo.y), (end, hi.y), (start, hi.y)];
    let sides = (0..4)
        .map(|i| straight(corners[i], corners[(i + 1) % 4]))
        .collect::<Vec<_>>();
    let measured = golf_core::geometry::measure(
        &surface,
        &golf_spaces::Rigid::IDENTITY,
        true,
        &known_loop(&sides),
        MEASURE_AGREEMENT,
    );
    // Standardising centres the triangle's box, which moves the circle's centre to here.
    let centre = (-RADIUS / 2., 0.);
    let angle = |u: f64| {
        let p = surface.point(UVmm::new(u, lo.y));
        (p.y - centre.1).atan2(p.x - centre.0)
    };
    let turn = 2. * PI + (angle(end) - angle(start)).rem_euclid(2. * PI);
    let expected = RADIUS * turn * HEIGHT;
    assert!(measured.converged);
    assert!(
        close_to(measured.area, expected, INTEGRATED),
        "{} against {expected}",
        measured.area
    );
}

/// A map of one coordinate that runs straight from `values[0]` to `values[1]` until `kink`, and
/// straight on to `values[2]` at 2.
fn kinked(values: [f64; 3], kink: f64) -> golf_core::nurbs::NurbsCurve<golf_spaces::Vector1> {
    let knots = golf_core::nurbs::KnotVector::new(vec![0., 0., kink, 2., 2.], 1, false)
        .expect("clamped linear knots");
    golf_core::nurbs::NurbsCurve::new(knots, values.map(golf_spaces::Vector1::new).to_vec(), None)
        .expect("one point per control point")
}

#[test]
fn a_face_bounded_by_maps_with_breaks_measures_to_its_closed_form() {
    // On a cylinder, whose area is that of its parameters. The left side is a line run at a rate
    // that jumps; the right side's `u` turns back at a break part way up.
    let surface = Surface::Cylinder(Cylinder::new(RADIUS).expect("the radius is positive"));
    let (bottom, peak) = (golf_spaces::Point2::new(1., 0.), (5., HEIGHT * 0.35));
    let left = {
        let (line, isometry) =
            golf_core::geometry::Line::between(&golf_spaces::Point2::new(0., HEIGHT), &bottom)
                .expect("the ends are apart");
        let span = line.length();
        let map = kinked([0., 0.8 * span, span], 0.7);
        golf_core::geometry::Pcurve::new(
            Curve::Mapped(
                golf_core::geometry::Mapped::new(Curve::Line(line), map).expect("under the limit"),
            ),
            golf_spaces::Rigid::new(isometry).expect("finite pcurve placement"),
        )
    };
    let right = golf_core::geometry::Pcurve::new(
        Curve::Coordinates(
            golf_core::geometry::Coordinates::new(vec![
                golf_core::geometry::Map::nurbs(kinked([4., peak.0, 4.], 0.7))
                    .expect("starts at zero"),
                golf_core::geometry::Map::nurbs(kinked([0., peak.1, HEIGHT], 0.7))
                    .expect("starts at zero"),
            ])
            .expect("the maps span the same"),
        ),
        golf_spaces::Rigid::IDENTITY,
    );
    let sides = [
        straight((bottom.x, bottom.y), (4., 0.)),
        right,
        straight((4., HEIGHT), (0., HEIGHT)),
        left,
    ];
    let measured = golf_core::geometry::measure(
        &surface,
        &golf_spaces::Rigid::IDENTITY,
        true,
        &known_loop(&sides),
        MEASURE_AGREEMENT,
    );
    let corners = [
        (1., 0.),
        (4., 0.),
        peak,
        (4., HEIGHT),
        (0., HEIGHT),
        (1., 0.),
    ];
    let shoelace = corners
        .windows(2)
        .map(|w| w[0].0 * w[1].1 - w[1].0 * w[0].1)
        .sum::<f64>()
        / 2.;
    assert!(measured.converged);
    assert!(
        close_to(measured.area, shoelace, ROUNDING),
        "{} against {shoelace}",
        measured.area
    );
}

#[test]
fn a_cap_of_an_ellipse_with_a_huge_major_radius_measures_to_its_closed_form() {
    // The cap cut from the end of the major axis by a chord across it, as a plane nearly parallel
    // to a cylinder's axis cuts the cylinder: its parameter's steps are long against the minor
    // radius.
    let (a, b) = (72_367_588.5, 15.385_16);
    let half = 0.0012;
    let ellipse = golf_core::geometry::Ellipse::new(a, b, PI - half, 2. * half * (a + b) / 2.)
        .expect("the radii are positive");
    // The end of the major axis at the origin, the ellipse's centre at `(a, 0)`.
    let arc = golf_core::geometry::Pcurve::new(
        Curve::Ellipse(ellipse),
        golf_spaces::Rigid::new(Isometry2::translation(a, 0.)).expect("finite pcurve placement"),
    );
    let (start, end) = (arc.point(Umm(0.)).0, arc.point(Umm(arc.span())).0);
    let domain = known_loop(&[arc, straight((end.x, end.y), (start.x, start.y))]);
    let measured = golf_core::geometry::measure(
        &Surface::Plane(Plane),
        &golf_spaces::Rigid::IDENTITY,
        true,
        &domain,
        MEASURE_AGREEMENT,
    );
    // `x - sin x` by its series, which converges at once for small `x`, where the difference
    // would cancel.
    let x = 2. * half;
    let x_less_sin = (1..8).fold(0., |sum, k| {
        let n = 2 * k + 1;
        let term = x.powi(n) / (1..=n).map(f64::from).product::<f64>();
        sum + if k % 2 == 1 { term } else { -term }
    });
    let area = a * b / 2. * x_less_sin;
    // The centre of a cap of a unit circle of half angle `θ` is `4 sin³θ / 3(2θ - sin 2θ)` from
    // its centre; the ellipse stretches it along the major axis.
    let centre = a - 4. * a * half.sin().powi(3) / (3. * x_less_sin);
    assert!(measured.converged);
    assert!(
        close_to(measured.area, area, AREA_AGREEMENT),
        "{measured:?} against {area}"
    );
    let found = measured.centre().expect("the cap has area");
    assert!(
        (found.x - centre).abs() <= CENTRE_ROUNDING && found.y.abs() <= CENTRE_ROUNDING,
        "{found:?} against {centre}"
    );
}

/// How near, as a share of it, a cap of an ellipse with a huge major radius measures to its area:
/// its points are rounded at the size of that radius.
const AREA_AGREEMENT: f64 = 1e-7;
/// How far its centre may be from its closed form, which rounds at the size of that radius.
const CENTRE_ROUNDING: f64 = 1e-6;

#[test]
fn a_face_s_box_holds_a_wave_that_peaks_between_samples() {
    // Sixteen waves of height 2 along a side of length 32, crossing zero at every whole `u`, then
    // back round a rectangle above it.
    let span = 32.;
    let wave = golf_core::geometry::Pcurve::new(
        Curve::Sinusoid(
            golf_core::geometry::Sinusoid::new(
                golf_spaces::Vector2::X,
                golf_spaces::Vector2::ZERO,
                golf_spaces::Vector2::new(0., 2.),
                PI,
                span,
            )
            .expect("a wave along a line"),
        ),
        golf_spaces::Rigid::IDENTITY,
    );
    let sides = [
        wave.clone(),
        straight((span, 0.), (span, 5.)),
        straight((span, 5.), (0., 5.)),
        straight((0., 5.), (0., 0.)),
    ];
    let domain = known_loop(&sides);
    let plane = Surface::Plane(Plane);
    let bounds = golf_core::geometry::face_bounds(&plane, golf_spaces::Rigid::IDENTITY, &domain);
    for k in 0..=1024 {
        let p = wave.point(Umm(span * f64::from(k) / 1024.)).0;
        let p = plane.point(UVmm(p));
        assert!(holds(&bounds, &golf_bvh::Aabb { min: p, max: p }), "{p:?}");
    }
}

#[test]
fn a_face_s_box_holds_a_narrow_tab_between_close_knots() {
    // A face 100 long and 0.1 high whose top edge, run from right to left, has a tab up to y = 1
    // a thousandth wide, between knots a thousandth of its parameter apart.
    let tab = golf_core::nurbs::NurbsCurve::new(
        golf_core::nurbs::KnotVector::new(vec![0., 0., 49.999, 49.9995, 50., 100., 100.], 1, false)
            .expect("degree one knots"),
        vec![
            golf_spaces::Point2::new(100., 0.1),
            golf_spaces::Point2::new(50.001, 0.1),
            golf_spaces::Point2::new(50.0005, 1.),
            golf_spaces::Point2::new(50., 0.1),
            golf_spaces::Point2::new(0., 0.1),
        ],
        None,
    )
    .expect("five points");
    let top = golf_core::geometry::Pcurve::new(
        Curve::Nurbs(
            golf_core::geometry::NurbsCurve::new(tab).expect("its parameter starts at zero"),
        ),
        golf_spaces::Rigid::IDENTITY,
    );
    let sides = [
        straight((0., 0.), (100., 0.)),
        straight((100., 0.), (100., 0.1)),
        top,
        straight((0., 0.1), (0., 0.)),
    ];
    let domain = known_loop(&sides);
    let bounds = golf_core::geometry::face_bounds(
        &Surface::Plane(Plane),
        golf_spaces::Rigid::IDENTITY,
        &domain,
    );
    let tip = golf_spaces::Point3::new(50.0005, 1., 0.);
    assert!(
        holds(&bounds, &golf_bvh::Aabb { min: tip, max: tip }),
        "{bounds:?}"
    );
}

/// How many times the right side of the square in
/// [`a_face_whose_integrals_do_not_come_within_the_agreement_says_so`] waves along itself: too
/// many for halving the boundary's pieces to bring their errors within the agreement.
const STEEP_WAVES: f64 = 1024.;

#[test]
fn a_face_whose_integrals_do_not_come_within_the_agreement_says_so() {
    // A unit square on a plane whose right side runs from `(1, 0)` to `(1, 1)` at a rate that
    // waves between a half and one and a half, so the boundary rule's errors stay above the
    // agreement.
    let omega = core::f64::consts::TAU * STEEP_WAVES;
    let wave = golf_core::geometry::Sinusoid::new(
        golf_spaces::Vector2::Y,
        golf_spaces::Vector2::ZERO,
        golf_spaces::Vector2::new(0., 0.5 / omega),
        omega,
        1.,
    )
    .expect("a wave along a line");
    let steep = golf_core::geometry::Pcurve::new(
        Curve::Sinusoid(wave),
        golf_spaces::Rigid::new(Isometry2::translation(1., 0.)).expect("finite pcurve placement"),
    );
    // The side ends where the top starts, up to rounding of the wave's phase.
    let end = steep.point(Umm(1.)).0;
    assert!(
        (end - golf_spaces::Point2::new(1., 1.)).length() <= f64::EPSILON,
        "{end:?}"
    );
    let sides = [
        straight((0., 0.), (1., 0.)),
        steep,
        straight((1., 1.), (0., 1.)),
        straight((0., 1.), (0., 0.)),
    ];
    let measured = golf_core::geometry::measure(
        &Surface::Plane(Plane),
        &golf_spaces::Rigid::IDENTITY,
        true,
        &known_loop(&sides),
        MEASURE_AGREEMENT,
    );
    assert!(!measured.converged, "{measured:?}");
    // Not converged because the errors stayed large, not because a value overflowed.
    let finite = [
        measured.area,
        measured.volume,
        measured.area_error,
        measured.volume_error,
    ]
    .into_iter()
    .chain(measured.area_moment.to_array())
    .chain(measured.moment.to_array())
    .all(f64::is_finite);
    assert!(finite, "{measured:?}");
}

#[test]
fn a_coarse_measure_is_within_its_estimated_errors_of_a_fine_one() {
    // On a cylinder, between a cubic of many knots that waves along the top and a straight bottom.
    const COARSE: f64 = 1e-4;
    let count = 200;
    let points = (0..count)
        .map(|i| {
            let x = 4. * f64::from(i) / f64::from(count - 1);
            let y = match i == 0 || i == count - 1 {
                true => 0.,
                false => 1. + 0.2 * (0.9 * f64::from(i)).sin(),
            };
            golf_spaces::Point2::new(x, y)
        })
        .collect::<Vec<_>>();
    let knots =
        golf_core::nurbs::KnotVector::quasi_uniform(3, points.len()).expect("enough points");
    let nurbs =
        golf_core::nurbs::NurbsCurve::new(knots, points, None).expect("a point per knot span");
    let (curve, isometry) =
        golf_core::geometry::NurbsCurve::standardised(nurbs).expect("the curve has length");
    let top = golf_core::geometry::Pcurve::new(
        Curve::Nurbs(curve),
        golf_spaces::Rigid::new(isometry).expect("finite pcurve placement"),
    );
    let domain = known_loop(&[top, straight((4., 0.), (0., 0.))]);
    let surface = Surface::Cylinder(Cylinder::new(RADIUS).expect("the radius is positive"));
    let isometry = Isometry3::translation(1., 2., 3.);
    let fine = golf_core::geometry::measure(
        &surface,
        &golf_spaces::Rigid::new(isometry).expect("finite placement"),
        true,
        &domain,
        MEASURE_AGREEMENT,
    );
    let coarse = golf_core::geometry::measure(
        &surface,
        &golf_spaces::Rigid::new(isometry).expect("finite placement"),
        true,
        &domain,
        COARSE,
    );
    assert!(fine.converged && coarse.converged);
    assert!(
        (coarse.area - fine.area).abs() <= coarse.area_error,
        "{coarse:?} against {fine:?}"
    );
    assert!(
        (coarse.volume - fine.volume).abs() <= coarse.volume_error,
        "{coarse:?} against {fine:?}"
    );
}

#[test]
fn a_face_on_a_revolution_of_a_cubic_profile_is_measured_between_the_profile_s_knots() {
    // A cylinder of radius 2 and height 6, its profile a straight cubic of uneven spans whose speed
    // jumps in its second derivative at each knot.
    const PROFILE_RADIUS: f64 = 2.;
    /// The points of the Gauss–Kronrod rule along each piece of the boundary.
    const RULE_POINTS: usize = 15;
    let knots = [0., 0., 0., 0., 0.3, 1., 1.1, 2.5, 4., 4., 4., 4.];
    let heights = [0., 0.2, 0.3, 1.4, 1.5, 3.8, 5.1, 6.];
    let profile = golf_core::nurbs::NurbsCurve::new(
        golf_core::nurbs::KnotVector::new(knots.to_vec(), 3, false).expect("clamped cubic knots"),
        heights
            .map(|z| golf_spaces::Vector2::new(PROFILE_RADIUS, z))
            .to_vec(),
        None,
    )
    .expect("a control point for each basis function");
    let profile =
        Curve::Nurbs(golf_core::geometry::NurbsCurve::new(profile).expect("the profile has size"));
    let span = profile.span();
    let revolution = golf_core::geometry::Revolution::new(profile, Isometry2::IDENTITY)
        .expect("the profile is off the axis");
    // A quarter turn round, at the agreement from which the integral starts from coarse pieces.
    let width = revolution.u_scale() * PI / 2.;
    let surface = Surface::Revolution(Box::new(revolution));
    let domain = rectangle_on(&surface, (0., 0.), (width, span));
    let measured =
        golf_core::geometry::measure(&surface, &golf_spaces::Rigid::IDENTITY, true, &domain, 1e-6);
    let exact = PI / 2. * PROFILE_RADIUS * heights[heights.len() - 1];
    assert!(measured.converged, "{measured:?}");
    assert!(
        (measured.area - exact).abs()
            <= golf_spaces::rounding::over(RULE_POINTS * knots.len(), exact),
        "{} against {exact}",
        measured.area
    );
}

#[test]
fn the_domain_report_distinguishes_uncertainty_from_an_unconverged_fit() {
    let surface = Surface::Sphere(Sphere::new(1.).expect("positive radius"));
    let circle = Curve::Circle(Circle::full(0.6).expect("positive radius"));
    let normal = Vector3::new(1_f64.sin(), 0., 1_f64.cos());
    let placement = golf_core::geometry::isometry_from_axes(0.8 * normal, normal, Vector3::Y)
        .expect("independent axes");
    let loops = vec![vec![DomainEdge {
        edge: EdgeId(0),
        view: Some(golf_core::geometry::Placed::borrowing(
            &circle,
            golf_spaces::Rigid::new(placement).expect("finite placement"),
        )),
        reversed: false,
        range: (Umm(0.), Umm(circle.span())),
        ends: [VertexId(0); 2],
        known: None,
        tolerance: 0.,
        points: None,
    }]];
    for (tolerance, uncertainty, loosened, missed) in [
        (0.1, 0., false, 0),
        (1e-8, 0.1, true, 0),
        (1e-8, 0., false, 1),
    ] {
        let (_, report) = face_domain(
            &surface,
            &golf_spaces::Rigid::IDENTITY,
            true,
            &loops,
            &DomainOptions {
                fit: FitOptions {
                    tolerance,
                    surface_tolerance: uncertainty,
                    max_spans: 8,
                    keep_best: true,
                    ..Default::default()
                },
                tolerance: 1e-8,
            },
        )
        .expect("the fitted closed circle bounds a patch");
        assert_eq!(report.fitted, 1);
        assert_eq!(report.loosened, loosened);
        assert_eq!(report.missed, missed);
    }
}

#[test]
fn the_loops_wind_once_round_a_point_inside_and_not_round_one_outside_or_in_a_hole() {
    let outer = [
        straight((0., 0.), (4., 0.)),
        straight((4., 0.), (4., 4.)),
        straight((4., 4.), (0., 4.)),
        straight((0., 4.), (0., 0.)),
    ];
    let hole = [
        straight((1., 1.), (1., 3.)),
        straight((1., 3.), (3., 3.)),
        straight((3., 3.), (3., 1.)),
        straight((3., 1.), (1., 1.)),
    ];
    let domain = known_loops(&[&outer, &hole]);
    let at = |u: f64, v: f64| domain.winding(UVmm(golf_spaces::Point2::new(u, v)));
    assert_eq!((at(0.5, 2.), at(2., 2.), at(5., 2.)), (1, 0, 0));
}

#[test]
fn the_centre_of_a_circle_is_inside_it_by_its_radius() {
    let circle = golf_core::geometry::Pcurve::new(
        Curve::Circle(golf_core::geometry::Circle::full(2.).expect("a radius")),
        golf_spaces::Rigid::new(golf_spaces::Isometry2::from_translation(
            golf_spaces::Vector2::new(5., 5.),
        ))
        .expect("finite pcurve placement"),
    );
    let domain = known_loops(&[&[circle]]);
    let centre = UVmm(golf_spaces::Point2::new(5., 5.));
    // In closed form, so to the rounding of a point 5√2 from the origin.
    const ROUNDING: f64 = 1e-14;
    let golf_core::geometry::Placement::Inside(distance) = domain.placement(centre, 1e-9) else {
        panic!("the centre is not inside");
    };
    assert!((distance - 2.).abs() <= ROUNDING, "{distance}");
}

/// A flat NURBS sheet `(u, v, 0)` over `u` from 0 to 8 and `v` from 0 to 4, of degree one with a
/// span every half each way: one leaf for each span.
fn flat_sheet() -> Surface {
    let knots = |end: usize| {
        let mut knots = vec![0.];
        knots.extend((0..=2 * end).map(|k| k as f64 / 2.));
        knots.push(end as f64);
        golf_core::nurbs::KnotVector::new(knots, 1, false).expect("linear knots")
    };
    let points = (0..=16)
        .flat_map(|i| (0..=8).map(move |j| Point3::new(i as f64 / 2., j as f64 / 2., 0.)))
        .collect();
    let nurbs = golf_core::nurbs::NurbsSurface::new(knots(8), knots(4), points, None)
        .expect("a 17 by 9 net for the knots");
    Surface::Nurbs(Box::new(golf_core::geometry::NurbsSurface::new(nurbs)))
}

#[test]
fn a_face_s_leaves_hold_every_point_of_it_and_none_lies_well_outside_it() {
    // An L: the square from 0 to 4 less the square from 1 to 4 each way.
    let domain = known_loop(&path(&[
        (0., 0.),
        (4., 0.),
        (4., 1.),
        (1., 1.),
        (1., 4.),
        (0., 4.),
    ]));
    let sheet = flat_sheet();
    let leaves = golf_core::geometry::face_leaves(&sheet, &domain);
    let parts =
        golf_core::geometry::FaceLeafParts::new(&sheet, &leaves).expect("a NURBS has leaves");
    let boxes = parts.parts().map(|part| part.aabb()).collect::<Vec<_>>();
    let steps = 200;
    for i in 0..=steps {
        for j in 0..=steps {
            let uv = UVmm::new(4. * i as f64 / steps as f64, 4. * j as f64 / steps as f64);
            if domain.locate(uv, 0.) == Location::Outside {
                continue;
            }
            let p = sheet.point(uv);
            let point = golf_bvh::Aabb { min: p, max: p };
            assert!(boxes.iter().any(|b| holds(b, &point)), "{p:?}");
        }
    }
    // The leaves are half wide; none is kept two leaves or more into the missing square.
    for part in parts.parts() {
        let middle = (part.corners[0] + part.corners[3]) / 2.;
        assert!(!(middle.x > 2. && middle.y > 2.), "{part:?}");
    }
}

/// Asserts that some part of a leaf of the face of `surface` that `domain` bounds holds each point
/// of the face sampled over its box of parameters, and returns how many are inside it.
fn assert_parts_hold_the_face(surface: &Surface, domain: &golf_core::geometry::Domain) -> usize {
    let (lo, hi) = domain.parameter_box().expect("the face has a loop");
    let leaves = golf_core::geometry::face_leaves(surface, domain);
    let parts =
        golf_core::geometry::FaceLeafParts::new(surface, &leaves).expect("a NURBS has leaves");
    let boxes = parts.parts().map(|part| part.aabb()).collect::<Vec<_>>();
    let steps = 120;
    let mut inside = 0;
    for i in 0..=steps {
        for j in 0..=steps {
            let (s, t) = (i as f64 / steps as f64, j as f64 / steps as f64);
            let uv = UVmm::new(lo.x + (hi.x - lo.x) * s, lo.y + (hi.y - lo.y) * t);
            if domain.locate(uv, 0.) == Location::Outside {
                continue;
            }
            inside += 1;
            let p = surface.point(uv);
            let point = golf_bvh::Aabb { min: p, max: p };
            assert!(boxes.iter().any(|b| holds(b, &point)), "{uv:?} at {p:?}");
        }
    }
    inside
}

#[test]
fn a_face_on_a_closed_nurbs_is_held_by_leaves_moved_by_whole_periods() {
    let (surface, lo, hi) = closed_nurbs_cylinder();
    let period = hi.x - lo.x;
    // Rectangles of its parameters from before the knots' start to inside them, many periods on
    // from them either way, past what a 16-bit count of periods holds, and round more periods than
    // one, as loops on a plane leave them.
    for (from, to) in [
        (-0.3, 0.7),
        (40.2, 40.9),
        (0.15, 6.85),
        (40_000.2, 40_000.9),
        (-40_000.8, -40_000.1),
    ] {
        let (start, end) = (lo.x + from * period, lo.x + to * period);
        let domain = known_loop(&path(&[
            (start, lo.y),
            (end, lo.y),
            (end, hi.y),
            (start, hi.y),
        ]));
        let inside = assert_parts_hold_the_face(&surface, &domain);
        assert!(inside > 0, "{from} to {to}");
    }
}

#[test]
fn a_curved_face_s_leaves_and_their_quarters_hold_every_point_of_it() {
    // A cylinder of radius 2 over 6 round and 3 along, where each leaf strays from its corners as
    // the surface bends; the quarters of a leaf hold its points as it does.
    let domain = known_loop(&path(&[(0., 0.), (6., 0.), (6., 3.), (0., 3.)]));
    let cylinder = Surface::Cylinder(Cylinder::new(2.).expect("the radius is positive"));
    let leaves = golf_core::geometry::face_leaves(&cylinder, &domain);
    let parts =
        golf_core::geometry::FaceLeafParts::new(&cylinder, &leaves).expect("a cylinder has leaves");
    let quarters = parts
        .indexed()
        .flat_map(|(k, part)| {
            golf_core::nurbs::quartered(part.lo, part.hi).map(|(a, b)| parts.part(k, a, b))
        })
        .collect::<Vec<_>>();
    assert!(parts.parts().any(|part| part.bounds.sag > 0.));
    let steps = 120;
    for i in 0..=steps {
        for j in 0..=steps {
            let uv = UVmm::new(6. * i as f64 / steps as f64, 3. * j as f64 / steps as f64);
            let p = cylinder.point(uv);
            let point = golf_bvh::Aabb { min: p, max: p };
            assert!(parts.parts().any(|c| holds(&c.aabb(), &point)), "{p:?}");
            assert!(quarters.iter().any(|c| holds(&c.aabb(), &point)), "{p:?}");
        }
    }
}

/// How far apart, by rounding, two points the domain puts at one covertex may be.
const COVERTEX_ROUNDING: f64 = 1e-12;

/// The domain of a half disc of radius 2 on a plane, an arc from (2, 0) to (-2, 0) and the line
/// back, whose vertices are at `at`, each edge giving them where `given`; and the arc and the line
/// as given.
fn half_disc(
    at: [Point3; 2],
    given: [bool; 2],
    tolerance: f64,
) -> (golf_core::geometry::Domain, [Pcurve; 2]) {
    let arc = Pcurve::new(
        Curve::Circle(Circle::new(2., 2. * PI).expect("a positive radius")),
        golf_spaces::Rigid::IDENTITY,
    );
    let (line, isometry) = golf_core::geometry::Line::between(
        &golf_spaces::Point2::new(-2., 0.),
        &golf_spaces::Point2::new(2., 0.),
    )
    .expect("the ends are apart");
    let line = Pcurve::new(
        Curve::Line(line),
        golf_spaces::Rigid::new(isometry).expect("finite pcurve placement"),
    );
    let edge = |i: u64, pcurve, ends: [usize; 2]| DomainEdge {
        points: given[i as usize].then(|| ends.map(|v| at[v])),
        ..known_edge(i, pcurve, ends, at, tolerance)
    };
    let loops = vec![vec![edge(0, &arc, [0, 1]), edge(1, &line, [1, 0])]];
    let options = DomainOptions {
        fit: FitOptions::default(),
        tolerance,
    };
    let (domain, _) = face_domain(
        &Surface::Plane(Plane),
        &golf_spaces::Rigid::IDENTITY,
        true,
        &loops,
        &options,
    )
    .expect("the half disc closes");
    (domain, [arc, line])
}

/// An edge `i` of a known pcurve between the vertices `ends` of those at `at`.
fn known_edge(
    i: u64,
    pcurve: &Pcurve,
    ends: [usize; 2],
    at: [Point3; 2],
    tolerance: f64,
) -> DomainEdge<'_> {
    DomainEdge {
        edge: EdgeId(i),
        view: None,
        reversed: false,
        range: (Umm(0.), Umm(pcurve.span())),
        ends: ends.map(|v| VertexId(v as u64)),
        known: Some(pcurve),
        tolerance,
        points: Some(ends.map(|v| at[v])),
    }
}

#[test]
fn pcurves_missing_their_vertices_within_the_tolerance_meet_on_them_as_the_same_shapes() {
    const TOLERANCE: f64 = 1e-3;
    // Off the pcurves' ends by less than the tolerance, and off the plane.
    let at = [
        Point3::new(2., 1e-4, 1e-5),
        Point3::new(-2. + 2e-4, -1e-4, -1e-5),
    ];
    let (domain, [arc, line]) = half_disc(at, [true; 2], TOLERANCE);
    let coedges = &domain.loops()[0].coedges;
    assert_eq!(coedges.len(), 2);
    for (i, c) in coedges.iter().enumerate() {
        let next = &coedges[(i + 1) % coedges.len()];
        let (from, to) = c.ends();
        let vertex = c.start.vertex.expect("each coedge starts at a vertex").0 as usize;
        let covertex = golf_spaces::Point2::new(at[vertex].x, at[vertex].y);
        assert!(c.pcurve.point(from).0.distance(covertex) <= COVERTEX_ROUNDING);
        assert!(c.start.uv.distance(covertex) <= COVERTEX_ROUNDING);
        assert!(c.pcurve.point(to).0.distance(next.start.uv) <= COVERTEX_ROUNDING);
        // No point moves more than the tolerance.
        let given = match c.edge() {
            Some(EdgeId(0)) => &arc,
            _ => &line,
        };
        let moved = (0..=64)
            .map(|k| Umm(given.span() * k as f64 / 64.))
            .map(|u| (c.pcurve.point(u).0 - given.point(u).0).length())
            .fold(0., f64::max);
        assert!(moved <= TOLERANCE, "{moved}");
    }
    // The arc and the line are each a sinusoid, the form that keeps their shape at a rate of
    // their own: a circle's waves, and a line's with none.
    let of = |e: u64| {
        coedges
            .iter()
            .find(|c| c.edge() == Some(EdgeId(e)))
            .expect("each edge is in the loop")
            .pcurve
            .curve()
    };
    let wave = |e: u64| match of(e) {
        Curve::Sinusoid(s) => s.omega(),
        other => panic!("{other:?}"),
    };
    assert!((wave(0) - 0.5).abs() <= COVERTEX_ROUNDING);
    assert_eq!(wave(1), 0.);
}

#[test]
fn pcurves_missing_a_vertex_by_more_than_the_tolerance_are_left_as_given() {
    const TOLERANCE: f64 = 1e-3;
    let at = [Point3::new(2., 2e-3, 0.), Point3::new(-2., 0., 0.)];
    let (domain, [arc, line]) = half_disc(at, [true; 2], TOLERANCE);
    for c in &domain.loops()[0].coedges {
        let given = match c.edge() {
            Some(EdgeId(0)) => &arc,
            _ => &line,
        };
        assert_eq!(c.pcurve, *given);
    }
}

#[test]
fn a_corner_with_no_vertex_given_keeps_its_coedges_meeting_where_the_loop_has_them() {
    const TOLERANCE: f64 = 1e-3;
    let at = [
        Point3::new(2., 1e-4, 0.),
        Point3::new(-2. + 2e-4, -1e-4, 0.),
    ];
    // The arc gives no vertices, so the loop has nothing at the vertex it starts from.
    let (domain, _) = half_disc(at, [false, true], TOLERANCE);
    let coedges = &domain.loops()[0].coedges;
    for (i, c) in coedges.iter().enumerate() {
        let next = &coedges[(i + 1) % coedges.len()];
        let (from, to) = c.ends();
        assert!(c.pcurve.point(from).0.distance(c.start.uv) <= COVERTEX_ROUNDING);
        assert!(c.pcurve.point(to).0.distance(next.start.uv) <= COVERTEX_ROUNDING);
        let expected = match c.start.vertex.expect("each coedge starts at a vertex").0 {
            0 => golf_spaces::Point2::new(2., 0.),
            _ => golf_spaces::Point2::new(at[1].x, at[1].y),
        };
        assert!(c.start.uv.distance(expected) <= COVERTEX_ROUNDING);
    }
}

#[test]
fn a_covertex_beside_a_pcurve_along_a_limit_of_the_surface_is_on_that_limit() {
    const TOLERANCE: f64 = 1e-3;
    // A flat NURBS patch over the unit square in its parameters, and a triangle on it: along the
    // limit v = 0, then up to (0.5, 0.5) and back. The vertex at (1, 0) is inside the patch.
    let knots =
        || golf_core::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("valid knots");
    let net = [(0., 0.), (0., 1.), (1., 0.), (1., 1.)]
        .map(|(x, y)| Point3::new(x, y, 0.))
        .to_vec();
    let patch =
        golf_core::nurbs::NurbsSurface::new(knots(), knots(), net, None).expect("a valid net");
    let surface = Surface::Nurbs(Box::new(golf_core::geometry::NurbsSurface::new(patch)));
    let corner = |x: f64, y: f64| golf_spaces::Point2::new(x, y);
    let line = |a, b| {
        let (line, isometry) =
            golf_core::geometry::Line::between(&a, &b).expect("the ends are apart");
        Pcurve::new(
            Curve::Line(line),
            golf_spaces::Rigid::new(isometry).expect("finite pcurve placement"),
        )
    };
    let pcurves = [
        line(corner(0., 0.), corner(1., 0.)),
        line(corner(1., 0.), corner(0.5, 0.5)),
        line(corner(0.5, 0.5), corner(0., 0.)),
    ];
    let at = [
        Point3::new(0., 0., 0.),
        Point3::new(1. - 2e-4, 1e-4, 0.),
        Point3::new(0.5, 0.5, 0.),
    ];
    let edge = |i: usize| DomainEdge {
        edge: EdgeId(i as u64),
        view: None,
        reversed: false,
        range: (Umm(0.), Umm(pcurves[i].span())),
        ends: [i, (i + 1) % 3].map(|v| VertexId(v as u64)),
        known: Some(&pcurves[i]),
        tolerance: TOLERANCE,
        points: Some([at[i], at[(i + 1) % 3]]),
    };
    let options = DomainOptions {
        fit: FitOptions::default(),
        tolerance: TOLERANCE,
    };
    let (domain, _) = face_domain(
        &surface,
        &golf_spaces::Rigid::IDENTITY,
        true,
        &[(0..3).map(edge).collect()],
        &options,
    )
    .expect("the triangle closes");
    let coedges = &domain.loops()[0].coedges;
    let along = coedges
        .iter()
        .find(|c| c.edge() == Some(EdgeId(0)))
        .expect("the edge along the limit is in the loop");
    let (from, to) = along.ends();
    // Still along the limit, to the vertex's place along it.
    for k in 0..=16 {
        let u = Umm(from.0 + (to.0 - from.0) * k as f64 / 16.);
        assert!(
            along.pcurve.point(u).0.y.abs() <= COVERTEX_ROUNDING,
            "{u:?}"
        );
    }
    assert!(along.pcurve.point(to).0.distance(corner(1. - 2e-4, 0.)) <= COVERTEX_ROUNDING);
    for (i, c) in coedges.iter().enumerate() {
        let next = &coedges[(i + 1) % coedges.len()];
        assert!(c.pcurve.point(c.ends().1).0.distance(next.start.uv) <= COVERTEX_ROUNDING);
    }
}

/// Each coedge of `domain` starts where its pcurve does, and ends where the next one starts.
fn assert_meets(domain: &golf_core::geometry::Domain) {
    for l in domain.loops() {
        for (i, c) in l.coedges.iter().enumerate() {
            let next = &l.coedges[(i + 1) % l.coedges.len()];
            let (from, to) = c.ends();
            assert!(
                c.pcurve.point(from).0.distance(c.start.uv) <= COVERTEX_ROUNDING,
                "coedge {i} starts away from its start"
            );
            assert!(
                c.pcurve.point(to).0.distance(next.start.uv) <= COVERTEX_ROUNDING,
                "coedge {i} ends away from the next one's start"
            );
        }
    }
}

/// The domain of `loops` on `surface`, closed within `tolerance`.
fn closed_on(
    surface: &Surface,
    loops: &[Vec<DomainEdge<'_>>],
    tolerance: f64,
) -> golf_core::geometry::Domain {
    let options = DomainOptions {
        fit: FitOptions::default(),
        tolerance,
    };
    face_domain(
        surface,
        &golf_spaces::Rigid::IDENTITY,
        true,
        loops,
        &options,
    )
    .expect("the loops close")
    .0
}

/// The line from `a` to `b` as a pcurve.
fn line_from(a: (f64, f64), b: (f64, f64)) -> Pcurve {
    let point = |(x, y)| golf_spaces::Point2::new(x, y);
    let (line, isometry) =
        golf_core::geometry::Line::between(&point(a), &point(b)).expect("the ends are apart");
    Pcurve::new(
        Curve::Line(line),
        golf_spaces::Rigid::new(isometry).expect("finite pcurve placement"),
    )
}

/// The arc of radius 2 about the origin from (2, 0) to (-2, 0).
fn upper_arc() -> Pcurve {
    Pcurve::new(
        Curve::Circle(Circle::new(2., 2. * PI).expect("a positive radius")),
        golf_spaces::Rigid::IDENTITY,
    )
}

/// The half disc's vertices each moved a ten-thousandth along the diameter, towards the other.
const INWARD: [Point3; 2] = [
    Point3::new(2. - 1e-4, 0., 0.),
    Point3::new(-2. + 1e-4, 0., 0.),
];

#[test]
fn a_reversed_pcurve_moved_onto_its_covertices_meets_them_at_both_ends() {
    const TOLERANCE: f64 = 1e-3;
    let arc = upper_arc();
    // The line runs from (2, 0) to (-2, 0), and the loop runs it the other way.
    let line = line_from((2., 0.), (-2., 0.));
    let loops = vec![vec![
        known_edge(0, &arc, [0, 1], INWARD, TOLERANCE),
        DomainEdge {
            reversed: true,
            ..known_edge(1, &line, [0, 1], INWARD, TOLERANCE)
        },
    ]];
    let domain = closed_on(&Surface::Plane(Plane), &loops, TOLERANCE);
    assert_meets(&domain);
    for c in &domain.loops()[0].coedges {
        let v = INWARD[c.start.vertex.expect("each coedge starts at a vertex").0 as usize];
        let covertex = golf_spaces::Point2::new(v.x, v.y);
        assert!(c.start.uv.distance(covertex) <= COVERTEX_ROUNDING);
    }
}

#[test]
fn a_corner_one_of_whose_pcurves_cannot_move_keeps_where_they_met() {
    const TOLERANCE: f64 = 1e-3;
    // Moving the arc onto the vertex at (-2, 0.000999) would move points of it more than the
    // tolerance; moving the line would not.
    let at = [Point3::new(2., 0., 0.), Point3::new(-2., 9.99e-4, 0.)];
    let (domain, _) = half_disc(at, [true; 2], TOLERANCE);
    assert_meets(&domain);
    for c in &domain.loops()[0].coedges {
        if c.start.vertex == Some(VertexId(1)) {
            assert!(c.start.uv.distance(golf_spaces::Point2::new(-2., 0.)) <= COVERTEX_ROUNDING);
        }
    }
}

#[test]
fn a_pcurve_over_part_of_its_curve_meets_its_covertices_over_that_part() {
    const TOLERANCE: f64 = 1e-3;
    let arc = upper_arc();
    // The diameter as the part from 1 to 5 of the line from (-3, 0) to (3, 0).
    let line = line_from((-3., 0.), (3., 0.));
    let loops = vec![vec![
        known_edge(0, &arc, [0, 1], INWARD, TOLERANCE),
        DomainEdge {
            range: (Umm(1.), Umm(5.)),
            ..known_edge(1, &line, [1, 0], INWARD, TOLERANCE)
        },
    ]];
    let domain = closed_on(&Surface::Plane(Plane), &loops, TOLERANCE);
    assert_meets(&domain);
    let piece = domain.loops()[0]
        .coedges
        .iter()
        .find(|c| c.edge() == Some(EdgeId(1)))
        .expect("the line is in the loop");
    assert_eq!(piece.ends(), (Umm(1.), Umm(5.)));
}

#[test]
fn a_mapped_pcurve_moved_onto_its_covertices_keeps_its_shape_and_map() {
    const TOLERANCE: f64 = 1e-3;
    // The upper arc at a rate of its own.
    let map = golf_core::nurbs::NurbsCurve::new(
        golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 2. * PI, 2. * PI, 2. * PI], 2, false)
            .expect("clamped quadratic knots"),
        [0., 1.2 * PI, 2. * PI]
            .map(golf_spaces::Vector1::new)
            .to_vec(),
        None,
    )
    .expect("three points");
    let arc = Pcurve::new(
        Curve::Mapped(
            golf_core::geometry::Mapped::new(upper_arc().curve().clone(), map)
                .expect("under the depth limit"),
        ),
        golf_spaces::Rigid::IDENTITY,
    );
    let line = line_from((-2., 0.), (2., 0.));
    let loops = vec![vec![
        known_edge(0, &arc, [0, 1], INWARD, TOLERANCE),
        known_edge(1, &line, [1, 0], INWARD, TOLERANCE),
    ]];
    let domain = closed_on(&Surface::Plane(Plane), &loops, TOLERANCE);
    assert_meets(&domain);
    let snapped = &domain.loops()[0]
        .coedges
        .iter()
        .find(|c| c.edge() == Some(EdgeId(0)))
        .expect("the arc is in the loop")
        .pcurve;
    assert!(matches!(snapped.curve(), Curve::Mapped(m) if matches!(m.shape(), Curve::Circle(_))));
    assert!(
        snapped
            .point(Umm(0.))
            .0
            .distance(golf_spaces::Point2::new(INWARD[0].x, 0.))
            <= COVERTEX_ROUNDING
    );
}

#[test]
fn shifted_pcurve_domain_enclosure_integration_and_snap_match_unshifted() {
    const ORIGIN: f64 = 15.;
    let (line_a, iso_a) = golf_core::geometry::Line::between(
        &golf_spaces::Point2::new(0., 0.),
        &golf_spaces::Point2::new(2., 0.),
    )
    .expect("apart");
    let (line_b, iso_b) = golf_core::geometry::Line::between(
        &golf_spaces::Point2::new(2., 0.),
        &golf_spaces::Point2::new(2., 2.),
    )
    .expect("apart");
    let (line_c, iso_c) = golf_core::geometry::Line::between(
        &golf_spaces::Point2::new(2., 2.),
        &golf_spaces::Point2::new(0., 2.),
    )
    .expect("apart");
    let (line_d, iso_d) = golf_core::geometry::Line::between(
        &golf_spaces::Point2::new(0., 2.),
        &golf_spaces::Point2::new(0., 0.),
    )
    .expect("apart");
    let pcurves = [
        Pcurve::at_origin(
            Curve::Line(line_a),
            golf_spaces::Rigid::new(iso_a).expect("rigid"),
            ORIGIN,
        )
        .expect("origin"),
        Pcurve::at_origin(
            Curve::Line(line_b),
            golf_spaces::Rigid::new(iso_b).expect("rigid"),
            ORIGIN + 10.,
        )
        .expect("origin"),
        Pcurve::at_origin(
            Curve::Line(line_c),
            golf_spaces::Rigid::new(iso_c).expect("rigid"),
            -7.,
        )
        .expect("origin"),
        Pcurve::at_origin(
            Curve::Line(line_d),
            golf_spaces::Rigid::new(iso_d).expect("rigid"),
            3.5,
        )
        .expect("origin"),
    ];
    let at = [
        Point3::new(0., 0., 0.),
        Point3::new(2., 0., 0.),
        Point3::new(2., 2., 0.),
        Point3::new(0., 2., 0.),
    ];
    let edges: Vec<_> = (0..4)
        .map(|i| {
            let (lo, hi) = pcurves[i].domain();
            DomainEdge {
                edge: EdgeId(i as u64),
                view: None,
                reversed: false,
                range: (lo, hi),
                ends: [VertexId(i as u64), VertexId(((i + 1) % 4) as u64)],
                known: Some(&pcurves[i]),
                tolerance: 1e-4,
                points: Some([at[i], at[(i + 1) % 4]]),
            }
        })
        .collect();
    let domain = closed_on(&Surface::Plane(Plane), &[edges], 1e-4);
    assert_meets(&domain);
    assert_eq!(
        domain.loops()[0].coedges[0].ends(),
        (Umm(ORIGIN), Umm(ORIGIN + 2.))
    );
    assert_eq!(
        domain.locate(UVmm::new(1., 1.), 1e-6),
        golf_core::geometry::Location::Inside
    );
    assert_eq!(
        domain.locate(UVmm::new(3., 1.), 1e-6),
        golf_core::geometry::Location::Outside
    );
    const AREA_ROUNDING: f64 = 1e-9;
    let surface = Surface::Plane(Plane);
    let measured = area(&surface, &domain);
    assert!((measured - 4.).abs() <= AREA_ROUNDING, "area {measured}");
}

#[test]
fn zero_origin_enforced_on_supported_curves_and_profiles() {
    use std::sync::Arc;

    use golf_core::geometry::Placed;
    use golf_core::geometry::SpaceCurve;

    let shifted = Pcurve::at_origin(
        Curve::Line(golf_core::geometry::Line::new(2.).expect("positive length")),
        golf_spaces::Rigid::IDENTITY,
        1.5,
    )
    .expect("valid shifted pcurve");
    let plane = Arc::new(Placed::new(
        Surface::Plane(Plane),
        golf_spaces::Rigid::IDENTITY,
    ));
    assert_eq!(
        SpaceCurve::on_surface(plane, shifted.clone()).map(|_| ()),
        Err(golf_core::geometry::GeometryError::Start(1.5))
    );
    assert_eq!(
        golf_core::geometry::Extrusion::regular(shifted.clone()).map(|_| ()),
        Err(golf_core::geometry::GeometryError::Start(1.5))
    );
    let path = Placed::new(
        Curve::Circle(Circle::full(10.).expect("positive radius")),
        golf_spaces::Rigid::IDENTITY,
    );
    let frame = Arc::new(
        golf_core::geometry::SweepFrame::analytic(
            path,
            Vector3::X,
            golf_core::geometry::FrameMode::RotationMinimizing,
        )
        .expect("analytic frame"),
    );
    assert_eq!(
        golf_core::geometry::Sweep::new(shifted, frame, [Umm(0.), Umm(2.)]).map(|_| ()),
        Err(golf_core::geometry::GeometryError::Start(1.5))
    );
}

#[test]
fn edges_meeting_at_a_pole_stay_on_it_whatever_their_vertices() {
    const TOLERANCE: f64 = 1e-4;
    let sphere = Surface::Sphere(Sphere::new(RADIUS).expect("the radius is positive"));
    let pole = PI / 2. * RADIUS;
    let side = PI / 2. * RADIUS;
    // A quarter of the sphere between two meridians. Its vertices are a millionth off the poles,
    // across the meridian each starts, where the sphere's nearest points are along the meridians
    // from the poles.
    let at = [
        Point3::new(1e-6, 0., RADIUS),
        Point3::new(0., 1e-6, -RADIUS),
    ];
    let up = line_from((side, -pole), (side, pole));
    let down = line_from((0., pole), (0., -pole));
    let loops = vec![vec![
        known_edge(0, &up, [1, 0], at, TOLERANCE),
        known_edge(1, &down, [0, 1], at, TOLERANCE),
    ]];
    let domain = closed_on(&sphere, &loops, TOLERANCE);
    assert_meets(&domain);
    for c in domain.loops()[0]
        .coedges
        .iter()
        .filter(|c| c.edge().is_some())
    {
        let (from, to) = c.ends();
        for u in [from, to] {
            assert!((c.pcurve.point(u).0.y.abs() - pole).abs() <= COVERTEX_ROUNDING);
        }
    }
}

#[test]
fn face_leaves_separate_holes_and_disconnected_interiors() {
    let outer = path(&[(0., 0.), (4., 0.), (4., 4.), (0., 4.)]);
    let hole = path(&[(1., 1.), (1., 3.), (3., 3.), (3., 1.)]);
    let island = path(&[(6., 0.), (8., 0.), (8., 4.), (6., 4.)]);
    let domain = known_loops(&[&outer, &hole, &island]);
    let sheet = flat_sheet();
    let leaves = golf_core::geometry::face_leaves(&sheet, &domain);
    let parts =
        golf_core::geometry::FaceLeafParts::new(&sheet, &leaves).expect("a NURBS has leaves");
    let boxes = parts.parts().map(|part| part.aabb()).collect::<Vec<_>>();
    // Every side lies on a side of the sheet's leaves, half a unit wide, so the points beside the
    // sides, inside the face, check the leaves on either side of them.
    let beside = [
        (0.01, 2.),
        (0.99, 2.),
        (3.01, 2.),
        (3.99, 2.),
        (2., 0.01),
        (2., 0.99),
        (2., 3.01),
        (2., 3.99),
        (6.01, 2.),
        (7.99, 2.),
    ];
    let probes = [
        (0.5, 2., true),
        (2., 2., false),
        (5., 2., false),
        (7., 2., true),
    ]
    .into_iter()
    .chain(beside.map(|(x, y)| (x, y, true)));
    for (x, y, expected) in probes {
        let point = Point3::new(x, y, 0.);
        let bounds = golf_bvh::Aabb {
            min: point,
            max: point,
        };
        assert_eq!(
            boxes.iter().any(|b| holds(b, &bounds)),
            expected,
            "{x}, {y}"
        );
    }
}

#[test]
fn a_face_that_does_not_go_round_or_reach_a_pole_runs_along_no_limits() {
    let (half, _) = half_disc(
        [Point3::new(2., 0., 0.), Point3::new(-2., 0., 0.)],
        [false; 2],
        1e-9,
    );
    assert_eq!(half.limits().count(), 0);
    assert!(!half.wraps(0) && !half.wraps(1));
}

/// The domain of the face on `surface` over the rectangle of parameters from `lo` to `hi`.
fn rectangle_on(surface: &Surface, lo: (f64, f64), hi: (f64, f64)) -> golf_core::geometry::Domain {
    let corners = [lo, (hi.0, lo.1), hi, (lo.0, hi.1)];
    let sides = (0..4)
        .map(|i| straight(corners[i], corners[(i + 1) % 4]))
        .collect::<Vec<_>>();
    domain_on(surface, &[&sides]).expect("the rectangle closes")
}

#[test]
fn a_face_turns_round_its_axis_as_far_as_its_parameters_and_all_the_way_where_it_wraps() {
    let band = Band::new();
    let loops = vec![vec![band.edge(0, false)], vec![band.edge(1, true)]];
    let (whole, _) = face_domain(
        &band.surface,
        &golf_spaces::Rigid::IDENTITY,
        true,
        &loops,
        &options(),
    )
    .expect("the band closes");
    let quarter = rectangle_on(&band.surface, (0., 0.), (RADIUS * PI / 2., HEIGHT));
    let cone = Surface::Cone(golf_core::geometry::Cone::new(2., 0.3).expect("a cone"));
    let radian = rectangle_on(&cone, (0., 0.), (2., 1.));
    let (half, _) = half_disc(
        [Point3::new(2., 0., 0.), Point3::new(-2., 0., 0.)],
        [false; 2],
        1e-9,
    );
    let sphere = Surface::Sphere(Sphere::new(2.).expect("the radius is positive"));
    let (ball, _) = face_domain(
        &sphere,
        &golf_spaces::Rigid::IDENTITY,
        true,
        &[],
        &options(),
    )
    .expect("a whole sphere closes");
    // A torus of major radius 5, whose `u` is 5 to a radian.
    let torus = Surface::Torus(golf_core::geometry::Torus::new(5., 1.).expect("a ring torus"));
    let ring_part = rectangle_on(&torus, (0., -1.), (5., 1.));
    // A line 2 from the axis turned about it, half a radian round.
    let (line, placed) = golf_core::geometry::Line::between(
        &golf_spaces::Point2::new(2., 0.),
        &golf_spaces::Point2::new(2., 3.),
    )
    .expect("the ends are apart");
    let revolution =
        golf_core::geometry::Revolution::new(Curve::Line(line), placed).expect("a profile");
    let u_scale = revolution.u_scale();
    let turned = Surface::Revolution(Box::new(revolution));
    let half_radian = rectangle_on(&turned, (0., 0.), (u_scale / 2., 3.));
    for (surface, domain, expected) in [
        (&band.surface, &whole, 2. * PI),
        (&band.surface, &quarter, PI / 2.),
        (&cone, &radian, 1.),
        (&sphere, &ball, 2. * PI),
        (&torus, &ring_part, 1.),
        (&turned, &half_radian, 0.5),
    ] {
        let found =
            golf_core::geometry::angular_range(surface, domain).expect("turned about an axis");
        assert!(
            (found - expected).abs() <= ANGLE_ROUNDING,
            "{found}, expected {expected}"
        );
    }
    assert_eq!(
        golf_core::geometry::angular_range(&Surface::Plane(Plane), &half),
        None
    );
}

#[test]
fn a_face_bends_against_its_outward_normal_as_its_surface_does_there() {
    use golf_core::geometry::Curvature::*;
    let tolerance = 1e-7;
    let band = Band::new();
    let loops = vec![vec![band.edge(0, false)], vec![band.edge(1, true)]];
    let (whole_band, _) = face_domain(
        &band.surface,
        &golf_spaces::Rigid::IDENTITY,
        true,
        &loops,
        &options(),
    )
    .expect("the band closes");
    let sphere = Surface::Sphere(Sphere::new(2.).expect("the radius is positive"));
    let (whole_sphere, _) = face_domain(
        &sphere,
        &golf_spaces::Rigid::IDENTITY,
        true,
        &[],
        &options(),
    )
    .expect("a whole sphere closes");
    let cone = Surface::Cone(golf_core::geometry::Cone::new(2., 0.3).expect("a cone"));
    let cone_part = rectangle_on(&cone, (0., 0.), (2., 1.));
    // A torus of tube radius 1, so `v` is the angle round the tube from its outermost point.
    let torus = Surface::Torus(golf_core::geometry::Torus::new(5., 1.).expect("a ring torus"));
    let tube = |from: f64, to: f64| rectangle_on(&torus, (0., from), (5., to));
    let (whole_torus, _) =
        face_domain(&torus, &golf_spaces::Rigid::IDENTITY, true, &[], &options())
            .expect("a whole torus closes");
    // A quadratic patch with z = (2u - 1)² - (2v - 1)², a saddle everywhere.
    let net = (0..3)
        .flat_map(|i| {
            (0..3).map(move |j| {
                let rise = [1., -1., 1.];
                Point3::new(
                    f64::from(i),
                    f64::from(j),
                    rise[i as usize] - rise[j as usize],
                )
            })
        })
        .collect::<Vec<_>>();
    let knots = golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 1., 1., 1.], 2, false)
        .expect("clamped quadratic knots");
    let (patch, _) = golf_core::geometry::NurbsSurface::standardised(
        golf_core::nurbs::NurbsSurface::new(knots.clone(), knots, net, None)
            .expect("one point per control point"),
    )
    .expect("the surface has size");
    let (lo, hi) = patch.nurbs().domain();
    let saddle = Surface::Nurbs(Box::new(patch));
    let saddle_part = rectangle_on(&saddle, (lo.x, lo.y), (hi.x, hi.y));
    let (half, _) = half_disc(
        [Point3::new(2., 0., 0.), Point3::new(-2., 0., 0.)],
        [false; 2],
        1e-9,
    );
    for (surface, domain, same_sense, expected) in [
        (&band.surface, &whole_band, true, Convex),
        (&band.surface, &whole_band, false, Concave),
        (&sphere, &whole_sphere, true, Convex),
        (&sphere, &whole_sphere, false, Concave),
        (&cone, &cone_part, true, Convex),
        (&torus, &tube(-PI / 2., PI / 2.), true, Convex),
        (&torus, &tube(-PI / 2., PI / 2.), false, Concave),
        (&torus, &tube(PI / 2., 3. * PI / 2.), true, Saddle),
        (&torus, &tube(0., PI), true, Varies),
        (&torus, &whole_torus, true, Varies),
        (&saddle, &saddle_part, true, Saddle),
        (&Surface::Plane(Plane), &half, true, Flat),
    ] {
        assert_eq!(
            golf_core::geometry::curvature(surface, same_sense, domain, tolerance),
            Some(expected),
            "{surface:?}"
        );
    }
    // On a cylinder of radius 10⁶, an arc across the diagonal of a square of side 1 strays
    // 2 / (8 × 10⁶) = 2.5e-7 from its chord: flat to 1e-6, and convex to 1e-7.
    let wide = Surface::Cylinder(Cylinder::new(1e6).expect("the radius is positive"));
    let square = rectangle_on(&wide, (0., 0.), (1., 1.));
    assert_eq!(
        golf_core::geometry::curvature(&wide, true, &square, 1e-6),
        Some(Flat)
    );
    assert_eq!(
        golf_core::geometry::curvature(&wide, true, &square, 1e-7),
        Some(Convex)
    );
    // On the inner half of a torus of radii 3 and 2, a quarter of a radian either side of the
    // innermost point, the tube bends by 1/2 and along it by about 1 the other way. Over the
    // diagonal √2 of the face's parameter box arcs of those stray about 1/8 and 1/4 from their
    // chords: a saddle to a tolerance of 1e-7, and flat to one of 0.3.
    let inner = Surface::Torus(golf_core::geometry::Torus::new(3., 2.).expect("a ring torus"));
    let inner_part = rectangle_on(&inner, (0., 2. * PI - 0.5), (1., 2. * PI + 0.5));
    assert_eq!(
        golf_core::geometry::curvature(&inner, true, &inner_part, 1e-7),
        Some(Saddle)
    );
    assert_eq!(
        golf_core::geometry::curvature(&inner, true, &inner_part, 0.3),
        Some(Flat)
    );
    // A cubic patch with z = (2u - 1)³, straight along v: it bends one way below u = 1/2 and the
    // other way above.
    let net = (0..4)
        .flat_map(|i| {
            (0..2).map(move |j| {
                let rise = [-1., 1., -1., 1.];
                Point3::new(f64::from(i), f64::from(j), rise[i as usize])
            })
        })
        .collect::<Vec<_>>();
    let cubic = golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 0., 1., 1., 1., 1.], 3, false)
        .expect("clamped cubic knots");
    let straight_v = golf_core::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, false)
        .expect("clamped linear knots");
    let (wave, _) = golf_core::geometry::NurbsSurface::standardised(
        golf_core::nurbs::NurbsSurface::new(cubic, straight_v, net, None)
            .expect("one point per control point"),
    )
    .expect("the surface has size");
    let (lo, hi) = wave.nurbs().domain();
    let wave = Surface::Nurbs(Box::new(wave));
    let wave_part = rectangle_on(&wave, (lo.x, lo.y), (hi.x, hi.y));
    assert_eq!(
        golf_core::geometry::curvature(&wave, true, &wave_part, tolerance),
        Some(Varies)
    );
}

#[test]
fn a_face_s_extent_along_a_direction_is_that_of_its_furthest_points() {
    let band = Band::new();
    let loops = vec![vec![band.edge(0, false)], vec![band.edge(1, true)]];
    let (band_domain, _) = face_domain(
        &band.surface,
        &golf_spaces::Rigid::IDENTITY,
        true,
        &loops,
        &options(),
    )
    .expect("the band closes");
    let sphere = Surface::Sphere(Sphere::new(2.).expect("the radius is positive"));
    let (whole, _) = face_domain(
        &sphere,
        &golf_spaces::Rigid::IDENTITY,
        true,
        &[],
        &options(),
    )
    .expect("a whole sphere closes");
    let (half, _) = half_disc(
        [Point3::new(2., 0., 0.), Point3::new(-2., 0., 0.)],
        [false; 2],
        1e-9,
    );
    let plane = Surface::Plane(Plane);
    let (sin, cos) = 0.4f64.sin_cos();
    let slanted = Vector3::new(sin, 0., cos);
    let across = Vector3::new(cos, sin, 0.);
    // The band of radius 3 and height 3 reaches its radius either side across its axis, and along
    // a slanted direction its rims' points furthest each way. The half disc of radius 2 above the
    // x axis reaches 2 along any direction above the axis, and an end of its diameter the other
    // way. The whole sphere of radius 2 reaches 2 each way, inside its loops.
    for (surface, domain, direction, expected) in [
        (&band.surface, &band_domain, Vector3::X, (-RADIUS, RADIUS)),
        (&band.surface, &band_domain, Vector3::Z, (0., HEIGHT)),
        (
            &band.surface,
            &band_domain,
            slanted,
            (-RADIUS * sin, RADIUS * sin + HEIGHT * cos),
        ),
        (&plane, &half, across, (-2. * cos, 2.)),
        (&sphere, &whole, slanted, (-2., 2.)),
    ] {
        let (lo, hi) = golf_core::geometry::extent_along(
            surface,
            &golf_spaces::Rigid::IDENTITY,
            domain,
            direction,
            &|_| None,
        )
        .expect("the face has loops");
        assert!(
            (lo - expected.0).abs() <= SEARCH_PRECISION
                && (hi - expected.1).abs() <= SEARCH_PRECISION,
            "{direction:?}: ({lo}, {hi}), expected {expected:?}"
        );
    }
}

/// How near a face's extent along a direction comes to its closed form, in millimetres.
const EXTENT_ROUNDING: f64 = 1e-12;

/// The least and greatest of `f` over `from..=to`: `f` is linear, or, where `scale` is given, of
/// the form `c + a cos(t / scale) + b sin(t / scale)` for any `t`.
fn side_range(f: impl Fn(f64) -> f64, (from, to): (f64, f64), scale: Option<f64>) -> (f64, f64) {
    let mut values = vec![f(from), f(to)];
    if let Some(s) = scale {
        let (at_0, at_quarter, at_half) = (f(0.), f(s * PI / 2.), f(s * PI));
        let c = (at_0 + at_half) / 2.;
        let (a, b) = ((at_0 - at_half) / 2., at_quarter - c);
        let peak = b.atan2(a);
        values.extend(
            (-6..=6)
                .map(|k| s * (peak + f64::from(k) * PI))
                .filter(|t| (from..=to).contains(t))
                .map(|t| {
                    let (sin, cos) = (t / s).sin_cos();
                    c + a * cos + b * sin
                }),
        );
    }
    values
        .into_iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| {
            (lo.min(x), hi.max(x))
        })
}

/// The least and greatest of `f` over the sides of the rectangle `u` by `v`, each side's `f` of the
/// form [`side_range`] takes with the scale given for its parameter.
fn sides_range(
    f: &dyn Fn(f64, f64) -> f64,
    u: (f64, f64),
    v: (f64, f64),
    scales: (Option<f64>, Option<f64>),
) -> (f64, f64) {
    [
        side_range(|t| f(t, v.0), u, scales.0),
        side_range(|t| f(t, v.1), u, scales.0),
        side_range(|t| f(u.0, t), v, scales.1),
        side_range(|t| f(u.1, t), v, scales.1),
    ]
    .into_iter()
    .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), (a, b)| {
        (lo.min(a), hi.max(b))
    })
}

#[test]
fn a_trimmed_analytic_face_s_extent_along_a_slanted_direction_is_its_closed_form() {
    let d = Vector3::new(0.6, 0.5, 0.4).normalize();
    let placed = Isometry3::from_parts(
        Vector3::new(1., -2., 0.5),
        golf_spaces::Rotation3::from_axis_angle(Vector3::new(0.6, 0., 0.8), 0.9),
    );
    // Along `d` in the surface's own frame, and the offset the placement adds.
    let local = placed.rotation.inverse() * d;
    let offset = (placed * Point3::ZERO).dot(d);
    let (rho, psi) = (local.x.hypot(local.y), local.y.atan2(local.x));
    let beta = local.z.atan2(rho);
    let along = |p: Point3| p.dot(local);
    let plane = Surface::Plane(Plane);
    let flat = |u: f64, v: f64| along(Point3::new(u, v, 0.));
    // A cylinder of radius 2 from -0.3 to 1.2 radians round, reaching `psi` on its top rim.
    let cylinder = Surface::Cylinder(Cylinder::new(2.).expect("the radius is positive"));
    let round = |u: f64, v: f64| {
        let (sin, cos) = (u / 2.).sin_cos();
        along(Point3::new(2. * cos, 2. * sin, v))
    };
    // A cone of radius 2 at v = 0 widening by tan 0.3 per unit of height, with no stationary point
    // inside: along `local` its slope up the generator at `psi` is not zero.
    let cone_surface = golf_core::geometry::Cone::new(2., 0.3).expect("a cone");
    let cone = Surface::Cone(cone_surface);
    let conical = |u: f64, v: f64| {
        let (sin, cos) = (u / 2.).sin_cos();
        let r = 2. + v * 0.3f64.tan();
        along(Point3::new(r * cos, r * sin, v))
    };
    // A sphere of radius 2 whose patch holds the point `2 local`, its greatest, but not its least.
    let sphere = Surface::Sphere(Sphere::new(2.).expect("the radius is positive"));
    let spherical = |u: f64, v: f64| {
        let ((sin_u, cos_u), (sin_v, cos_v)) = ((u / 2.).sin_cos(), (v / 2.).sin_cos());
        along(Point3::new(
            2. * cos_v * cos_u,
            2. * cos_v * sin_u,
            2. * sin_v,
        ))
    };
    // A torus of radii 3 and 1 whose patch holds its greatest point, at `psi` round and `beta`
    // round the tube, `3 rho + 1` along `local`; its other stationary points are outside.
    let torus = Surface::Torus(golf_core::geometry::Torus::new(3., 1.).expect("a ring torus"));
    let toroidal = |u: f64, v: f64| {
        let ((sin_u, cos_u), (sin_v, cos_v)) = ((u / 3.).sin_cos(), v.sin_cos());
        let r = 3. + cos_v;
        along(Point3::new(r * cos_u, r * sin_u, sin_v))
    };
    type Case<'a> = (
        &'a Surface,
        (f64, f64),
        (f64, f64),
        &'a dyn Fn(f64, f64) -> f64,
        (Option<f64>, Option<f64>),
        Option<f64>,
    );
    let cases: [Case; 5] = [
        (&plane, (-1., 2.), (0.5, 1.5), &flat, (None, None), None),
        (
            &cylinder,
            (-0.6, 2.4),
            (-1., 2.),
            &round,
            (Some(2.), None),
            None,
        ),
        (
            &cone,
            (-0.6, 2.4),
            (-1., 2.),
            &conical,
            (Some(cone_surface.u_scale()), None),
            None,
        ),
        (
            &sphere,
            (2. * (psi - 0.7), 2. * (psi + 0.5)),
            (2. * (beta - 0.4), 2. * (beta + 0.6)),
            &spherical,
            (Some(2.), Some(2.)),
            Some(2.),
        ),
        (
            &torus,
            (3. * (psi - 0.6), 3. * (psi + 0.4)),
            (beta - 0.5, beta + 0.7),
            &toroidal,
            (Some(3.), Some(1.)),
            Some(3. * rho + 1.),
        ),
    ];
    for (surface, u, v, f, scales, inside) in cases {
        let domain = rectangle_on(surface, (u.0, v.0), (u.1, v.1));
        let (lo, hi) = sides_range(f, u, v, scales);
        let expected = (lo + offset, inside.map_or(hi, |x| x.max(hi)) + offset);
        let found = golf_core::geometry::extent_along(
            surface,
            &golf_spaces::Rigid::new(placed).expect("a rigid placement"),
            &domain,
            d,
            &|_| None,
        )
        .expect("the face has loops");
        assert!(
            (found.0 - expected.0).abs() <= EXTENT_ROUNDING
                && (found.1 - expected.1).abs() <= EXTENT_ROUNDING,
            "{:?}: {found:?}, expected {expected:?}",
            surface.kind()
        );
    }
}

#[test]
fn a_nurbs_face_s_extent_reaches_a_maximum_on_a_crease() {
    // z = (1 - |x - 1|) y (2 - y) over x and y from 0 to 2: linear in x either side of the ridge at
    // x = 1, a knot of the linear u, and quadratic in y. Along `(a, b, c)` with `|a| < 0.36 c`,
    // the position along a line of constant y is greatest on the ridge or at an end, and along a
    // line of constant x it is concave: the least of a face of straight sides is at a corner.
    let net = (0..3)
        .flat_map(|i| {
            (0..3).map(move |j| {
                let rise = match (i, j) {
                    (1, 1) => 2.,
                    _ => 0.,
                };
                Point3::new(f64::from(i), f64::from(j), rise)
            })
        })
        .collect::<Vec<_>>();
    let tent = golf_core::nurbs::KnotVector::new(vec![0., 0., 0.5, 1., 1.], 1, false)
        .expect("clamped linear knots");
    let bump = golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 1., 1., 1.], 2, false)
        .expect("clamped quadratic knots");
    let (standard, back) = golf_core::geometry::NurbsSurface::standardised(
        golf_core::nurbs::NurbsSurface::new(tent, bump, net, None)
            .expect("one point per control point"),
    )
    .expect("the surface has size");
    let (lo, hi) = standard.nurbs().domain();
    let surface = Surface::Nurbs(Box::new(standard));
    // The parameters at `(x, y)`.
    let uv = |(x, y): (f64, f64)| (lo.x + (hi.x - lo.x) * x / 2., lo.y + (hi.y - lo.y) * y / 2.);
    let square = [(0.2, 0.2), (1.8, 0.2), (1.8, 1.8), (0.2, 1.8)];
    // The square less its corner above x = 0.8 and y = 0.8.
    let ell = [
        (0.2, 0.2),
        (1.8, 0.2),
        (1.8, 0.8),
        (0.8, 0.8),
        (0.8, 1.8),
        (0.2, 1.8),
    ];
    let face = |corners: &[(f64, f64)]| {
        let sides = (0..corners.len())
            .map(|i| straight(uv(corners[i]), uv(corners[(i + 1) % corners.len()])))
            .collect::<Vec<_>>();
        domain_on(&surface, &[&sides]).expect("the loop closes")
    };
    let height = |(x, y): (f64, f64)| (1. - (x - 1.).abs()) * y * (2. - y);
    let slanted = Vector3::new(0.1, 0.3, 1.);
    // Each face, a direction, and the points where the face is least and greatest along it. On
    // the square along `slanted`, the greatest is on the ridge where the slope along y is zero,
    // at y = 1 + 0.3 / 2. Along (0, 1, 0.3) the position rises along the whole ridge, to its
    // end on a side. On the L along `slanted`, the ridge ends on the side at y = 0.8 before it
    // turns; the greatest along x = 0.8, at y = 1 + 0.3 / 1.6, is lower.
    let cases = [
        (&square[..], slanted, (0.2, 0.2), (1., 1.15)),
        (
            &square[..],
            Vector3::new(0., 1., 0.3),
            (0.2, 0.2),
            (1., 1.8),
        ),
        (&ell[..], slanted, (0.2, 0.2), (1., 0.8)),
        (&ell[..], Vector3::X, (0.2, 1.), (1.8, 0.5)),
    ];
    for (corners, toward, least, greatest) in cases {
        let d = toward.normalize();
        let along = |p: (f64, f64)| Point3::new(p.0, p.1, height(p)).dot(d);
        let expected = (along(least), along(greatest));
        let found = golf_core::geometry::extent_along(
            &surface,
            &golf_spaces::Rigid::new(back).expect("a rigid placement"),
            &face(corners),
            d,
            &|_| None,
        )
        .expect("the face has loops");
        assert!(
            (found.0 - expected.0).abs() <= EXTENT_ROUNDING
                && (found.1 - expected.1).abs() <= EXTENT_ROUNDING,
            "{d:?} over {corners:?}: {found:?}, expected {expected:?}"
        );
    }
}

#[test]
fn parameters_are_moved_into_the_window_by_whole_periods() {
    const WINDOW_ROUNDING: f64 = 1e-12;
    let lo = golf_spaces::Point2::new(-1., 2.);
    let periods = [Some(core::f64::consts::TAU), None];
    for u in [-20., -1., 0., 5.28, 100.] {
        let uv = UVmm::new(u, 7.).into_window(UVmm(lo), periods).0;
        assert!(
            lo.x <= uv.x && uv.x < lo.x + core::f64::consts::TAU,
            "{u} went to {uv:?}"
        );
        let turns = (uv.x - u) / core::f64::consts::TAU;
        assert!(
            (turns - turns.round()).abs() <= WINDOW_ROUNDING,
            "{u} went to {uv:?}"
        );
        assert_eq!(uv.y, 7.);
    }
}

#[test]
fn a_placed_domain_uses_its_surface_s_frame() {
    fn check(
        surface: &golf_core::geometry::PlacedOwnerRef<'_, Surface>,
        domain: &golf_core::geometry::Domain,
    ) {
        const PARAMETER_TOLERANCE: f64 = 1e-9;
        const PROJECTION_ROUNDING: f64 = 1e-12;
        let face = golf_core::geometry::FaceGeometry {
            surface: *surface,
            domain: domain.into(),
            bounds: None,
            leaves: None,
            parts: None,
        };
        let bounds = face.bounds();
        for (u, v, inside, boundary) in [
            (0., 1., true, None),
            (core::f64::consts::TAU * RADIUS, 1., true, None),
            (RADIUS, 0., true, Some(true)),
            (RADIUS, HEIGHT, true, Some(true)),
            (RADIUS, HEIGHT + 1., false, Some(false)),
            (RADIUS, -1., false, Some(false)),
        ] {
            let point = surface.point(UVmm::new(u, v));
            assert_eq!(face.contains(&point, PARAMETER_TOLERANCE), inside);
            if let Some(boundary) = boundary {
                assert_eq!(
                    face.on_boundary(&point, face.low(), PARAMETER_TOLERANCE),
                    boundary
                );
            }
            let uv = face
                .uv(&point)
                .expect("the cylinder projects its own point");
            assert!((surface.point(UVmm(uv)) - point).length() <= PROJECTION_ROUNDING);
            if inside {
                assert!(point.cmpge(bounds.min).all() && point.cmple(bounds.max).all());
            }
        }
    }

    let band = Band::new();
    let loops = vec![vec![band.edge(0, false)], vec![band.edge(1, true)]];
    let (domain, _) = face_domain(
        &band.surface,
        &golf_spaces::Rigid::IDENTITY,
        true,
        &loops,
        &options(),
    )
    .expect("the band closes");
    let stored = std::sync::Arc::new(band.surface.clone());
    let placement = Isometry3::from_parts(
        Vector3::new(3., 4., 5.),
        golf_spaces::real::rotation3(Vector3::X, core::f64::consts::FRAC_PI_2),
    );
    check(
        &golf_core::geometry::Placed::from_storage(
            &stored,
            golf_spaces::Rigid::new(placement).expect("finite placement"),
        ),
        &domain,
    );
}

#[test]
fn same_edge_id_with_different_inputs_fits_again() {
    const AREA_ROUNDING: f64 = 1e-9;
    let band = Band::new();
    let top = DomainEdge {
        edge: EdgeId(0),
        ..band.edge(1, true)
    };
    let loops = vec![vec![band.edge(0, false)], vec![top]];
    let (domain, report) = face_domain(
        &band.surface,
        &golf_spaces::Rigid::IDENTITY,
        true,
        &loops,
        &options(),
    )
    .expect("distinct placements under one edge id still close the band");
    assert_eq!(report.fitted, 2);
    assert!(close_to(
        area(&band.surface, &domain),
        2. * PI * RADIUS * HEIGHT,
        AREA_ROUNDING
    ));
}

#[test]
fn a_face_bounded_by_nurbs_pcurves_has_the_extent_of_its_closed_form() {
    let nurbs_pcurve =
        |degree: usize, knots: Vec<f64>, points: Vec<(f64, f64)>, weights: Option<Vec<f64>>| {
            let points = points
                .into_iter()
                .map(|(u, v)| golf_spaces::Vector2::new(u, v))
                .collect();
            let curve = golf_core::nurbs::NurbsCurve::new(
                golf_core::nurbs::KnotVector::new(knots, degree, false).expect("clamped knots"),
                points,
                weights,
            )
            .expect("one weight per control point");
            golf_core::geometry::Pcurve::new(
                Curve::Nurbs(golf_core::geometry::NurbsCurve::new(curve).expect("a curve")),
                golf_spaces::Rigid::IDENTITY,
            )
        };
    let segment =
        |a: (f64, f64), b: (f64, f64)| nurbs_pcurve(1, vec![0., 0., 1., 1.], vec![a, b], None);
    // A disc of radius 2 about (1, 1) on a plane, as one rational quadratic NURBS of four arcs.
    let w = core::f64::consts::FRAC_1_SQRT_2;
    let circle = nurbs_pcurve(
        2,
        vec![0., 0., 0., 1., 1., 2., 2., 3., 3., 4., 4., 4.],
        vec![
            (3., 1.),
            (3., 3.),
            (1., 3.),
            (-1., 3.),
            (-1., 1.),
            (-1., -1.),
            (1., -1.),
            (3., -1.),
            (3., 1.),
        ],
        Some(vec![1., w, 1., w, 1., w, 1., w, 1.]),
    );
    let plane = Surface::Plane(Plane);
    let disc = domain_on(&plane, &[&[circle]]).expect("the loop closes");
    // A quarter of a cylinder of radius 2, from 0 to a quarter turn round and 0 to 3 up, bounded
    // by straight NURBS pcurves.
    let cylinder = Surface::Cylinder(Cylinder::new(2.).expect("the radius is positive"));
    let corners = [(0., 0.), (PI, 0.), (PI, 3.), (0., 3.)];
    let sides = (0..4)
        .map(|i| segment(corners[i], corners[(i + 1) % 4]))
        .collect::<Vec<_>>();
    let quarter = domain_on(&cylinder, &[&sides]).expect("the loop closes");
    let placed = Isometry3::translation(0.5, -1., 2.);
    let (sin, cos) = 0.3f64.sin_cos();
    let slanted = Vector3::new(cos, sin, 0.);
    let cases = [
        (&plane, &disc, Vector3::Z, (2., 2.)),
        (&plane, &disc, Vector3::X, (-0.5, 3.5)),
        (&cylinder, &quarter, Vector3::Z, (2., 5.)),
        // Round the quarter turn the position along `slanted` is greatest 0.3 round, at the
        // radius, and least at the end a quarter turn round.
        (
            &cylinder,
            &quarter,
            slanted,
            (
                2. * (core::f64::consts::FRAC_PI_2 - 0.3).cos() + 0.5 * cos - sin,
                2. + 0.5 * cos - sin,
            ),
        ),
    ];
    for (surface, domain, d, expected) in cases {
        let found = golf_core::geometry::extent_along(
            surface,
            &golf_spaces::Rigid::new(placed).expect("a rigid placement"),
            domain,
            d,
            &|_| None,
        )
        .expect("the face has loops");
        assert!(
            (found.0 - expected.0).abs() <= EXTENT_ROUNDING
                && (found.1 - expected.1).abs() <= EXTENT_ROUNDING,
            "{:?} along {d:?}: {found:?}, expected {expected:?}",
            surface.kind()
        );
    }
}

#[test]
fn a_flat_nurbs_face_s_extent_across_it_is_its_height() {
    // A quadratic patch in the plane z = 0, x = 2u and y = 2v, placed 1.5 up, with a square hole.
    let net = (0..3)
        .flat_map(|i| (0..3).map(move |j| Point3::new(f64::from(i), f64::from(j), 0.)))
        .collect::<Vec<_>>();
    let knots = || {
        golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 1., 1., 1.], 2, false)
            .expect("clamped quadratic knots")
    };
    let nurbs = golf_core::nurbs::NurbsSurface::new(knots(), knots(), net, None)
        .expect("one point per control point");
    let surface = Surface::Nurbs(Box::new(golf_core::geometry::NurbsSurface::new(nurbs)));
    let ring = |corners: [(f64, f64); 4]| {
        (0..4)
            .map(|i| straight(corners[i], corners[(i + 1) % 4]))
            .collect::<Vec<_>>()
    };
    let outer = ring([(0.1, 0.1), (0.9, 0.1), (0.9, 0.9), (0.1, 0.9)]);
    let hole = ring([(0.4, 0.4), (0.4, 0.6), (0.6, 0.6), (0.6, 0.4)]);
    let domain = domain_on(&surface, &[&outer, &hole]).expect("the loops close");
    let up = Isometry3::translation(0., 0., 1.5);
    let found = golf_core::geometry::extent_along(
        &surface,
        &golf_spaces::Rigid::new(up).expect("a rigid placement"),
        &domain,
        Vector3::Z,
        &|_| None,
    )
    .expect("the face has loops");
    assert_eq!(found, (1.5, 1.5));
}

#[test]
fn a_face_s_extent_reaches_a_stationary_point_on_a_side_of_its_parameter_box() {
    // z = y (2 - y), straight along x, with x = 2u and y = 2v. Over u and v from 0.05 to 0.6,
    // along (0.05, 0, 1) it is greatest where u is greatest and y = 1, on the side u = 0.6.
    let net = (0..2)
        .flat_map(|i| {
            (0..3).map(move |j| {
                let rise = [0., 2., 0.][j as usize];
                Point3::new(2. * f64::from(i), f64::from(j), rise)
            })
        })
        .collect::<Vec<_>>();
    let straight_u = golf_core::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, false)
        .expect("clamped linear knots");
    let bump = golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 1., 1., 1.], 2, false)
        .expect("clamped quadratic knots");
    let nurbs = golf_core::nurbs::NurbsSurface::new(straight_u, bump, net, None)
        .expect("one point per control point");
    let surface = Surface::Nurbs(Box::new(golf_core::geometry::NurbsSurface::new(nurbs)));
    let domain = rectangle_on(&surface, (0.05, 0.05), (0.6, 0.6));
    let d = Vector3::new(0.05, 0., 1.).normalize();
    let (_, hi) = golf_core::geometry::extent_along(
        &surface,
        &golf_spaces::Rigid::IDENTITY,
        &domain,
        d,
        &|_| None,
    )
    .expect("the face has loops");
    let expected = Point3::new(1.2, 1., 1.).dot(d);
    assert!(
        (hi - expected).abs() <= EXTENT_ROUNDING,
        "{hi}, expected {expected}"
    );
}

#[test]
fn a_face_whose_extent_search_is_crowded_has_a_box_round_all_its_points() {
    // z = (u - v)², least all along the diagonal, so the search for its stationary points along z
    // is crowded.
    let knots = || {
        golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 1., 1., 1.], 2, false)
            .expect("clamped quadratic knots")
    };
    // The Bernstein coefficients of `t²` and of `t`.
    let (square, linear) = ([0., 0., 1.], [0., 0.5, 1.]);
    let net = (0..3)
        .flat_map(|i| (0..3).map(move |j| (i, j)))
        .map(|(i, j)| {
            let height = square[i] + square[j] - 2. * linear[i] * linear[j];
            Point3::new(i as f64 / 2., j as f64 / 2., height)
        })
        .collect();
    let nurbs = golf_core::nurbs::NurbsSurface::new(knots(), knots(), net, None)
        .expect("one point per control point");
    let surface = Surface::Nurbs(Box::new(golf_core::geometry::NurbsSurface::new(nurbs)));
    let (lo, hi) = (0.05, 0.95);
    let searched = surface.stationary(
        golf_core::geometry::Objective::Along(Vector3::Z),
        [UVmm::new(lo, lo), UVmm::new(hi, hi)],
    );
    assert!(searched.crowded, "the search along z is crowded");
    let domain = rectangle_on(&surface, (lo, lo), (hi, hi));
    let placed =
        golf_spaces::Rigid::new(Isometry3::translation(0.5, -1., 2.)).expect("a rigid placement");
    let slanted = Vector3::new(0.3, -0.2, 1.).normalize();
    const STEPS: u32 = 200;
    for d in [Vector3::Z, slanted] {
        let (least, most) =
            golf_core::geometry::extent_along(&surface, &placed, &domain, d, &|_| None)
                .expect("the face has loops");
        let positions = (0..=STEPS)
            .flat_map(|i| (0..=STEPS).map(move |j| (i, j)))
            .map(|(i, j)| {
                let at = |k: u32| lo + (hi - lo) * f64::from(k) / f64::from(STEPS);
                (placed * surface.point(UVmm::new(at(i), at(j)))).dot(d)
            })
            .collect::<Vec<_>>();
        // A sample is worked out to the rounding of the face's size.
        let rounding = golf_spaces::rounding::of(4.);
        let outside = positions
            .iter()
            .filter(|&&x| x < least - rounding || x > most + rounding)
            .count();
        assert_eq!(outside, 0, "along {d:?}: {least}..{most}");
    }
}
