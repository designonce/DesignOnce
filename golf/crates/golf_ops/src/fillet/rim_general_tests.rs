/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Chamfers whose distances are from the faces, round aslant rims: the rims' step against the
//! step that takes any two faces, through [`chamfer_offsets_by_general_step`].

use golf_core::geometry::Surface;
use golf_core::geometry::Umm;
use golf_core::part::EdgeKey;
use golf_core::part::FaceKey;
use golf_core::part::Issue;
use golf_core::part::Part;
use golf_sketch::Sketch;
use golf_sketch::SketchSurface;
use golf_sketch::regions;
use golf_sketch::wires;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Vector3;
use golf_spaces::real;

use super::general_tests::edit_fork;
use super::general_tests::placed;
use crate::BooleanOp;
use crate::OpError;
use crate::fillet::chamfer_offsets_by_general_step;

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

/// How far `p` is beyond the cutting plane.
fn beyond(p: Point3) -> f64 {
    p.dot(cut_normal()) - CUT
}

fn rim(part: &Part) -> Vec<EdgeKey> {
    edges(part, |a, b| a == b && beyond(a).abs() <= PICK)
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
    let solid = crate::extrude(&region, &Isometry3::IDENTITY, 40.)
        .expect("it extrudes")
        .0;
    let n = cut_normal();
    let turn = golf_spaces::Rotation3::from_rotation_y(real::atan2(n.x, n.z));
    let at = Isometry3::from_parts(n * CUT, turn)
        * Isometry3::from_translation(Vector3::new(-50., -50., 0.));
    let block = placed(
        &crate::cuboid(100., 100., 40.).expect("the box is valid").0,
        &at,
    );
    edit_fork(&solid, |target| {
        crate::boolean_all(target, &[&block], BooleanOp::Cut)
    })
    .expect("the box cuts the extrusion")
    .0
}

/// A cone of radius 6 at z = 0 and 3 at z = 40, less what is beyond the plane `CUT` along
/// `cut_normal()`: its rim is one closed edge, an ellipse.
fn cut_cone() -> Part {
    let n = cut_normal();
    let cone = crate::cone(6., 3., 40.).expect("the cone is valid").0;
    let turn = golf_spaces::Rotation3::from_rotation_y(real::atan2(n.x, n.z));
    let at = Isometry3::from_parts(n * CUT, turn)
        * Isometry3::from_translation(Vector3::new(-50., -50., 0.));
    let block = placed(
        &crate::cuboid(100., 100., 40.).expect("the box is valid").0,
        &at,
    );
    edit_fork(&cone, |target| {
        crate::boolean_all(target, &[&block], BooleanOp::Cut)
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
        crate::chamfer_offsets(target, &rim, distances, Some(top))
    })
    .expect("the rim bevels through the rims' step");
    let (new, _) = edit_fork(part, |target| {
        chamfer_offsets_by_general_step(target, &rim, distances, Some(top))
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
        refusal(crate::chamfer_offsets),
        Err(OpError::Unsupported("a chamfer whose spine does not close"))
    );
    assert_eq!(
        refusal(chamfer_offsets_by_general_step),
        Err(OpError::Unsupported("a fillet whose spine does not close"))
    );
}

#[test]
fn an_aslant_rim_of_an_extrusion_bevels_as_through_the_step_for_any_two_faces() {
    rims_as_general(&cut_extrusion(), [2., 1.]);
}
