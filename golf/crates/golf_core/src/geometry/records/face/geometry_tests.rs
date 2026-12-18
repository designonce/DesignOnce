/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf_spaces::Point2;
use golf_spaces::Rigid;
use golf_spaces::Vector2;

use super::*;
use crate::geometry::*;

fn polygon(corners: &[Point2], kind: LoopKind) -> DomainLoop {
    let coedges = (0..corners.len())
        .map(|i| {
            let (line, placement) = Line::between(&corners[i], &corners[(i + 1) % corners.len()])
                .expect("distinct corners");
            DomainCoedge {
                kind: CoedgeKind::Edge {
                    edge: EdgeId(i as u64),
                    reversed: false,
                    range: None,
                },
                pcurve: Pcurve::new(
                    Curve::Line(line),
                    Rigid::new(placement).expect("rigid line"),
                ),
                start: DomainCovertex {
                    uv: corners[i],
                    vertex: None,
                },
            }
        })
        .collect();
    DomainLoop { kind, coedges }
}

fn square() -> DomainLoop {
    polygon(
        &[Point2::ZERO, Point2::X, Point2::ONE, Point2::Y],
        LoopKind::Outer,
    )
}

fn domains() -> Vec<(Surface, Domain)> {
    let plane = Surface::Plane(Plane);
    let disc = Domain::new(vec![DomainLoop {
        kind: LoopKind::Outer,
        coedges: vec![DomainCoedge {
            kind: CoedgeKind::Edge {
                edge: EdgeId(0),
                reversed: false,
                range: None,
            },
            pcurve: Pcurve::new(
                Curve::Circle(Circle::full(1.).expect("positive radius")),
                Rigid::IDENTITY,
            ),
            start: DomainCovertex {
                uv: Point2::X,
                vertex: None,
            },
        }],
    }]);
    let hole = polygon(
        &[
            Point2::new(0.25, 0.25),
            Point2::new(0.25, 0.75),
            Point2::new(0.75, 0.75),
            Point2::new(0.75, 0.25),
        ],
        LoopKind::Inner,
    );
    let cylinder = Surface::Cylinder(Cylinder::new(1.).expect("positive radius"));
    let circle = Curve::Circle(Circle::full(1.).expect("positive radius"));
    let mut loops = [0., 1.]
        .into_iter()
        .enumerate()
        .map(|(i, z)| {
            vec![DomainEdge {
                edge: EdgeId(i as u64),
                view: Some(Placed::borrowing(
                    &circle,
                    Rigid::new(golf_spaces::Isometry3::translation(0., 0., z))
                        .expect("rigid circle"),
                )),
                reversed: i == 1,
                range: (Umm(0.), Umm(circle.span())),
                ends: [VertexId(i as u64); 2],
                known: None,
                tolerance: 0.,
            }]
        })
        .collect::<Vec<_>>();
    let (line, placement) =
        Line::between(&Point3::X, &Point3::new(1., 0., 1.)).expect("seam ends differ");
    let seam = Curve::Line(line);
    let seam_use = |reversed| DomainEdge {
        edge: EdgeId(2),
        view: Some(Placed::borrowing(
            &seam,
            Rigid::new(placement).expect("rigid seam"),
        )),
        reversed,
        range: (Umm(0.), Umm(1.)),
        ends: [VertexId(0), VertexId(1)],
        known: None,
        tolerance: 0.,
    };
    let top = loops.pop().expect("top circle").remove(0);
    loops[0].extend([seam_use(false), top, seam_use(true)]);
    let options = DomainOptions {
        fit: FitOptions::default(),
        tolerance: 1e-7,
    };
    let (band, report) = face_domain(&cylinder, &Rigid::IDENTITY, true, &loops, &options)
        .expect("periodic band closes without a seam");
    assert_eq!(report.seams, [EdgeId(2)]);
    let sphere = Surface::Sphere(Sphere::new(1.).expect("positive radius"));
    let (whole, _) = face_domain(&sphere, &Rigid::IDENTITY, true, &[], &options)
        .expect("sphere has natural limits");
    vec![
        (plane.clone(), Domain::new(vec![square()])),
        (plane.clone(), disc),
        (plane, Domain::new(vec![square(), hole])),
        (cylinder, band),
        (sphere, whole),
    ]
}

fn samples(domain: &Domain, tolerance: f64) -> Vec<UVmm> {
    let (lo, hi) = domain.parameter_box().expect("bounded domain");
    let margin = Vector2::splat(0.1);
    let mut points = (0..=16)
        .flat_map(|i| {
            (0..=16).map(move |j| {
                UVmm(
                    lo - margin
                        + (hi - lo + 2. * margin) * Vector2::new(i as f64 / 16., j as f64 / 16.),
                )
            })
        })
        .collect::<Vec<_>>();
    points.extend(
        domain
            .loops()
            .iter()
            .flat_map(|l| &l.coedges)
            .flat_map(|coedge| {
                let (a, b) = coedge.ends();
                let u = Umm((a.0 + b.0) / 2.);
                let p = coedge.pcurve.point(u);
                let tangent = coedge.pcurve.tangent(u).normalize();
                let normal = Vector2::new(-tangent.y, tangent.x);
                [-1., 1.].into_iter().flat_map(move |sign| {
                    [1. - 1e-6, 1. + 1e-6]
                        .into_iter()
                        .map(move |factor| UVmm(p.0 + normal * (sign * tolerance * factor)))
                })
            }),
    );
    points
}

