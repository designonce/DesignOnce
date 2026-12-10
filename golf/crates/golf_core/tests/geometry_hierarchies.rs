/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! The hierarchy part of the contract in src/geometry/CONTRACT.md: the leaves a NURBS curve keeps,
//! and the surfaces' hierarchies and the searches through them.

use core::f64::consts::FRAC_PI_2;
use core::f64::consts::PI;
use core::f64::consts::TAU;
use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::Arc;

use golf_core::geometry::Circle;
use golf_core::geometry::Cone;
use golf_core::geometry::Curve;
use golf_core::geometry::Cylinder;
use golf_core::geometry::FrameMode;
use golf_core::geometry::Line;
use golf_core::geometry::Loft;
use golf_core::geometry::LoftSection;
use golf_core::geometry::NURBS_LIMITS;
use golf_core::geometry::NurbsCurve;
use golf_core::geometry::Offset;
use golf_core::geometry::OffsetOptions;
use golf_core::geometry::Pcurve;
use golf_core::geometry::Placed;
use golf_core::geometry::QuadLeaf;
use golf_core::geometry::Sphere;
use golf_core::geometry::Surface;
use golf_core::geometry::SurfaceHierarchy;
use golf_core::geometry::Sweep;
use golf_core::geometry::SweepFrame;
use golf_core::geometry::Torus;
use golf_core::geometry::UVmm;
use golf_core::geometry::Umm;
use golf_spaces::Coords;
use golf_spaces::Isometry2;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector2;
use golf_spaces::Vector3;

/// How far past its sag a point of a leaf may be, and past its spread a normal, by rounding,
/// relative to the size of the surface's points.
const BOUND_ROUNDING: f64 = 1e-12;
/// The share of a bound a sampled point or normal must reach for the bound to be within a tenth of
/// tight.
const TIGHT: f64 = 0.9;
/// Samples each way across a leaf.
const SAMPLES: usize = 8;

/// A surface of each kind over a rectangle of its parameters.
struct Case {
    name: &'static str,
    surface: Surface,
    rectangle: [UVmm; 2],
    /// Whether some leaf's furthest point from its bilinear patch, and its normal furthest from its
    /// heading, are within a tenth of its sag and its spread. A NURBS net's sag allows for its
    /// weights and is twice a quadratic's, an offset's normals come from bounds on its derivatives,
    /// a sweep's and a loft's normals and a loft's sag are estimated with room to spare, and the
    /// normals of a sphere, a torus or a revolution are bounded by the sum of two turns.
    tight: [bool; 2],
}

fn cases() -> Vec<Case> {
    let rectangle = |lo: (f64, f64), hi: (f64, f64)| [UVmm::new(lo.0, lo.1), UVmm::new(hi.0, hi.1)];
    let cylinder = Cylinder::new(2.).expect("the radius is positive");
    let cone = Cone::new(2., 0.4).expect("the cone is valid");
    let sphere = Sphere::new(3.).expect("the radius is positive");
    let torus = Torus::new(5., 1.5).expect("the torus is valid");
    vec![
        Case {
            name: "plane",
            surface: Surface::Plane(golf_core::geometry::Plane),
            rectangle: rectangle((-2., -1.), (3., 4.)),
            tight: [false, false],
        },
        Case {
            name: "cylinder",
            surface: Surface::Cylinder(cylinder),
            rectangle: rectangle((0., -1.), (TAU * 2., 3.)),
            tight: [true, true],
        },
        Case {
            name: "cone",
            surface: Surface::Cone(cone),
            rectangle: rectangle((1., -3.), (9., 2.)),
            tight: [true, true],
        },
        Case {
            name: "sphere",
            surface: Surface::Sphere(sphere),
            rectangle: rectangle((0., -FRAC_PI_2 * 3.), (TAU * 3., FRAC_PI_2 * 3.)),
            tight: [true, false],
        },
        Case {
            name: "torus",
            surface: Surface::Torus(torus),
            rectangle: rectangle((0., 0.), (TAU * 5., TAU * 1.5)),
            tight: [true, false],
        },
        Case {
            name: "extrusion",
            surface: Surface::Extrusion(Box::new(arch())),
            rectangle: rectangle((0., -2.), (arch().section().span(), 3.)),
            tight: [true, true],
        },
        Case {
            name: "extrusion past a period",
            surface: Surface::Extrusion(Box::new(tube())),
            rectangle: rectangle((-0.3 * TAU, -1.), (1.2 * TAU, 2.)),
            tight: [true, true],
        },
        Case {
            name: "revolution",
            surface: Surface::Revolution(Box::new(revolved_arc())),
            rectangle: rectangle(
                (0., 0.),
                (
                    TAU * revolved_arc().u_scale(),
                    revolved_arc().profile().span(),
                ),
            ),
            tight: [true, false],
        },
        Case {
            name: "nurbs",
            surface: wavy(),
            rectangle: rectangle((0., 0.), (3., 3.)),
            tight: [false, false],
        },
        Case {
            name: "offset",
            surface: offset(),
            rectangle: offset_rectangle(),
            tight: [false, false],
        },
        Case {
            name: "sweep",
            surface: Surface::Sweep(Box::new(helix_sweep())),
            rectangle: helix_sweep().rectangle(),
            tight: [true, false],
        },
        Case {
            name: "loft",
            surface: Surface::Loft(Box::new(closed_loft())),
            rectangle: closed_loft().rectangle(),
            tight: [false, false],
        },
    ]
}

