/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Chamfers whose distances are from the faces, the `chamfer_offsets` part of the contract in
//! CONTRACT.md.

mod common;

use core::f64::consts::PI;

use common::edit_fork;
use golf_core::geometry::Curve;
use golf_core::geometry::Surface;
use golf_core::geometry::Umm;
use golf_core::part::EdgeKey;
use golf_core::part::FaceKey;
use golf_core::part::Issue;
use golf_core::part::Part;
use golf_ops::BooleanOp;
use golf_ops::OpError;
use golf_sketch::Sketch;
use golf_sketch::SketchSurface;
use golf_sketch::regions;
use golf_sketch::wires;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::real;
use golf_spaces::rounding;

/// How near a result's volume, integrated over its faces, must be to the true volume, relative to
/// it.
const VOLUME: f64 = 1e-9;

fn check(part: &Part, volume: f64, faces: usize, edges: usize) {
    assert_eq!(part.validate(), Vec::<Issue>::new());
    let mass = part.mass_properties().expect("every face has a domain");
    assert!(
        (mass.volume - volume).abs() <= VOLUME * volume,
        "the volume is {}, not {volume}",
        mass.volume
    );
    assert_eq!((part.faces().count(), part.edges().count()), (faces, edges));
}

fn point(part: &Part, v: golf_core::part::VertexKey) -> Point3 {
    part.vertex(v).expect("the vertex exists").point_local()
}

/// The edges whose two ends `keep` accepts.
fn edges(part: &Part, keep: impl Fn(Point3, Point3) -> bool) -> Vec<EdgeKey> {
    part.edges()
        .filter(|(_, rec)| {
            let [a, b] = rec.ends().map(|v| point(part, v));
            keep(a, b)
        })
        .map(|(e, _)| e)
        .collect()
}

/// The face whose point inside `keep` accepts.
fn face(part: &Part, keep: impl Fn(Point3) -> bool) -> FaceKey {
    part.faces()
        .find(|(f, _)| {
            part.face(*f)
                .ok()
                .and_then(|face| face.point_inside_local())
                .is_some_and(|(_, p)| keep(p))
        })
        .map(|(f, _)| f)
        .expect("the part has such a face")
}

/// The vertices' points, in order of x, then y, then z.
fn vertices(part: &Part) -> Vec<Point3> {
    let mut points = part
        .vertices()
        .map(|(_, rec)| rec.point_local())
        .collect::<Vec<_>>();
    points.sort_by(|a, b| {
        a.x.total_cmp(&b.x)
            .then(a.y.total_cmp(&b.y))
            .then(a.z.total_cmp(&b.z))
    });
    points
}

/// Whether `part` has a vertex at `p`, within rounding of the part's size.
fn has_vertex(part: &Part, p: Point3) -> bool {
    let points = vertices(part);
    let bound = rounding::of(rounding::size_of(points.iter().copied()));
    points.iter().any(|q| (q - p).length() <= bound)
}

/// A polygon extruded 5 up from the plane z = 0.
fn prism(corners: &[Point2]) -> Part {
    let mut sketch = Sketch::new(SketchSurface::XY);
    sketch.polygon(corners);
    let region = regions(&wires(&sketch, 1e-9).expect("the curves are valid"))
        .pop()
        .expect("the curves bound a region");
    golf_ops::extrude(&region, &Isometry3::IDENTITY, 5.)
        .expect("it extrudes")
        .0
}

#[test]
fn offsets_from_square_faces_are_the_setbacks_along_the_other_face() {
    let (w, h, (top, side)) = (10., 5., (1., 2.));
    let part = golf_ops::cuboid(w, w, h).expect("the box is valid").0;
    let rim = edges(&part, |a, b| a.z == h && b.z == h);
    let reference = face(&part, |p| p.z == h);
    let (offset, _) = edit_fork(&part, |target| {
        golf_ops::chamfer_offsets(target, &rim, [top, side], Some(reference))
    })
    .expect("the top bevels");
    let (setback, _) = edit_fork(&part, |target| {
        golf_ops::chamfer_two_distances(target, &rim, [side, top], Some(reference))
    })
    .expect("the top bevels");
    // The top is cut back by `side`, the sides down by `top`.
    let kept = top / 6. * ((w - 2. * side).powi(2) + w * w + 4. * (w - side).powi(2));
    check(&offset, w * w * (h - top) + kept, 10, 20);
    let (a, b) = (vertices(&offset), vertices(&setback));
    let bound = rounding::of(rounding::size_of(a.iter().chain(&b).copied()));
    assert_eq!(a.len(), b.len());
    assert!(a.iter().zip(&b).all(|(p, q)| (p - q).length() <= bound));
}