#[test]
fn trim_membership_equal_allowances_match_domain_locate() {
    for (surface, domain) in domains() {
        let placed = Placed::new(surface, Rigid::IDENTITY);
        for tolerance in [0., 1e-7, 1e-3] {
            let face = FaceGeometry {
                surface: placed.borrowed(),
                domain: (&domain).into(),
                trim_precision: Some(Arc::new(TrimPrecision {
                    coedges: domain
                        .loops()
                        .iter()
                        .map(|l| vec![tolerance; l.coedges.len()])
                        .collect(),
                })),
                bounds: None,
                leaves: None,
                parts: None,
            };
            for uv in samples(&domain, tolerance) {
                let expected = domain.locate(uv, tolerance);
                assert_eq!(
                    face.locate_trim(uv, tolerance),
                    expected,
                    "{uv:?} at {tolerance}"
                );
                assert_eq!(
                    face.contains_trim_uv(uv, tolerance),
                    expected != Location::Outside
                );
                assert_eq!(
                    face.contains_trim_uv(uv, tolerance),
                    face.locate_trim(uv, tolerance) != Location::Outside
                );
                let p = face.surface.point(uv);
                assert_eq!(
                    face.contains_trim(&p, tolerance),
                    face.contains(&p, tolerance)
                );
            }
        }
    }
}

#[test]
fn trim_membership_preserves_loose_local_edges_and_periodic_limits() {
    const LOOSE: f64 = 1e-3;
    let mut cases = domains();
    let (surface, domain) = cases.remove(3);
    let placed = Placed::new(surface, Rigid::IDENTITY);
    let (lo, hi) = domain.parameter_box().expect("band box");
    let floor = golf_spaces::rounding::of(golf_spaces::rounding::size_of([lo, hi]));
    let coedges = domain
        .loops()
        .iter()
        .map(|l| {
            l.coedges
                .iter()
                .map(|c| if c.edge().is_some() { LOOSE } else { floor })
                .collect()
        })
        .collect();
    let face = FaceGeometry {
        surface: placed.borrowed(),
        domain: (&domain).into(),
        trim_precision: Some(Arc::new(TrimPrecision { coedges })),
        bounds: None,
        leaves: None,
        parts: None,
    };
    for coedge in domain.loops().iter().flat_map(|l| &l.coedges) {
        let (a, b) = coedge.ends();
        let u = Umm((a.0 + b.0) / 2.);
        let p = coedge.pcurve.point(u).0;
        let d = coedge.pcurve.tangent(u).normalize() * (b.0 - a.0).signum();
        let outward = Vector2::new(d.y, -d.x);
        let allowance = if coedge.edge().is_some() {
            LOOSE
        } else {
            floor
        };
        assert_eq!(
            face.locate_trim(UVmm(p + outward * allowance / 2.), LOOSE),
            Location::On
        );
        assert_eq!(
            face.locate_trim(UVmm(p + outward * allowance * 2.), LOOSE),
            Location::Outside
        );
    }
    assert!(face.contains_trim(&placed.point(UVmm::new(lo.x, 0.5)), LOOSE));
    assert!(face.contains_trim(&placed.point(UVmm::new(hi.x, 0.5)), LOOSE));
}

#[test]
fn trim_membership_uses_the_near_coedges_precision() {
    const PRECISE: f64 = 1e-7;
    const LOOSE: f64 = 1e-3;
    let domain = Domain::new(vec![square()]);
    let placed = Placed::new(Surface::Plane(Plane), Rigid::IDENTITY);
    let face = FaceGeometry {
        surface: placed.borrowed(),
        domain: (&domain).into(),
        trim_precision: Some(Arc::new(TrimPrecision {
            coedges: vec![vec![PRECISE, PRECISE, LOOSE, PRECISE]],
        })),
        bounds: None,
        leaves: None,
        parts: None,
    };
    for (y, allowance, outward) in [(0., PRECISE, -1.), (1., LOOSE, 1.)] {
        for side in [-1., 1.] {
            for (factor, on) in [(0.5, true), (2., false)] {
                let uv = UVmm::new(0.5, y + side * outward * factor * allowance);
                let expected = if on {
                    Location::On
                } else if side < 0. {
                    Location::Inside
                } else {
                    Location::Outside
                };
                assert_eq!(face.locate_trim(uv, LOOSE), expected);
                assert_eq!(
                    face.contains_trim_uv(uv, LOOSE),
                    expected != Location::Outside
                );
            }
        }
    }
    // The loose edge's uncertainty also covers the neighbouring corner.
    assert_eq!(
        face.locate_trim(UVmm::new(-LOOSE / 4., 1.), LOOSE),
        Location::On
    );
}