/// A cubic arch from `(0, 0)` up over `(5, 6)` to `(10, 0)`, standardised, as an extrusion's
/// section.
fn arch() -> golf_core::geometry::Extrusion {
    let points = [(0., 0.), (3., 8.), (7., 8.), (10., 0.)]
        .map(|(x, y)| Point2::new(x, y))
        .to_vec();
    let nurbs = golf_core::nurbs::Spline::new(
        golf_core::nurbs::KnotVector::bezier(3).expect("degree 3 is valid"),
        points,
        None,
    )
    .expect("four points make a cubic");
    let (section, placed) =
        golf_core::geometry::NurbsCurve::standardised(nurbs).expect("the arch has length");
    golf_core::geometry::Extrusion::new(Curve::Nurbs(section), placed).expect("one deep")
}

/// A full circle of radius 1 about `(1, 2)`, as an extrusion's section.
fn tube() -> golf_core::geometry::Extrusion {
    golf_core::geometry::Extrusion::new(
        Curve::Circle(Circle::full(1.).expect("the radius is positive")),
        Isometry2::from_parts(Vector2::new(1., 2.), golf_spaces::real::rotation2(0.)),
    )
    .expect("one deep")
}

/// Half a circle of radius 1 about `(3, 0)`, turned about the axis: a torus's outer half.
fn revolved_arc() -> golf_core::geometry::Revolution {
    let arc = Circle::new(1., PI).expect("a half circle is valid");
    golf_core::geometry::Revolution::new(
        Curve::Circle(arc),
        Isometry2::from_parts(
            Vector2::new(3., 0.),
            golf_spaces::real::rotation2(-FRAC_PI_2),
        ),
    )
    .expect("off the axis")
}

/// A rational bicubic-by-quadratic surface with three spans each way and a wavy net.
fn wavy() -> Surface {
    let points = (0..6)
        .flat_map(|i| {
            (0..5).map(move |j| {
                let (x, y) = (i as f64, j as f64);
                Point3::new(2. * x, y, ((x * 1.3).sin() + (y * 0.7).cos()) * 1.5)
            })
        })
        .collect();
    let weights = (0..6)
        .flat_map(|i| (0..5).map(move |j| 1. + 0.3 * ((i + j) % 3) as f64))
        .collect();
    let nurbs = golf_core::nurbs::SplineSurface::new(
        golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 0., 1., 2., 3., 3., 3., 3.], 3, false)
            .expect("cubic knots"),
        golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 1., 2., 3., 3., 3.], 2, false)
            .expect("quadratic knots"),
        points,
        Some(weights),
    )
    .expect("a degree 3 by 2 surface with matching knots");
    Surface::Nurbs(golf_core::geometry::NurbsSurface::new(nurbs))
}