#[test]
fn offsets_from_faces_at_sixty_degrees_set_back_by_the_closed_form() {
    let theta = PI / 3.;
    let (s, c) = real::sin_cos(theta);
    let p = |x: f64, y: f64| Point2::new(x, y);
    let part = prism(&[
        p(0., 0.),
        p(10., 0.),
        p(10. + 6. * c, 6. * s),
        p(6. * c, 6. * s),
    ]);
    let corner = edges(&part, |a, b| {
        a.x == 0. && a.y == 0. && b.x == 0. && b.y == 0.
    });
    assert_eq!(corner.len(), 1);
    let along_x = face(&part, |q| q.y == 0. && q.z > 0. && q.z < 5.);
    let (d0, d1) = (1., 0.5);
    let (bevel, _) = edit_fork(&part, |target| {
        golf_ops::chamfer_offsets(target, &corner, [d0, d1], Some(along_x))
    })
    .expect("the corner bevels");
    // The point d0 from the face along x and d1 from the other has its feet on each face this far
    // from the edge.
    let s0 = (d1 + d0 * c) / s;
    let s1 = (d0 + d1 * c) / s;
    check(&bevel, 5. * (60. * s - s0 * s1 * s / 2.), 7, 15);
    for z in [0., 5.] {
        assert!(has_vertex(&bevel, Point3::new(s0, 0., z)));
        assert!(has_vertex(&bevel, Point3::new(s1 * c, s1 * s, z)));
    }
}

#[test]
fn offsets_at_a_concave_edge_add_a_triangle_of_the_other_faces_distances() {
    let p = |x: f64, y: f64| Point2::new(x, y);
    let part = prism(&[
        p(0., 0.),
        p(10., 0.),
        p(10., 4.),
        p(4., 4.),
        p(4., 10.),
        p(0., 10.),
    ]);
    let inner = edges(&part, |a, b| {
        a.x == 4. && a.y == 4. && b.x == 4. && b.y == 4.
    });
    let reference = face(&part, |q| q.x == 4. && q.z > 0. && q.z < 5.);
    let (d0, d1) = (1., 2.);
    let (bevel, _) = edit_fork(&part, |target| {
        golf_ops::chamfer_offsets(target, &inner, [d0, d1], Some(reference))
    })
    .expect("the inner edge bevels");
    check(&bevel, 5. * (64. + d0 * d1 / 2.), 9, 21);
    for z in [0., 5.] {
        assert!(has_vertex(&bevel, Point3::new(4., 4. + d1, z)));
        assert!(has_vertex(&bevel, Point3::new(4. + d0, 4., z)));
    }
}

#[test]
fn offsets_round_a_cylinders_rim_are_the_setbacks_along_the_other_face() {
    let (r, h, (top, side)) = (5., 5., (1., 2.));
    let part = golf_ops::cylinder(r, h).expect("the cylinder is valid").0;
    let rim = edges(&part, |a, b| a.z == h && b.z == h);
    let reference = face(&part, |p| p.z == h);
    let (bevel, _) = edit_fork(&part, |target| {
        golf_ops::chamfer_offsets(target, &rim, [top, side], Some(reference))
    })
    .expect("the rim bevels");
    // A right triangle of legs `side` along the top and `top` down the side, turned about the
    // axis.
    let cut = top * side / 2. * 2. * PI * (r - side / 3.);
    check(&bevel, PI * r * r * h - cut, 4, 3);
}

/// The radius of the cylinder the plane cuts aslant.
const RADIUS: f64 = 5.;
/// How near the cutting plane a point of the cut part must be to be picked as on it: a choice of
/// the fixture, far above the Boolean's rounding and far below the part's size.
const PICK: f64 = 1e-9;
/// How far the plane that cuts the cylinder is from the origin along its normal.
const CUT: f64 = 20.;

/// The normal of the plane that cuts the cylinder, which leans from the cylinder's axis by a run
/// of 1 to a rise of 2.
fn cut_normal() -> Vector3 {
    Vector3::new(-1., 0., 2.).normalize()
}

/// A cylinder of radius 5 up the z axis for 40, less what is beyond the plane `CUT` along
/// `cut_normal()`: its top face is that plane, its rim one closed edge, an ellipse.
fn cut_cylinder() -> Part {
    let n = cut_normal();
    let cylinder = golf_ops::cylinder(RADIUS, 40.)
        .expect("the cylinder is valid")
        .0;
    let turn = golf_spaces::Rotation3::from_rotation_y(real::atan2(n.x, n.z));
    let at = Isometry3::from_parts(n * CUT, turn)
        * Isometry3::from_translation(Vector3::new(-50., -50., 0.));
    let block = common::placed(
        &golf_ops::cuboid(100., 100., 40.)
            .expect("the box is valid")
            .0,
        &at,
    );
    edit_fork(&cylinder, |target| {
        golf_ops::boolean_all(target, &[&block], BooleanOp::Cut)
    })
    .expect("the box cuts the cylinder")
    .0
}

/// How far `p` is beyond the cutting plane.
fn beyond(p: Point3) -> f64 {
    p.dot(cut_normal()) - CUT
}

fn rim(part: &Part) -> Vec<EdgeKey> {
    edges(part, |a, b| a == b && beyond(a).abs() <= PICK)
}

/// The point `d` inside the cylinder from its point `p`.
fn inside(p: Point3, d: f64) -> Point3 {
    let scale = (RADIUS - d) / RADIUS;
    Point3::new(p.x * scale, p.y * scale, p.z)
}

#[test]
fn offsets_round_an_aslant_rim_keep_their_distances_from_both_faces() {
    let part = cut_cylinder();
    let rim = rim(&part);
    assert_eq!(rim.len(), 1);
    let top = face(&part, |p| beyond(p).abs() <= PICK);
    let (d_plane, d_side) = (2., 1.);
    let (bevel, _) = edit_fork(&part, |target| {
        golf_ops::chamfer_offsets(target, &rim, [d_plane, d_side], Some(top))
    })
    .expect("the rim bevels");
    assert_eq!(bevel.validate(), Vec::<Issue>::new());
    assert_eq!((bevel.faces().count(), bevel.edges().count()), (4, 3));
    let mesh = golf_core::body_mesh::mesh(
        &bevel,
        &golf_core::mesh::Tolerance::new(0.05, 0.3),
        golf_core::body_mesh::UvSource::Pcurve,
    )
    .expect("the part meshes");
    assert_eq!(mesh.mesh.open_edges(), Vec::<[u32; 2]>::new());
    // The new edges, each an ellipse: the one on the plane and the one on the cylinder.
    let samples = |e: EdgeKey| {
        let rec = bevel.edge_record(e).expect("the edge exists");
        let (from, to) = rec.range();
        let points = (0..32)
            .map(|k| {
                rec.curve_local()
                    .point(Umm(from.0 + (to.0 - from.0) * k as f64 / 32.))
            })
            .collect::<Vec<_>>();
        let ellipse = matches!(
            rec.curve_local().as_free(),
            Some((c, _)) if matches!(c.as_ref(), Curve::Ellipse(_))
        );
        (points, ellipse)
    };
    let new = bevel
        .edges()
        .map(|(e, _)| samples(e))
        .filter(|(points, _)| points.iter().any(|p| p.z != 0.))
        .collect::<Vec<_>>();
    assert_eq!(new.len(), 2);
    assert!(new.iter().all(|(_, ellipse)| *ellipse));
    let bound = rounding::of(rounding::size_of(new.iter().flat_map(|(p, _)| p).copied()));
    let (on_plane, on_side): (Vec<_>, Vec<_>) = new
        .iter()
        .map(|(points, _)| points)
        .partition(|points| points.iter().all(|p| beyond(*p).abs() <= bound));
    assert_eq!((on_plane.len(), on_side.len()), (1, 1));
    // On the plane, each point is the foot of a point `d_plane` from the plane and `d_side`
    // inside the cylinder.
    for p in on_plane[0] {
        let spine = *p - cut_normal() * d_plane;
        let apart = real::hypot(spine.x, spine.y);
        assert!((apart - (RADIUS - d_side)).abs() <= bound, "{apart}");
    }
    // On the cylinder, each point is the foot of a point `d_side` inside it and `d_plane` from
    // the plane.
    for p in on_side[0] {
        let apart = real::hypot(p.x, p.y);
        assert!((apart - RADIUS).abs() <= bound, "{apart}");
        let along = beyond(inside(*p, d_side));
        assert!((along + d_plane).abs() <= bound, "{along}");
    }
    // The chamfer's rulings join the feet of one point on the two faces: from where a ruling
    // meets the plane and where it meets the cylinder, the points they are the feet of agree.
    let (_, record) = bevel
        .faces()
        .find(|(_, rec)| matches!(*rec.surface_local().as_geometry(), Surface::Loft(_)))
        .expect("the chamfer is a ruled loft");
    let sides = record
        .loops()
        .iter()
        .map(|l| {
            l[0].pcurve
                .clone()
                .expect("the chamfer's edges have pcurves")
        })
        .collect::<Vec<_>>();
    let ends = |k: usize| {
        let (from, to) = (
            sides[k].point(Umm(0.)),
            sides[k].point(Umm(sides[k].span())),
        );
        (from.u().min(to.u()), from.u().max(to.u()), from.v())
    };
    let [(u0, u1, va), (_, _, vb)] = [ends(0), ends(1)];
    let surface = record.surface_local();
    // Each of the chamfer's edges is where its pcurve puts it on the chamfer.
    for coedge in record.loops().iter().flatten() {
        let edge = bevel
            .edge_record(coedge.edge_key())
            .expect("the edge exists");
        let pcurve = coedge
            .pcurve
            .as_ref()
            .expect("the chamfer's edges have pcurves");
        let (from, to) = edge.range();
        for k in 0..=16 {
            let t = Umm(from.0 + (to.0 - from.0) * k as f64 / 16.);
            let gap = (surface.point(pcurve.point(t)) - edge.curve_local().point(t)).length();
            assert!(gap <= bound, "{gap}");
        }
    }
    for k in 0..32 {
        let u = u0 + (u1 - u0) * k as f64 / 32.;
        let [a, b] = [va, vb].map(|v| surface.point(golf_core::geometry::UVmm::new(u, v)));
        let (plane, side) = match beyond(a).abs() <= bound {
            true => (a, b),
            false => (b, a),
        };
        let from_side = inside(side, d_side);
        let from_plane = plane - cut_normal() * d_plane;
        assert!(
            (from_side - from_plane).length() <= bound,
            "{from_side:?} {from_plane:?}"
        );
    }
}