/// A parabolic cylinder `(x, y, x²)` over `x` in -1..1 and `y` in 0..1.
fn parabolic() -> Arc<Surface> {
    let nurbs = golf_core::nurbs::SplineSurface::new(
        golf_core::nurbs::KnotVector::bezier(2).expect("quadratic knots"),
        golf_core::nurbs::KnotVector::bezier(1).expect("linear knots"),
        [(-1., 1.), (0., -1.), (1., 1.)]
            .into_iter()
            .flat_map(|(x, z)| [Point3::new(x, 0., z), Point3::new(x, 1., z)])
            .collect(),
        None,
    )
    .expect("a parabolic cylinder patch");
    Arc::new(Surface::Nurbs(golf_core::geometry::NurbsSurface::new(
        nurbs,
    )))
}

fn offset_rectangle() -> [UVmm; 2] {
    [UVmm::new(0., 0.), UVmm::new(1., 1.)]
}

/// The parabolic cylinder moved a quarter along its normal.
fn offset() -> Surface {
    Surface::Offset(Box::new(
        Offset::new(
            parabolic(),
            0.25,
            offset_rectangle(),
            &OffsetOptions::default(),
        )
        .expect("the parabola bends less than a quarter's curvature"),
    ))
}

/// A circle of radius 0.5 swept along two turns of a helix about z of radius 3 and pitch 2.
fn helix_sweep() -> Sweep {
    let helix = golf_core::geometry::Sinusoid::helix(3., 2., 2.).expect("a regular helix");
    let span = helix.span();
    let frame = SweepFrame::analytic(
        Placed::new(Curve::from(helix), golf_spaces::Rigid::IDENTITY),
        Vector3::X,
        FrameMode::RotationMinimizing,
    )
    .expect("a helix has a frame");
    let profile = Pcurve::new(
        Circle::full(0.5).expect("the radius is positive").into(),
        golf_spaces::Rigid::IDENTITY,
    );
    Sweep::new(profile, Arc::new(frame), [Umm(0.), Umm(span)]).expect("the tube is thin enough")
}

/// The loft through circles of radius 4, 2 and 6 at heights 0, 4 and 9.
fn closed_loft() -> Loft {
    let sections = [(0., 4.), (4., 2.), (9., 6.)]
        .into_iter()
        .map(|(z, radius)| {
            let c = Circle::full(radius).expect("the radius is positive");
            LoftSection {
                curve: Curve::Circle(c),
                isometry: golf_spaces::Rigid::new(Isometry3::translation(0., 0., z))
                    .expect("finite section placement"),
                range: (0., Curve::<Vector3>::Circle(c).span()),
            }
        })
        .collect();
    let v = vec![0., 4., 9.];
    let knots = golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 9., 9., 9.], 2, false)
        .expect("clamped quadratic knots");
    let matrix = nalgebra::DMatrix::from_fn(3, 3, |j, k| knots.basis_values(v[j])[k]);
    let spline = golf_core::geometry::LoftSpline {
        knots,
        inverse: matrix.try_inverse().expect("the basis is independent"),
    };
    Loft::new(sections, v, 8. * PI, true, Some(spline)).expect("the sections are apart")
}

fn hierarchy<'s>(case: &'s Case) -> Cow<'s, SurfaceHierarchy> {
    let [lo, hi] = case.rectangle;
    case.surface
        .hierarchy(lo, hi)
        .expect("every kind but a mesh has a hierarchy")
}

/// How far `p`, the surface's point at `st` across `leaf`, is from the leaf's bilinear patch: from
/// the patch's point at `st`, or nearer, from the point Gauss–Newton steps on the patch reach from
/// there.
fn off_patch(leaf: &QuadLeaf, st: Point2, p: Point3) -> f64 {
    let [p00, p10, p01, p11] = leaf.corners;
    let (mut s, mut t) = (st.x, st.y);
    let mut nearest = (leaf.at(st) - p).length();
    for _ in 0..PATCH_STEPS {
        let r = leaf.at(Point2::new(s, t)) - p;
        let ds = (p10 - p00) * (1. - t) + (p11 - p01) * t;
        let dt = (p01 - p00) * (1. - s) + (p11 - p10) * s;
        let (a, b, c) = (ds.dot(ds), ds.dot(dt), dt.dot(dt));
        let det = a * c - b * b;
        if det <= 0. {
            break;
        }
        let (gs, gt) = (ds.dot(r), dt.dot(r));
        s = (s - (c * gs - b * gt) / det).clamp(0., 1.);
        t = (t - (a * gt - b * gs) / det).clamp(0., 1.);
        nearest = nearest.min((leaf.at(Point2::new(s, t)) - p).length());
    }
    nearest
}

/// Gauss–Newton steps towards a bilinear patch's point nearest a point of its leaf.
const PATCH_STEPS: usize = 20;

/// How far a point of the surface is from `leaf`'s bilinear patch, as a share of its sag, and
/// how far its normal is from its heading, as a share of its spread, at most, at [`SAMPLES`] each
/// way across it; the share is infinite where a point is past its bound and the bound is zero.
fn reach(surface: &Surface, leaf: &QuadLeaf, size: f64) -> [f64; 2] {
    let share = |off: f64, bound: f64| match bound > 0. {
        true => off / bound,
        false if off <= BOUND_ROUNDING * size => 0.,
        false => f64::INFINITY,
    };
    (0..=SAMPLES)
        .flat_map(|i| (0..=SAMPLES).map(move |j| Point2::new(i as f64, j as f64) / SAMPLES as f64))
        .map(|st| {
            let uv = UVmm(leaf.lo + (leaf.hi - leaf.lo) * Vector2::new(st.x, st.y));
            let off = off_patch(leaf, st, surface.point(uv));
            let point = share((off - BOUND_ROUNDING * size).max(0.), leaf.bounds.sag);
            let [su, sv] = surface.derivatives(uv);
            let normal = match (su.cross(sv).try_normalize(), leaf.bounds.spread < PI) {
                (Some(n), true) => {
                    let turn = n.angle(leaf.bounds.heading);
                    share((turn - BOUND_ROUNDING).max(0.), leaf.bounds.spread)
                }
                _ => 0.,
            };
            [point, normal]
        })
        .fold([0f64; 2], |[a, b], [c, d]| [a.max(c), b.max(d)])
}

#[test]
fn every_kinds_points_and_normals_lie_within_the_bounds_of_its_leaves_and_their_quarters() {
    for case in cases() {
        let hierarchy = hierarchy(&case);
        let size = hierarchy.aabb().max.distance(hierarchy.aabb().min);
        let most = (0..hierarchy.len())
            .flat_map(|k| {
                let leaf = hierarchy.leaf(k);
                let parts = golf_core::nurbs::quartered(leaf.lo, leaf.hi)
                    .map(|(lo, hi)| case.surface.part(&hierarchy, k, lo, hi));
                std::iter::once(leaf).chain(parts)
            })
            .map(|leaf| reach(&case.surface, &leaf, size))
            .fold([0f64; 2], |[a, b], [c, d]| [a.max(c), b.max(d)]);
        assert!(
            most[0] <= 1. && most[1] <= 1.,
            "{}: points reach {} of a sag, normals {} of a spread",
            case.name,
            most[0],
            most[1]
        );
        for (tight, reached, what) in [
            (case.tight[0], most[0], "sag"),
            (case.tight[1], most[1], "spread"),
        ] {
            assert!(
                !tight || reached > TIGHT,
                "{}: a {what} made a tenth tighter still holds every sample, {reached} of it",
                case.name
            );
        }
    }
}

#[test]
fn a_spindle_torus_bounds_the_normals_of_its_leaves_past_its_axis_and_across_it() {
    let torus = golf_core::geometry::Revolution::torus(1., 2.).expect("the radii are positive");
    let (lo, hi) = (
        UVmm::new(0., 0.),
        UVmm::new(TAU * torus.u_scale(), torus.profile().span()),
    );
    let surface = Surface::Revolution(Box::new(torus));
    let hierarchy = surface
        .hierarchy(lo, hi)
        .expect("a revolution has a hierarchy");
    let size = hierarchy.aabb().max.distance(hierarchy.aabb().min);
    // The profile, a circle of radius 2 about x = 1, is at 1 + 2 cos(v / 2) from the axis.
    let distances = |leaf: &QuadLeaf| {
        let (from, to) = (leaf.lo.y, leaf.hi.y);
        (0..=SAMPLES).map(move |i| {
            let v = from + (to - from) * i as f64 / SAMPLES as f64;
            1. + 2. * (v / 2.).cos()
        })
    };
    let mut past = 0;
    let mut across = 0;
    for k in 0..hierarchy.len() {
        let leaf = hierarchy.leaf(k);
        let normals = reach(&surface, &leaf, size)[1];
        assert!(
            normals <= 1.,
            "leaf {k}: normals reach {normals} of its spread"
        );
        if distances(&leaf).all(|d| d < 0.) {
            assert!(
                leaf.bounds.spread < PI,
                "leaf {k} past the axis bounds no normal"
            );
            past += 1;
        } else if distances(&leaf).any(|d| d < 0.) {
            across += 1;
        }
    }
    assert!(
        past > 0 && across > 0,
        "{past} leaves past the axis and {across} across it"
    );
}