/// The furthest each edge of `part`'s ruled face is from where its pcurve puts it on the face,
/// with the edge's tolerance.
fn pcurve_gaps(part: &Part) -> Vec<(f64, f64)> {
    let (_, record) = part
        .faces()
        .find(|(_, rec)| matches!(*rec.surface_local().as_geometry(), Surface::Loft(_)))
        .expect("the chamfer is a ruled loft");
    let surface = record.surface_local();
    record
        .loops()
        .iter()
        .flatten()
        .map(|coedge| {
            let edge = part
                .edge_record(coedge.edge_key())
                .expect("the edge exists");
            let pcurve = coedge
                .pcurve
                .as_ref()
                .expect("the chamfer's edges have pcurves");
            let (from, to) = edge.range();
            let gap = (0..=32)
                .map(|k| {
                    let t = Umm(from.0 + (to.0 - from.0) * k as f64 / 32.);
                    (surface.point(pcurve.point(t)) - edge.curve_local().point(t)).length()
                })
                .fold(0., f64::max);
            (gap, edge.tolerance())
        })
        .collect()
}

/// The furthest the points of each edge of `part` are from the surfaces of its faces, with the
/// edge's tolerance.
fn edge_gaps(part: &Part) -> Vec<(f64, f64)> {
    part.faces()
        .flat_map(|(_, rec)| {
            let surface = rec.surface_local();
            rec.loops()
                .iter()
                .flatten()
                .map(|coedge| {
                    let edge = part
                        .edge_record(coedge.edge_key())
                        .expect("the edge exists");
                    let (from, to) = edge.range();
                    let gap = (0..=32)
                        .map(|k| {
                            let p = edge
                                .curve_local()
                                .point(Umm(from.0 + (to.0 - from.0) * k as f64 / 32.));
                            let local = surface.isometry.inverse_transform_point(p);
                            let uv = surface
                                .geometry
                                .as_ref()
                                .project(&local, None)
                                .expect("the point projects onto the face's surface");
                            (surface.geometry.as_ref().point(uv) - local).length()
                        })
                        .fold(0., f64::max);
                    (gap, edge.tolerance())
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

#[test]
fn an_aslant_rim_of_a_placed_body_bevels_as_where_it_is_not_placed() {
    let part = cut_cylinder();
    let rim = rim(&part);
    let top = face(&part, |p| beyond(p).abs() <= PICK);
    let owner = part.owners().next().expect("the part has an owner");
    let at = Isometry3::from_parts(
        Vector3::new(3., -2., 7.),
        golf_spaces::Rotation3::from_rotation_x(0.7),
    );
    let (placed, _) = edit_fork(&part, |target| {
        target.edit(|op| op.move_owner_by(owner, &at))
    })
    .expect("the placement is rigid");
    let bevel = |part: &Part| {
        edit_fork(part, |target| {
            golf_ops::chamfer_offsets(target, &rim, [2., 1.], Some(top))
        })
        .expect("the rim bevels")
        .0
    };
    let volume = bevel(&part)
        .mass_properties()
        .expect("every face has a domain")
        .volume;
    let moved = bevel(&placed);
    check(&moved, volume, 4, 3);
    // Each of the chamfer's edges is where its pcurve puts it on the chamfer, in the body's frame.
    let bound = rounding::of(RADIUS + CUT);
    for (gap, _) in pcurve_gaps(&moved) {
        assert!(gap <= bound, "{gap}");
    }
}

/// The block `cut_cylinder` cuts away, joined to cylinders up z for 40 from the plane z = 0, each
/// through the block's face on the plane: one of `radius` about the z axis, and one of `radius`
/// about each point of `others`. Where each comes out of the block is a concave rim.
fn bosses(radius: f64, others: &[Point2]) -> Part {
    let n = cut_normal();
    let turn = golf_spaces::Rotation3::from_rotation_y(real::atan2(n.x, n.z));
    let at = Isometry3::from_parts(n * CUT, turn)
        * Isometry3::from_translation(Vector3::new(-50., -50., 0.));
    let block = common::placed(
        &golf_ops::cuboid(100., 100., 40.)
            .expect("the box is valid")
            .0,
        &at,
    );
    let rod = || {
        golf_ops::cylinder(radius, 40.)
            .expect("the cylinder is valid")
            .0
    };
    let tools = std::iter::once(block)
        .chain(others.iter().map(|c| {
            common::placed(
                &rod(),
                &Isometry3::from_translation(Vector3::new(c.x, c.y, 0.)),
            )
        }))
        .collect::<Vec<_>>();
    // The first cylinder takes the others, so that the result is in its frame, which is the
    // world's.
    edit_fork(&rod(), |target| {
        golf_ops::boolean_all(target, &tools.iter().collect::<Vec<_>>(), BooleanOp::Fuse)
    })
    .expect("the block and the cylinders join")
    .0
}

/// Where a cylinder comes out of the block, the chamfer's spine is `d_plane` out from the plane
/// and `d_side` out from the cylinder, and its edges are the spine's feet on each.
#[test]
fn offsets_round_a_concave_aslant_rim_keep_their_distances_from_both_faces() {
    let part = bosses(RADIUS, &[]);
    let rim = rim(&part);
    assert_eq!(rim.len(), 1);
    let plane = face(&part, |p| beyond(p).abs() <= PICK);
    let (d_plane, d_side) = (2., 1.);
    let (bevel, _) = edit_fork(&part, |target| {
        golf_ops::chamfer_offsets(target, &rim, [d_plane, d_side], Some(plane))
    })
    .expect("the rim bevels");
    assert_eq!(bevel.validate(), Vec::<Issue>::new());
    assert_eq!((bevel.faces().count(), bevel.edges().count()), (9, 15));
    let new = bevel
        .edges()
        .filter(|(_, rec)| {
            let [a, b] = rec.ends().map(|v| point(&bevel, v));
            a == b && a.z > 0.
        })
        .map(|(_, rec)| {
            let (from, to) = rec.range();
            (0..32)
                .map(|k| {
                    rec.curve_local()
                        .point(Umm(from.0 + (to.0 - from.0) * k as f64 / 32.))
                })
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    assert_eq!(new.len(), 2);
    let bound = rounding::of(rounding::size_of(new.iter().flatten().copied()));
    let (on_plane, on_side): (Vec<_>, Vec<_>) = new
        .iter()
        .partition(|points| points.iter().all(|p| beyond(*p).abs() <= bound));
    assert_eq!((on_plane.len(), on_side.len()), (1, 1));
    for p in on_plane[0] {
        let spine = *p - cut_normal() * d_plane;
        let apart = real::hypot(spine.x, spine.y);
        assert!((apart - (RADIUS + d_side)).abs() <= bound, "{apart}");
    }
    for p in on_side[0] {
        let apart = real::hypot(p.x, p.y);
        assert!((apart - RADIUS).abs() <= bound, "{apart}");
        let along = beyond(inside(*p, -d_side));
        assert!((along + d_plane).abs() <= bound, "{along}");
    }
    for (gap, _) in pcurve_gaps(&bevel) {
        assert!(gap <= bound, "{gap}");
    }
}

/// Two cylinders out of one face of the block: both rims bevel in one call, each with its own
/// chamfer, and the block's face takes both new edges.
#[test]
fn offsets_round_two_rims_on_one_face_bevel_together() {
    let part = bosses(2., &[Point2::new(8., 0.)]);
    let rims = rim(&part);
    assert_eq!(rims.len(), 2);
    let plane = face(&part, |p| beyond(p).abs() <= PICK);
    let (bevel, _) = edit_fork(&part, |target| {
        golf_ops::chamfer_offsets(target, &rims, [1., 0.5], Some(plane))
    })
    .expect("both rims bevel");
    assert_eq!(bevel.validate(), Vec::<Issue>::new());
    assert_eq!((bevel.faces().count(), bevel.edges().count()), (12, 18));
    let plane = face(&bevel, |p| beyond(p).abs() <= PICK);
    let loops = bevel
        .face_record(plane)
        .expect("the face exists")
        .loops()
        .len();
    assert_eq!(loops, 3);
}

/// A periodic quadratic whose control points are the corners of a square of side 10 about the
/// origin, extruded 40 up and cut by the plane `cut_cylinder` is cut by: its radius of curvature
/// is from 5/√2 to 10, its rim one closed edge.
fn cut_extrusion() -> Part {
    let corners = [(5., 5.), (-5., 5.), (-5., -5.), (5., -5.)];
    let nurbs = golf_core::nurbs::NurbsCurve::new(
        golf_core::nurbs::KnotVector::new((-2..=6).map(f64::from).collect(), 2, true)
            .expect("periodic quadratic knots"),
        (0..6)
            .map(|i| {
                let (x, y) = corners[i % 4];
                Point2::new(x, y)
            })
            .collect(),
        None,
    )
    .expect("a periodic quadratic");
    let mut sketch = Sketch::new(SketchSurface::XY);
    sketch.add(golf_sketch::Entity::Spline(nurbs));
    let region = regions(&wires(&sketch, 1e-9).expect("the curve is valid"))
        .pop()
        .expect("the curve bounds a region");
    let solid = golf_ops::extrude(&region, &Isometry3::IDENTITY, 40.)
        .expect("it extrudes")
        .0;
    let n = cut_normal();
    let turn = golf_spaces::Rotation3::from_rotation_y(real::atan2(n.x, n.z));
    let at = Isometry3::from_parts(n * CUT, turn)
        * Isometry3::from_translation(Vector3::new(-50., -50., 0.));
    let block = common::placed(
        &golf_ops::cuboid(100., 100., 40.)
            .expect("the box is valid")
            .0,
        &at,
    );
    edit_fork(&solid, |target| {
        golf_ops::boolean_all(target, &[&block], BooleanOp::Cut)
    })
    .expect("the box cuts the extrusion")
    .0
}

/// On a face whose contacts are no conic, the chamfer's edges are fits, each within its
/// tolerance of both faces it bounds; an offset of the side past every radius of curvature is
/// refused at the side.
#[test]
fn offsets_round_an_aslant_rim_of_an_extrusion_fit_its_edges() {
    let part = cut_extrusion();
    let rim = rim(&part);
    assert_eq!(rim.len(), 1);
    let top = face(&part, |p| beyond(p).abs() <= PICK);
    let side = face(&part, |p| p.z > 0. && beyond(p) < -PICK);
    assert!(matches!(
        part.face_record(side)
            .expect("the side exists")
            .surface_local()
            .geometry
            .as_ref(),
        Surface::Extrusion(_)
    ));
    let (bevel, _) = edit_fork(&part, |target| {
        golf_ops::chamfer_offsets(target, &rim, [2., 1.], Some(top))
    })
    .expect("the rim bevels");
    assert_eq!(bevel.validate(), Vec::<Issue>::new());
    assert_eq!((bevel.faces().count(), bevel.edges().count()), (4, 3));
    for (gap, tolerance) in pcurve_gaps(&bevel).into_iter().chain(edge_gaps(&bevel)) {
        assert!(gap <= tolerance, "{gap} against {tolerance}");
    }
    assert_eq!(
        edit_fork(&part, |target| {
            golf_ops::chamfer_offsets(target, &rim, [2., 11.], Some(top))
        })
        .map(|_| ()),
        Err(OpError::Invalid(
            "a chamfer too large for a face's curvature"
        ))
    );
}

/// A hole in the top wholly inside the band the chamfer takes off it: the top's loop round the
/// hole would be outside its new outer loop.
#[test]
fn chamfer_offsets_refuse_a_hole_inside_the_band_they_take_off() {
    let part = cut_cylinder();
    let n = cut_normal();
    let centre = Point3::new(0., RADIUS - 0.5, CUT / n.z);
    let turn = golf_spaces::Rotation3::from_rotation_y(real::atan2(n.x, n.z));
    let drill = common::placed(
        &golf_ops::cylinder(0.3, 10.)
            .expect("the cylinder is valid")
            .0,
        &Isometry3::from_parts(centre - n * 5., turn),
    );
    let (drilled, _) = edit_fork(&part, |target| {
        golf_ops::boolean_all(target, &[&drill], BooleanOp::Cut)
    })
    .expect("the hole cuts the top");
    let rim = edges(&drilled, |a, b| {
        a == b && beyond(a).abs() <= PICK && real::hypot(a.x, a.y) > RADIUS - 0.1
    });
    assert_eq!(rim.len(), 1);
    let top = face(&drilled, |p| beyond(p).abs() <= PICK);
    assert_eq!(
        edit_fork(&drilled, |target| {
            golf_ops::chamfer_offsets(target, &rim, [2., 1.], Some(top))
        })
        .map(|_| ()),
        Err(OpError::Unsupported(
            "a blend reaching another feature of the face"
        ))
    );
}

#[test]
fn chamfer_offsets_refuse_what_they_cannot_make() {
    let part = cut_cylinder();
    let rim = rim(&part);
    let top = face(&part, |p| beyond(p).abs() <= PICK);
    let try_with = |distances: [f64; 2], reference: Option<FaceKey>| {
        edit_fork(&part, |target| {
            golf_ops::chamfer_offsets(target, &rim, distances, reference)
        })
        .map(|_| ())
    };
    assert_eq!(
        try_with([0., 1.], Some(top)),
        Err(OpError::Invalid("a chamfer needs a positive distance"))
    );
    assert_eq!(
        try_with([1., 2.], None),
        Err(OpError::Invalid(
            "a chamfer of two distances needs the face the first is along"
        ))
    );
    // Further into the cylinder than its radius.
    assert_eq!(
        try_with([1., RADIUS + 0.5], Some(top)),
        Err(OpError::Invalid(
            "a chamfer too large for a face's curvature"
        ))
    );
    // Below the plane by more than the cylinder rises there.
    assert_eq!(
        try_with([60., 1.], Some(top)),
        Err(OpError::Invalid(
            "a chamfer too large for the faces beside it"
        ))
    );
    // A hole in the top, 1 in from the rim, that the chamfer's edge on the top would cross.
    let n = cut_normal();
    let centre = Point3::new(0., RADIUS - 1., CUT / n.z);
    let turn = golf_spaces::Rotation3::from_rotation_y(real::atan2(n.x, n.z));
    let drill = common::placed(
        &golf_ops::cylinder(0.3, 10.)
            .expect("the cylinder is valid")
            .0,
        &Isometry3::from_parts(centre - n * 5., turn),
    );
    let (drilled, _) = edit_fork(&part, |target| {
        golf_ops::boolean_all(target, &[&drill], BooleanOp::Cut)
    })
    .expect("the hole cuts the top");
    let rim = edges(&drilled, |a, b| {
        a == b && beyond(a).abs() <= PICK && real::hypot(a.x, a.y) > RADIUS - 0.5
    });
    let top = face(&drilled, |p| beyond(p).abs() <= PICK);
    assert_eq!(
        edit_fork(&drilled, |target| {
            golf_ops::chamfer_offsets(target, &rim, [2., 1.], Some(top))
        })
        .map(|_| ()),
        Err(OpError::Unsupported("a chamfer whose spine does not close"))
    );
}

#[test]
fn a_rim_and_line_share_the_updated_chamfer_reference() {
    let mut sketch = Sketch::new(SketchSurface::XY);
    sketch.polygon(
        &[(-10., -10.), (10., -10.), (10., 10.), (-10., 10.)].map(|(x, y)| Point2::new(x, y)),
    );
    sketch.circle(Point2::ZERO, 2.);
    let region = regions(&wires(&sketch, 1e-9).expect("closed sketch wires")).remove(0);
    let (plate, _) = golf_ops::extrude(&region, &Isometry3::IDENTITY, 5.).expect("extruded plate");
    let choose = |p: &Part| {
        let hole = edges(p, |a, b| a == b && a.z == 5.)[0];
        let outer = edges(p, |a, b| a.z == 5. && b.z == 5. && a.y == 10. && b.y == 10.)[0];
        (hole, outer, face(p, |p| p.z == 5.))
    };
    let (hole, outer, top) = choose(&plate);
    let mut control = plate.fork().expect("copy of the plate").0;
    golf_ops::chamfer_offsets(&mut control, &[hole], [0.5, 1.], Some(top))
        .expect("hole chamfer on the control");
    let top = face(&control, |p| p.z == 5.);
    let edge = edges(&control, |a, b| {
        a.z == 5. && b.z == 5. && a.y == 10. && b.y == 10.
    })[0];
    golf_ops::chamfer_offsets(&mut control, &[edge], [0.5, 1.], Some(top))
        .expect("straight-edge chamfer after the hole");
    let volume = control.mass_properties().expect("control volume").volume;
    for selection in [[hole, outer], [outer, hole]] {
        let mut mixed = plate.fork().expect("control fork").0;
        let top = face(&mixed, |p| p.z == 5.);
        golf_ops::chamfer_offsets(&mut mixed, &selection, [0.5, 1.], Some(top))
            .expect("mixed chamfer");
        check(
            &mixed,
            volume,
            control.faces().count(),
            control.edges().count(),
        );
        let (actual, expected) = (vertices(&mixed), vertices(&control));
        assert_eq!(actual.len(), expected.len());
        for (a, b) in actual.into_iter().zip(expected) {
            assert!(a.distance(b) <= golf_core::part::BASE_TOLERANCE);
        }
    }
}

/// A cone of radius 6 at z = 0 and 3 at z = 40, less what is beyond the plane `CUT` along
/// `cut_normal()`: its rim is one closed edge, an ellipse.
fn cut_cone() -> Part {
    let n = cut_normal();
    let cone = golf_ops::cone(6., 3., 40.).expect("the cone is valid").0;
    let turn = golf_spaces::Rotation3::from_rotation_y(real::atan2(n.x, n.z));
    let at = Isometry3::from_parts(n * CUT, turn)
        * Isometry3::from_translation(Vector3::new(-50., -50., 0.));
    let block = common::placed(
        &golf_ops::cuboid(100., 100., 40.)
            .expect("the box is valid")
            .0,
        &at,
    );
    edit_fork(&cone, |target| {
        golf_ops::boolean_all(target, &[&block], BooleanOp::Cut)
    })
    .expect("the box cuts the cone")
    .0
}

/// The rim of `part` bevelled by `distances` from its top through the rims' step and through the
/// step for any two faces: each validates, its edges are within their tolerances of their faces,
/// and the edges of the second are within both tolerances of the first's.
fn rims_as_general(part: &Part, distances: [f64; 2]) {
    let rim = rim(part);
    assert_eq!(rim.len(), 1);
    let top = face(part, |p| beyond(p).abs() <= PICK);
    let (old, _) = edit_fork(part, |target| {
        golf_ops::chamfer_offsets(target, &rim, distances, Some(top))
    })
    .expect("the rim bevels through the rims' step");
    let (new, _) = edit_fork(part, |target| {
        golf_ops::chamfer_offsets_by_general_step(target, &rim, distances, Some(top))
    })
    .expect("the rim bevels through the step for any two faces");
    let tolerance = |bevel: &Part| {
        bevel
            .faces()
            .map(|(_, rec)| rec.tolerance())
            .chain(bevel.edges().map(|(_, rec)| rec.tolerance()))
            .fold(0., f64::max)
    };
    for bevel in [&old, &new] {
        assert_eq!(bevel.validate(), Vec::<Issue>::new());
        for (gap, tolerance) in edge_gaps(bevel) {
            assert!(gap <= tolerance, "{gap} against {tolerance}");
        }
    }
    // Each point of each new edge is within both tolerances of an edge the rims' step made.
    let bound = tolerance(&old) + tolerance(&new);
    let ruled = |bevel: &Part, e: EdgeKey| {
        bevel
            .edge_faces(e)
            .expect("the edge's faces")
            .iter()
            .all(|&f| {
                matches!(
                    bevel
                        .face_record(f)
                        .expect("the face")
                        .surface_local()
                        .geometry
                        .as_ref(),
                    Surface::Loft(_)
                )
            })
    };
    // The step for any two faces makes a closed chamfer of two pieces, with edges between them
    // that the rims' step has not.
    for (_, rec) in new.edges().filter(|(e, _)| !ruled(&new, *e)) {
        let (from, to) = rec.range();
        for k in 0..=32 {
            let p = rec
                .curve_local()
                .point(Umm(from.0 + (to.0 - from.0) * k as f64 / 32.));
            let nearest = old
                .edges()
                .filter_map(|(_, other)| {
                    let curve = other.curve_local();
                    let t = curve.project(&p, None).ok()?;
                    Some((curve.point(t) - p).length())
                })
                .fold(f64::INFINITY, f64::min);
            assert!(
                nearest <= bound,
                "{p:?} is {nearest} from the rims' step's edges"
            );
        }
    }
}

/// The faces of an aslant rim of a cone, moved, meet in pieces that are not one closed curve,
/// through the rims' step and the step for any two faces alike.
#[test]
fn an_aslant_rim_of_a_cone_is_refused_where_its_spine_does_not_close() {
    let part = cut_cone();
    let rim = rim(&part);
    assert_eq!(rim.len(), 1);
    let top = face(&part, |p| beyond(p).abs() <= PICK);
    let refusal = |bevel: fn(&mut Part, &[EdgeKey], [f64; 2], Option<FaceKey>) -> _| {
        edit_fork(&part, |target| bevel(target, &rim, [2., 1.], Some(top))).map(|_| ())
    };
    assert_eq!(
        refusal(golf_ops::chamfer_offsets),
        Err(OpError::Unsupported("a chamfer whose spine does not close"))
    );
    assert_eq!(
        refusal(golf_ops::chamfer_offsets_by_general_step),
        Err(OpError::Unsupported("a fillet whose spine does not close"))
    );
}

#[test]
fn an_aslant_rim_of_an_extrusion_bevels_as_through_the_step_for_any_two_faces() {
    rims_as_general(&cut_extrusion(), [2., 1.]);
}