#[test]
fn a_plane_is_one_leaf_and_a_full_cylinder_eight() {
    let [plane, cylinder] = [0, 1].map(|k| {
        let case = &cases()[k];
        hierarchy(case).len()
    });
    assert_eq!(plane, 1);
    assert_eq!(cylinder, 8);
}

#[test]
fn two_leaves_share_a_corner_sample_only_where_their_points_there_are_the_same() {
    for case in cases() {
        let hierarchy = hierarchy(&case);
        let points = (0..hierarchy.len())
            .flat_map(|k| hierarchy.leaf(k).corners)
            .map(|p| [p.x, p.y, p.z].map(f64::to_bits))
            .collect::<HashSet<_>>();
        assert_eq!(hierarchy.samples().len(), points.len(), "{}", case.name);
        let same = (0..hierarchy.len()).all(|k| {
            let leaf = hierarchy.leaf(k);
            hierarchy
                .corner_samples(k)
                .iter()
                .zip(leaf.corners)
                .all(|(&i, p)| hierarchy.samples()[i as usize] == p)
        });
        assert!(same, "{}", case.name);
    }
}

/// `spline` as a geometry curve keeps the leaves of its spline, whose knots start at zero, cut to
/// [`NURBS_LIMITS`].
fn keeps_its_leaves<V: Coords>(spline: golf_core::nurbs::Spline<V>) {
    let curve = NurbsCurve::new(spline).expect("the knots move to start at zero");
    assert_eq!(
        curve.hierarchy().leaves(),
        curve.spline().chord_leaves(&NURBS_LIMITS)
    );
}

#[test]
fn a_nurbs_curve_keeps_its_leaves_cut_to_its_limits() {
    // A closed quadratic whose domain runs from 2 to 6.
    let points = [(1., 0., 0.), (0., 2., 1.), (-1., 1., 0.), (-1., -1., 2.)]
        .map(|(x, y, z)| Point3::new(x, y, z));
    keeps_its_leaves(
        golf_core::nurbs::Spline::new(
            golf_core::nurbs::KnotVector::new((0..9).map(f64::from).collect(), 2, true)
                .expect("knots in order"),
            points.iter().chain(&points[..2]).copied().collect(),
            None,
        )
        .expect("six points for the knots"),
    );
    // A rational cubic whose weights differ by a factor of 150.
    keeps_its_leaves(
        golf_core::nurbs::Spline::new(
            golf_core::nurbs::KnotVector::bezier(3).expect("a cubic"),
            [(0., 0.), (3., 1.), (1., 3.), (4., 2.)]
                .map(|(x, y)| Point2::new(x, y))
                .to_vec(),
            Some(vec![2., 7., 270., 300.]),
        )
        .expect("four points for a cubic"),
    );
}

#[test]
fn clones_share_a_kept_hierarchy_made_before_or_after_they_were() {
    let mut keeping = Vec::new();
    for case in cases() {
        let [lo, hi] = case.rectangle;
        let before = case.surface.clone();
        let Some(Cow::Borrowed(kept)) = case.surface.hierarchy(lo, hi) else {
            continue;
        };
        keeping.push(case.name);
        let after = case.surface.clone();
        for clone in [before, after] {
            let shared = matches!(
                clone.hierarchy(lo, hi),
                Some(Cow::Borrowed(other)) if std::ptr::eq(kept, other)
            );
            assert!(shared, "{}", case.name);
        }
    }
    assert_eq!(keeping, ["nurbs", "offset", "sweep", "loft"]);
}

/// A loft whose bounds are estimated, between a section with a bump narrower than its leaves and a
/// straight one.
fn bumped_loft() -> Loft {
    let section = |points: Vec<Point3>, knots: Vec<f64>| {
        let nurbs = golf_core::nurbs::Spline::new(
            golf_core::nurbs::KnotVector::new(knots, 1, false).expect("linear pieces"),
            points,
            None,
        )
        .expect("one point per knot span");
        LoftSection {
            curve: Curve::Nurbs(golf_core::geometry::NurbsCurve::new(nurbs).expect("one deep")),
            isometry: golf_spaces::Rigid::IDENTITY,
            range: (0., 1.),
        }
    };
    let bumped = section(
        [(0., 0.), (0.07, 0.), (0.09, 0.5), (0.11, 0.), (1., 0.)]
            .map(|(x, y)| Point3::new(x, y, 0.))
            .to_vec(),
        vec![0., 0., 0.07, 0.09, 0.11, 1., 1.],
    );
    let straight = section(
        vec![Point3::new(0., 0., 1.), Point3::new(1., 0., 1.)],
        vec![0., 0., 1., 1.],
    );
    Loft::new(vec![bumped, straight], vec![0., 1.], 1., false, None)
        .expect("the sections are apart")
}

#[test]
fn an_estimated_rectangle_inside_a_loft_holds_a_bump_its_whole_leaves_miss() {
    let surface = Surface::Loft(Box::new(bumped_loft()));
    let (lo, hi) = (UVmm::new(0.07, 0.), UVmm::new(0.11, 1.));
    let top = UVmm::new(0.09, 0.);
    let peak = surface.point(top);
    // How far the peak is past the sag of each leaf of `hierarchy` over it.
    let past = |hierarchy: &SurfaceHierarchy| {
        let past = (0..hierarchy.len())
            .map(|k| hierarchy.leaf(k))
            .filter(|leaf| (0..2).all(|i| leaf.lo[i] <= top.0[i] && top.0[i] <= leaf.hi[i]))
            .map(|leaf| {
                let st = (top.0 - leaf.lo) / (leaf.hi - leaf.lo);
                off_patch(&leaf, Point2::new(st.x, st.y), peak) - leaf.bounds.sag
            })
            .collect::<Vec<_>>();
        assert!(!past.is_empty());
        past
    };
    let inside = surface.hierarchy(lo, hi).expect("a loft has a hierarchy");
    for off in past(&inside) {
        assert!(off <= BOUND_ROUNDING, "the peak is {off} past a leaf's sag");
    }
    let [from, to] = bumped_loft().rectangle();
    let whole = surface.hierarchy(from, to).expect("a loft has a hierarchy");
    assert!(
        past(&whole).iter().any(|&off| off > BOUND_ROUNDING),
        "a whole leaf holds the peak"
    );
}

#[test]
fn a_line_extruded_or_revolved_is_cut_by_its_kinds_limits() {
    let (line, along) =
        Line::between(&Point2::new(2., -1.), &Point2::new(3., 2.)).expect("the ends are apart");
    let revolution = Surface::Revolution(Box::new(
        golf_core::geometry::Revolution::new(Curve::Line(line), along).expect("off the axis"),
    ));
    let scale = match &revolution {
        Surface::Revolution(r) => r.u_scale(),
        _ => unreachable!("a revolution"),
    };
    let around = revolution
        .hierarchy(UVmm::new(0., 0.), UVmm::new(TAU * scale, line.length()))
        .expect("a revolution has a hierarchy");
    // A cone's eighths of a turn.
    assert_eq!(around.len(), 8);
    let extrusion = Surface::Extrusion(Box::new(
        golf_core::geometry::Extrusion::new(Curve::Line(line), along).expect("one deep"),
    ));
    let flat = extrusion
        .hierarchy(UVmm::new(0., -5.), UVmm::new(line.length(), 5.))
        .expect("an extrusion has a hierarchy");
    // A plane's one leaf.
    assert_eq!(flat.len(), 1);
}

/// The least distance from `p` to the points of a grid of `counts` over `rectangle` of `surface`,
/// and the longest step between neighbouring points of the grid: no point of the surface is
/// nearer `p` than the first less the second.
fn sampled_distance(
    surface: &Surface,
    [lo, hi]: [UVmm; 2],
    counts: [usize; 2],
    p: &Point3,
) -> (f64, f64) {
    let at = |i: usize, j: usize| {
        surface.point(UVmm::new(
            lo.u() + (hi.u() - lo.u()) * i as f64 / counts[0] as f64,
            lo.v() + (hi.v() - lo.v()) * j as f64 / counts[1] as f64,
        ))
    };
    let points = (0..=counts[0])
        .map(|i| (0..=counts[1]).map(|j| at(i, j)).collect::<Vec<_>>())
        .collect::<Vec<_>>();
    let nearest = points
        .iter()
        .flatten()
        .map(|q| (q - p).length())
        .fold(f64::INFINITY, f64::min);
    let step = (0..=counts[0])
        .flat_map(|i| (0..=counts[1]).map(move |j| (i, j)))
        .flat_map(|(i, j)| {
            let here = points[i][j];
            [
                points.get(i + 1).map(|row| (row[j] - here).length()),
                points[i].get(j + 1).map(|q| (q - here).length()),
            ]
        })
        .flatten()
        .fold(0., f64::max);
    (nearest, step)
}

/// The degree one patch through `corners`, in u-major order.
fn bilinear(corners: [(f64, f64); 4]) -> Surface {
    let nurbs = golf_core::nurbs::SplineSurface::new(
        golf_core::nurbs::KnotVector::bezier(1).expect("linear knots"),
        golf_core::nurbs::KnotVector::bezier(1).expect("linear knots"),
        corners.map(|(x, y)| Point3::new(x, y, 0.)).to_vec(),
        None,
    )
    .expect("a bilinear patch");
    Surface::Nurbs(golf_core::geometry::NurbsSurface::new(nurbs))
}

#[test]
fn a_patch_a_millionth_wide_comes_within_a_hundredth_of_its_width_of_its_own_point() {
    let thin = bilinear([(0., 0.), (0., 1e-6), (1., 0.), (1., 1e-6)]);
    let p = Point3::new(0.5, 2.5e-7, 0.);
    assert!(thin.comes_within(&p, 1e-8));
}

#[test]
fn a_patch_through_the_origin_comes_within_no_distance_of_it() {
    let flat = bilinear([(-1., -1.), (-1., 1.), (1., -1.), (1., 1.)]);
    assert_eq!(flat.point(UVmm::new(0.5, 0.5)), Point3::ZERO);
    assert!(flat.comes_within(&Point3::ZERO, 0.));
}

#[test]
fn a_surface_comes_within_a_distance_of_a_point_as_dense_sampling_says() {
    /// How much further than the nearest sample a distance must be to be certainly reached.
    const PAST: f64 = 1.01;
    /// Samples each way across a surface's rectangle.
    const COUNTS: [usize; 2] = [240, 240];
    for case in cases()
        .into_iter()
        .filter(|c| ["cylinder", "nurbs", "offset", "sweep", "loft"].contains(&c.name))
    {
        let [lo, hi] = case.rectangle;
        let mut refused = 0;
        for (i, j, off) in [(1, 1, 0.3), (2, 3, -0.6), (3, 2, 1.), (1, 3, -0.2)] {
            let uv = UVmm::new(
                lo.u() + (hi.u() - lo.u()) * i as f64 / 4.,
                lo.v() + (hi.v() - lo.v()) * j as f64 / 4.,
            );
            let [su, sv] = case.surface.derivatives(uv);
            let normal = su.cross(sv).normalize();
            let p = case.surface.point(uv) + normal * off;
            let (nearest, step) = sampled_distance(&case.surface, case.rectangle, COUNTS, &p);
            assert!(
                case.surface.comes_within(&p, nearest * PAST),
                "{}: {p:?} is {nearest} from a sample",
                case.name
            );
            let short = nearest - 2. * step;
            if short > 0. {
                assert!(
                    !case.surface.comes_within(&p, short),
                    "{}: {p:?} is at least {short} from the surface",
                    case.name
                );
                refused += 1;
            }
        }
        assert!(
            refused > 0,
            "{}: sampled too coarsely to refuse a distance",
            case.name
        );
    }
}
