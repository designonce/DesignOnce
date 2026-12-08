/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! `fillet` of edges between faces that are not planes, from the fillets part of the contract in
//! CONTRACT.md: against closed forms, and against the steps for planes, circles and chains through
//! `fillet_by_general_step`.

mod common;

use core::f64::consts::PI;

use common::edit_fork;
use golf_core::body_mesh::UvSource;
use golf_core::mesh::Tolerance;
use golf_core::part::EdgeKey;
use golf_core::part::Issue;
use golf_core::part::Part;
use golf_ops::BooleanOp;
use golf_ops::OpError;
use golf_spaces::Isometry3;
use golf_spaces::Point2;
use golf_spaces::Point3;
use golf_spaces::Rotation3;
use golf_spaces::Vector3;

/// How near a result's volume, integrated over its faces, must be to the true volume, relative to
/// it.
const VOLUME: f64 = 1e-9;
/// How far apart two points picked from a part may be and still be one, in its records.
const PICK: f64 = 1e-9;

#[test]
fn two_concave_rounds_at_a_planar_ledge_keep_the_underside_closed() {
    for (scale, offset, angle) in [(1., 0., 0.), (0.5, 1000., 0.37), (2., -1000., -0.63)] {
        for side in [5., 15.] {
            let (mut part, _) =
                golf_ops::cuboid(20. * scale, 10. * scale, 10. * scale).expect("the slab is a box");
            let (block, _) = golf_ops::cuboid(10. * scale, 6. * scale, 10. * scale)
                .expect("the overhang is a box");
            let block = common::placed(
                &block,
                &Isometry3::from_translation(Vector3::new(5., -2., 10.) * scale),
            );
            golf_ops::boolean(&mut part, &block, BooleanOp::Fuse)
                .expect("the block joins the slab");
            let chosen = edges(&part, |a, b| {
                a.z == 10. * scale
                    && b.z == 10. * scale
                    && ((a.x == side * scale && b.x == side * scale && a.y >= 0. && b.y >= 0.)
                        || (a.y == 4. * scale && b.y == 4. * scale))
            });
            assert_eq!(chosen.len(), 2);
            let at =
                Isometry3::from_parts(Vector3::splat(offset), Rotation3::from_rotation_x(angle));
            part = common::placed(&part, &at);
            golf_ops::fillet(&mut part, &chosen, scale).unwrap_or_else(|error| {
                panic!("the inside edges round at {side}, {scale}, {offset}: {error}")
            });
            assert_eq!(part.validate(), Vec::<Issue>::new());
            assert_eq!(
                (
                    part.vertices().count(),
                    part.edges().count(),
                    part.faces().count()
                ),
                (22, 34, 14)
            );
            let outside = if side == 5. { 4. } else { 16. };
            for expected in [
                Point3::new(side, 0., 10.),
                Point3::new(outside, 0., 10.),
                Point3::new(side, 0., 11.),
            ] {
                let expected = at * (expected * scale);
                let need = golf_spaces::rounding::over(8, offset.abs() + 20. * scale);
                assert_eq!(
                    part.vertices()
                        .filter(|(key, vertex)| {
                            let placement = part
                                .body_placement(golf_core::part::Entity::Vertex(*key))
                                .expect("the vertex has a body frame")
                                .rigid();
                            (placement * vertex.point_local() - expected).length() <= need
                        })
                        .count(),
                    1,
                    "the ledge has its old vertex and both contacts at {expected:?}"
                );
            }
            mesh_closed(&part);
        }
    }
}

#[test]
fn a_convex_round_on_a_concave_round_ends_at_the_crossing_on_its_face() {
    for (scale, offset, angle) in [(1., 0., 0.), (0.5, 1000., 0.37), (2., -1000., -0.63)] {
        for side in [5., 15.] {
            let (mut part, _) =
                golf_ops::cuboid(20. * scale, 10. * scale, 10. * scale).expect("the slab is a box");
            let (block, _) = golf_ops::cuboid(10. * scale, 6. * scale, 10. * scale)
                .expect("the overhang is a box");
            let block = common::placed(
                &block,
                &Isometry3::from_translation(Vector3::new(5., -2., 10.) * scale),
            );
            golf_ops::boolean(&mut part, &block, BooleanOp::Fuse)
                .expect("the block joins the slab");
            let chosen = edges(&part, |a, b| {
                a.y == 4. * scale
                    && b.y == 4. * scale
                    && ((a.z == 10. * scale && b.z == 10. * scale)
                        || (a.x == side * scale && b.x == side * scale))
            });
            assert_eq!(chosen.len(), 2);
            let at =
                Isometry3::from_parts(Vector3::splat(offset), Rotation3::from_rotation_x(angle));
            part = common::placed(&part, &at);
            golf_ops::fillet(&mut part, &chosen, scale).unwrap_or_else(|error| {
                panic!("the mixed edges round at {side}, {scale}, {offset}: {error}")
            });
            assert_eq!(part.validate(), Vec::<Issue>::new());
            let expected = at * (Point3::new(side, 5. - 3_f64.sqrt(), 10.) * scale);
            let need = golf_spaces::rounding::over(8, offset.abs() + 20. * scale);
            assert_eq!(
                part.vertices()
                    .filter(|(key, vertex)| {
                        let placement = part
                            .body_placement(golf_core::part::Entity::Vertex(*key))
                            .expect("the vertex has a body frame")
                            .rigid();
                        (placement * vertex.point_local() - expected).length() <= need
                    })
                    .count(),
                1,
                "the end uses the nearer intersection at {expected:?}"
            );
            mesh_closed(&part);
        }
    }
}

fn mesh_closed(part: &Part) {
    let mesh = golf_core::body_mesh::mesh(part, &Tolerance::new(0.05, 0.3), UvSource::Pcurve)
        .expect("the part meshes");
    assert_eq!(mesh.mesh.open_edges(), Vec::<[u32; 2]>::new());
}

fn volume(part: &Part) -> f64 {
    part.mass_properties()
        .expect("every face has a domain")
        .volume
}

fn check(part: &Part, expected: f64, faces: usize, edges: usize) {
    assert_eq!(part.validate(), Vec::<Issue>::new());
    let found = volume(part);
    assert!(
        (found - expected).abs() <= VOLUME * expected,
        "the volume is {found}, not {expected}"
    );
    assert_eq!((part.faces().count(), part.edges().count()), (faces, edges));
    mesh_closed(part);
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

/// The names of the kinds of the faces' surfaces, sorted.
fn kinds(part: &Part) -> Vec<&'static str> {
    use golf_core::geometry::Surface;
    let mut names = part
        .faces()
        .map(|(_, rec)| match *rec.surface_local().as_geometry() {
            Surface::Plane(_) => "plane",
            Surface::Cylinder(_) => "cylinder",
            Surface::Cone(_) => "cone",
            Surface::Torus(_) => "torus",
            Surface::Sphere(_) => "sphere",
            Surface::Revolution(_) => "revolution",
            Surface::Sweep(_) => "sweep",
            Surface::Nurbs(_) => "nurbs",
            _ => "other",
        })
        .collect::<Vec<_>>();
    names.sort();
    names
}

/// Asserts that the two parts' vertices pair off, each within the base tolerance of the other.
fn same_vertices(a: &Part, b: &Part) {
    let points = |part: &Part| {
        part.vertices()
            .map(|(_, rec)| rec.point_local())
            .collect::<Vec<_>>()
    };
    let (a, b) = (points(a), points(b));
    assert_eq!(a.len(), b.len());
    for p in &a {
        let near = b
            .iter()
            .filter(|q| (*q - p).length() <= golf_core::part::BASE_TOLERANCE)
            .count();
        assert_eq!(near, 1, "{p:?}");
    }
}

/// The area outside a ball of radius `r` about `centre` and outside the discs about `discs` (each
/// a centre and a radius, or a line for a radius of zero, given by its point `corner`), between
/// `corner` where the two boundaries meet and the points where the ball touches each.
fn fillet_area(corner: Point2, centre: Point2, r: f64, discs: [(Point2, f64); 2]) -> f64 {
    fillet_region(corner, centre, r, discs)[0]
}

/// [`fillet_area`]'s area and its first moment about x = 0: the polygon of the corner, the
/// contacts and the centre, less the ball's sector and each disc's segment.
fn fillet_region(corner: Point2, centre: Point2, r: f64, discs: [(Point2, f64); 2]) -> [f64; 2] {
    let contact = |(o, radius): (Point2, f64)| match radius == 0. {
        // A line through `corner` along `o`: the foot of the centre on it.
        true => corner + o * (centre - corner).dot(o),
        false => o + (centre - o) * (radius / (radius + r)),
    };
    let [k0, k1] = discs.map(contact);
    let polygon = [corner, k0, centre, k1];
    let (area, moment) = (0..4).fold((0., 0.), |(area, moment), i| {
        let (p, q) = (polygon[i], polygon[(i + 1) % 4]);
        let cross = p.perp_dot(q);
        (area + cross / 2., moment + (p.x + q.x) * cross / 6.)
    });
    let (area, moment) = match area < 0. {
        true => (-area, -moment),
        false => (area, moment),
    };
    let angle = |a: Point2, b: Point2| a.perp_dot(b).atan2(a.dot(b)).abs();
    let bisector = |a: Point2, b: Point2| (a.normalize() + b.normalize()).normalize();
    // The ball's sector between the contacts, its centroid along their bisector.
    let theta = angle(k0 - centre, k1 - centre);
    let sector = r * r * theta / 2.;
    let sector_x = centre.x
        + bisector(k0 - centre, k1 - centre).x * 4. * r * (theta / 2.).sin() / (3. * theta);
    // Each disc's segment between the corner and its contact.
    let [segment, segment_moment] = discs
        .iter()
        .zip([k0, k1])
        .filter(|((_, radius), _)| *radius > 0.)
        .map(|(&(o, radius), k)| {
            let phi = angle(corner - o, k - o);
            let area = radius * radius * (phi - phi.sin()) / 2.;
            let reach = 4. * radius * (phi / 2.).sin().powi(3) / (3. * (phi - phi.sin()));
            [area, area * (o.x + bisector(corner - o, k - o).x * reach)]
        })
        .fold([0., 0.], |[a, m], [b, n]| [a + b, m + n]);
    [
        area - sector - segment,
        moment - sector * sector_x - segment_moment,
    ]
}

/// A 10 box with a groove of radius 3 along x, its axis on the middle of the top.
fn grooved() -> Part {
    let mut part = golf_ops::cuboid(10., 10., 10.).expect("the box is valid").0;
    let at = Isometry3::from_parts(
        Vector3::new(-1., 5., 10.),
        Rotation3::from_rotation_y(PI / 2.),
    );
    let pin = common::placed(&golf_ops::cylinder(3., 12.).expect("a cylinder").0, &at);
    golf_ops::boolean(&mut part, &pin, BooleanOp::Cut).expect("the groove is cut");
    part
}

#[test]
fn rounding_a_line_between_a_plane_and_a_cylinder_runs_a_cylinder_along_it() {
    let part = grooved();
    let edge = edges(&part, |a, b| {
        [a, b]
            .iter()
            .all(|p| (p.y - 2.).abs() <= PICK && (p.z - 10.).abs() <= PICK)
    });
    assert_eq!(edge.len(), 1);
    let r = 1.;
    let (round, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &edge, r)).expect("the edge rounds");
    // Across the groove: the top is the line z = 10, the groove the circle of 3 about (5, 10).
    let axis = Point2::new(5., 10.);
    let centre = Point2::new(5. - (9. + 6. * r).sqrt(), 10. - r);
    let area = fillet_area(
        Point2::new(2., 10.),
        centre,
        r,
        [(Point2::new(1., 0.), 0.), (axis, 3.)],
    );
    let cut = 1000. - 45. * PI;
    check(&round, cut - 10. * area, 9, 21);
    assert_eq!(
        kinds(&round),
        [
            "cylinder", "cylinder", "plane", "plane", "plane", "plane", "plane", "plane", "plane"
        ]
    );
}

#[test]
fn a_round_that_would_cut_another_face_of_the_part_is_refused() {
    // A thin blind hole up from the bottom ends inside the corner the round takes off.
    let mut part = grooved();
    let pin = common::placed(
        &golf_ops::cylinder(0.05, 10.95).expect("a cylinder").0,
        &Isometry3::from_translation(Vector3::new(5., 1.9, -1.)),
    );
    golf_ops::boolean(&mut part, &pin, BooleanOp::Cut).expect("the hole is cut");
    let edge = edges(&part, |a, b| {
        [a, b]
            .iter()
            .all(|p| (p.y - 2.).abs() <= PICK && (p.z - 10.).abs() <= PICK)
    });
    assert_eq!(edge.len(), 1);
    assert_eq!(
        edit_fork(&part, |target| golf_ops::fillet(target, &edge, 1.)).err(),
        Some(OpError::Unsupported(
            "a fillet that cuts another face of the part"
        ))
    );
}

/// Every vertex, edge and face of `part` with its tolerance raised to `tolerance`.
fn loosened(part: Part, tolerance: f64) -> Part {
    let entities = part
        .vertices()
        .map(|(v, _)| golf_core::part::Entity::Vertex(v))
        .chain(part.edges().map(|(e, _)| golf_core::part::Entity::Edge(e)))
        .chain(part.faces().map(|(f, _)| golf_core::part::Entity::Face(f)))
        .collect::<Vec<_>>();
    let mut operation = golf_core::part::Operation::new(part).expect("the part is current");
    let mut edit = operation.batch().expect("the operation is editable");
    for entity in entities {
        let reason = golf_core::part::Reason::Gap;
        match entity {
            golf_core::part::Entity::Vertex(key) => {
                let reference = edit.vertex(key).expect("the vertex");
                edit.raise_vertex_tolerance(reference, tolerance, reason)
            }
            golf_core::part::Entity::Edge(key) => {
                let reference = edit.edge(key).expect("the edge");
                edit.raise_edge_tolerance(reference, tolerance, reason)
            }
            golf_core::part::Entity::Face(key) => {
                let reference = edit.face(key).expect("the face");
                edit.raise_face_tolerance(reference, tolerance, reason)
            }
            _ => unreachable!("only vertices, edges and faces are chosen"),
        }
        .expect("the entity is in the part");
    }
    edit.materialize()
        .expect("the batch keeps the part's structure");
    operation.commit().expect("the edit is accepted").0
}

#[test]
fn a_round_beside_faces_of_a_larger_tolerance_meets_their_edges_within_it() {
    // The top is lifted a third of the tolerance above its edges, as a file's faces may be.
    let tolerance = 1e-5;
    let part = loosened(grooved(), tolerance);
    let lift = tolerance / 3.;
    let (top, surface, same_sense) = part
        .faces()
        .find_map(|(f, rec)| {
            let (_, p) = part.face(f).ok()?.point_inside_local()?;
            let surface = rec.surface_local();
            let lifted = golf_core::geometry::Placed::new(
                surface.as_geometry().clone(),
                surface
                    .isometry
                    .translated(Vector3::Z * lift)
                    .expect("a finite placement"),
            );
            ((p.z - 10.).abs() <= PICK && p.y < 5.).then(|| (f, lifted, rec.same_sense()))
        })
        .expect("the groove has a top beside it");
    let (part, _) = edit_fork(&part, |part| {
        part.edit(|operation| {
            let mut batch = operation.batch()?;
            let face = batch.face(top)?;
            let support = batch.add_surface(surface.geometry.clone())?;
            batch.set_face_surface(face, support, surface.isometry, same_sense)?;
            batch.materialize()?;
            Ok::<_, golf_core::part::OperationError>(())
        })
    })
    .expect("the top is lifted");
    let edge = edges(&part, |a, b| {
        [a, b]
            .iter()
            .all(|p| (p.y - 2.).abs() <= PICK && (p.z - 10.).abs() <= PICK)
    });
    assert_eq!(edge.len(), 1);
    let (round, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &edge, 1.)).expect("the edge rounds");
    assert_eq!(round.validate(), Vec::<Issue>::new());
}

/// [`grooved`] with its groove's surface moved up by `lift`, and the groove's face, edges and
/// vertices given the tolerance `tolerance`, so that its edges are off the face within it, as a
/// file's may be.
fn groove_off_its_edges(tolerance: f64, lift: f64) -> Part {
    let part = grooved();
    let groove = face_of(&part, |s| {
        matches!(s, golf_core::geometry::Surface::Cylinder(_))
    });
    let rec = part.face_record(groove).expect("the groove");
    let edges = rec
        .loops()
        .iter()
        .flatten()
        .map(|c| c.edge_key())
        .collect::<Vec<_>>();
    let vertices = edges
        .iter()
        .flat_map(|&e| part.edge_record(e).expect("the edge").ends())
        .collect::<std::collections::BTreeSet<_>>();
    let surface = rec.surface_local();
    let lifted = golf_core::geometry::Placed::new(
        surface.as_geometry().clone(),
        surface
            .isometry
            .translated(Vector3::Z * lift)
            .expect("a finite placement"),
    );
    let same_sense = rec.same_sense();
    edit_fork(&part, |part| {
        part.edit(|operation| {
            let mut batch = operation.batch()?;
            let reason = golf_core::part::Reason::Gap;
            for &v in &vertices {
                let reference = batch.vertex(v)?;
                batch.raise_vertex_tolerance(reference, tolerance, reason)?;
            }
            for &e in &edges {
                let reference = batch.edge(e)?;
                batch.raise_edge_tolerance(reference, tolerance, reason)?;
            }
            let face = batch.face(groove)?;
            batch.raise_face_tolerance(face, tolerance, reason)?;
            let support = batch.add_surface(lifted.geometry.clone())?;
            batch.set_face_surface(face, support, lifted.isometry, same_sense)?;
            batch.materialize()?;
            Ok::<_, golf_core::part::OperationError>(())
        })
    })
    .expect("the groove is lifted")
    .0
}

#[test]
fn a_round_ending_on_a_face_whose_edges_are_off_it_within_their_tolerance_meets_those_edges() {
    // The round of the top's edge on the side x = 0 ends on the groove, whose edges beside it are
    // off the groove by more than the round's own tolerance, within theirs.
    let (tolerance, lift) = (1e-4, 3e-5);
    let end = |part: &Part| {
        edges(part, |a, b| {
            [a, b]
                .iter()
                .all(|p| p.x.abs() <= PICK && (p.z - 10.).abs() <= PICK && p.y < 5.)
        })
    };
    let clean = grooved();
    let part = groove_off_its_edges(tolerance, lift);
    assert_eq!(part.validate(), Vec::<Issue>::new());
    assert_eq!(end(&part).len(), 1);
    let (round, _) = edit_fork(&part, |target| golf_ops::fillet(target, &end(&part), 1.))
        .expect("the edge rounds");
    assert_eq!(round.validate(), Vec::<Issue>::new());
    mesh_closed(&round);
    let (expected, _) = edit_fork(&clean, |target| golf_ops::fillet(target, &end(&clean), 1.))
        .expect("the edge of the part as made rounds");
    // The lifted groove changes the volume by at most its area times the lift, and the round,
    // about 2 long and π/2 across, is within the tolerance of the other.
    let groove_area = 3. * PI * 10.;
    let (found, wanted) = (volume(&round), volume(&expected));
    assert!(
        (found - wanted).abs() <= groove_area * lift + 2. * PI * tolerance + VOLUME * wanted,
        "{found} {wanted}"
    );
}

/// A 10 box with a groove of radius 3 whose axis runs down from (−1, 5, 10.5) with a fall of 1
/// in 10 along x: the groove meets the top in arcs of ellipses.
fn sloping_groove() -> Part {
    let mut part = golf_ops::cuboid(10., 10., 10.).expect("the box is valid").0;
    let at = Isometry3::from_parts(
        Vector3::new(-1., 5., 10.5),
        Rotation3::from_rotation_y(PI / 2. + 0.1_f64.atan()),
    );
    let pin = common::placed(&golf_ops::cylinder(3., 14.).expect("a cylinder").0, &at);
    golf_ops::boolean(&mut part, &pin, BooleanOp::Cut).expect("the groove is cut");
    part
}

/// The largest distance from `surface` of points at 200 steps along each of `edges` of `part`.
fn furthest(
    part: &Part,
    edges: &[EdgeKey],
    surface: &golf_core::geometry::Placed<golf_core::geometry::Surface>,
) -> f64 {
    edges
        .iter()
        .flat_map(|&e| {
            let rec = part.edge_record(e).expect("the edge exists");
            let (from, to) = rec.range();
            (0..=200).map(move |k| {
                let u = from.0 + (to.0 - from.0) * f64::from(k) / 200.;
                rec.curve_local().point(golf_core::geometry::Umm(u))
            })
        })
        .map(|p| {
            let uv = surface.project(&p, None).expect("the point projects");
            (surface.point(uv) - p).length()
        })
        .fold(0., f64::max)
}

#[test]
fn rounding_an_arc_of_an_ellipse_runs_a_pipe_cut_by_the_end_faces_within_tolerance() {
    let part = sloping_groove();
    let edge = edges(&part, |a, b| {
        [a, b]
            .iter()
            .all(|p| (p.z - 10.).abs() <= PICK && 1. < p.y && p.y < 3.)
    });
    assert_eq!(edge.len(), 1);
    let (round, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &edge, 1.)).expect("the edge rounds");
    assert_eq!(round.validate(), Vec::<Issue>::new());
    mesh_closed(&round);
    assert!(volume(&round) < volume(&part));
    // Each edge of the round is within its tolerance of the round and of the face beside it.
    let (_, pipe) = round
        .faces()
        .find(|(_, rec)| {
            matches!(
                rec.surface_local().geometry.as_ref(),
                golf_core::geometry::Surface::Sweep(_)
            )
        })
        .expect("the round is a pipe");
    let tolerance = pipe.tolerance();
    let rims = pipe
        .loops()
        .iter()
        .flatten()
        .map(|c| c.edge_key())
        .collect::<Vec<_>>();
    assert_eq!(rims.len(), 4);
    for (f, face) in round.faces() {
        let shared = face
            .loops()
            .iter()
            .flatten()
            .map(|c| c.edge_key())
            .filter(|e| rims.contains(e))
            .collect::<Vec<_>>();
        let gap = furthest(&round, &shared, &face.surface_local().retained());
        assert!(gap <= tolerance, "{f:?}: {gap} beyond {tolerance}");
    }
}

/// Two cylinders 10 high, of radii 4 about z and 3 about x = 5, fused: their walls meet at right
/// angles along two upright lines.
fn two_cylinders() -> Part {
    let mut part = golf_ops::cylinder(4., 10.).expect("a cylinder").0;
    let other = common::placed(
        &golf_ops::cylinder(3., 10.).expect("a cylinder").0,
        &Isometry3::from_translation(Vector3::new(5., 0., 0.)),
    );
    golf_ops::boolean(&mut part, &other, BooleanOp::Fuse).expect("the cylinders fuse");
    part
}

#[test]
fn rounding_where_two_cylinders_meet_at_right_angles_adds_a_cylinder_between_them() {
    let part = two_cylinders();
    let edge = edges(&part, |a, b| {
        [a, b]
            .iter()
            .all(|p| (p.x - 3.2).abs() <= PICK && (p.y - 2.4).abs() <= PICK)
    });
    assert_eq!(edge.len(), 1);
    let r = 1.;
    let (round, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &edge, r)).expect("the edge rounds");
    // The ball is 5 from the first axis and 4 from the second.
    let (a, b, d) = (4., 3., 5.);
    let x = ((a + r) * (a + r) - (b + r) * (b + r) + d * d) / (2. * d);
    let centre = Point2::new(x, ((a + r) * (a + r) - x * x).sqrt());
    let area = fillet_area(
        Point2::new(3.2, 2.4),
        centre,
        r,
        [(Point2::new(0., 0.), a), (Point2::new(d, 0.), b)],
    );
    let (alpha, beta) = (0.8_f64.acos(), 0.6_f64.acos());
    let lens =
        a * a * (alpha - alpha.sin() * alpha.cos()) + b * b * (beta - beta.sin() * beta.cos());
    let union = 10. * (PI * (a * a + b * b) - lens);
    check(&round, union + 10. * area, 5, 9);
}

#[test]
fn a_box_edge_through_the_general_step_is_the_same_as_through_the_planes_step() {
    let part = golf_ops::cuboid(10., 10., 10.).expect("the box is valid").0;
    let edge = edges(&part, |a, b| {
        a.x == 0. && b.x == 0. && a.y == 0. && b.y == 0.
    });
    assert_eq!(edge.len(), 1);
    let (old, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &edge, 2.)).expect("the edge rounds");
    let (new, _) = edit_fork(&part, |target| {
        golf_ops::fillet_by_general_step(target, &edge, 2.)
    })
    .expect("the edge rounds through the general step");
    check(&new, 1000. - 10. * (4. - PI), 7, 15);
    assert_eq!(kinds(&new), kinds(&old));
    same_vertices(&old, &new);
}

/// A plate 40 × 30 × 10 with a hole of radius 6 through its middle.
fn plate_with_hole() -> Part {
    let mut plate = golf_ops::cuboid(40., 30., 10.)
        .expect("the plate is valid")
        .0;
    let pin = common::placed(
        &golf_ops::cylinder(6., 20.).expect("the pin is valid").0,
        &Isometry3::from_translation(Vector3::new(20., 15., -5.)),
    );
    golf_ops::boolean(&mut plate, &pin, BooleanOp::Cut).expect("the hole is cut");
    plate
}

#[test]
fn a_hole_rim_through_the_general_step_is_the_same_as_through_the_circles_step() {
    let part = plate_with_hole();
    let rim = edges(&part, |a, b| a == b && a.z == 10.);
    assert_eq!(rim.len(), 1);
    let (old, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &rim, 1.5)).expect("the rim rounds");
    let (new, _) = edit_fork(&part, |target| {
        golf_ops::fillet_by_general_step(target, &rim, 1.5)
    })
    .expect("the rim rounds through the general step");
    assert_eq!(new.validate(), Vec::<Issue>::new());
    assert_eq!(kinds(&new), kinds(&old));
    let (v_old, v_new) = (volume(&old), volume(&new));
    assert!((v_old - v_new).abs() <= VOLUME * v_old, "{v_old} {v_new}");
    mesh_closed(&new);
}

/// A cylinder of radius 5 up z for 40, less what is beyond the plane 20 along a normal leaning
/// from z by a run of 1 to a rise of 2: its top is that plane, its rim one closed edge, an ellipse.
fn cut_cylinder() -> Part {
    let n = Vector3::new(-1., 0., 2.).normalize();
    let mut cylinder = golf_ops::cylinder(5., 40.).expect("a cylinder").0;
    let turn = Rotation3::from_rotation_y(n.x.atan2(n.z));
    let at = Isometry3::from_parts(n * 20., turn)
        * Isometry3::from_translation(Vector3::new(-50., -50., 0.));
    let block = common::placed(&golf_ops::cuboid(100., 100., 40.).expect("a box").0, &at);
    golf_ops::boolean(&mut cylinder, &block, BooleanOp::Cut).expect("the box cuts the cylinder");
    cylinder
}

#[test]
fn rounding_an_aslant_rim_runs_a_pipe_round_it() {
    let part = cut_cylinder();
    let n = Vector3::new(-1., 0., 2.).normalize();
    let rim = edges(&part, |a, b| a == b && (a.dot(n) - 20.).abs() <= PICK);
    assert_eq!(rim.len(), 1);
    let (round, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &rim, 1.)).expect("the rim rounds");
    assert_eq!(round.validate(), Vec::<Issue>::new());
    mesh_closed(&round);
    assert!(volume(&round) < volume(&part));
    assert_eq!(
        kinds(&round),
        ["cylinder", "plane", "plane", "sweep", "sweep"]
    );
}

/// A ball of radius 5 about the origin fused with a cylinder of radius 3 up z from 0 to 8: they
/// meet in a circle of radius 3 at z = 4.
fn ball_and_pin() -> Part {
    let mut part = golf_ops::sphere(5.).expect("a ball").0;
    let pin = golf_ops::cylinder(3., 8.).expect("a cylinder").0;
    golf_ops::boolean(&mut part, &pin, BooleanOp::Fuse).expect("the pin fuses");
    part
}

#[test]
fn rounding_where_a_ball_meets_a_pin_about_its_axis_turns_the_ball_round_the_axis() {
    let part = ball_and_pin();
    let ring = edges(&part, |a, b| a == b && (a.z - 4.).abs() <= PICK);
    assert_eq!(ring.len(), 1);
    let r = 1.;
    let (round, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &ring, r)).expect("the ring rounds");
    // In the half plane through the axis, the ball's centre is 4 from the axis and 6 from the
    // origin; by Pappus, the region it adds turns through 2π times its moment about the axis.
    let centre = Point2::new(4., 20_f64.sqrt());
    let [_, moment] = fillet_region(
        Point2::new(3., 4.),
        centre,
        r,
        [(Point2::new(0., 1.), 0.), (Point2::new(0., 0.), 5.)],
    );
    let union = 500. * PI / 3. + 36. * PI - 14. * PI / 3.;
    check(&round, union + 2. * PI * moment, 4, 3);
    assert!(kinds(&round).contains(&"torus"), "{:?}", kinds(&round));
}

/// A 10 box whose top face is a degree-one NURBS patch with the plane's own parameters over the
/// face, so that the face uses the whole patch.
fn box_with_a_patch_top() -> Part {
    with_a_patch_top(
        golf_ops::cuboid(10., 10., 10.).expect("the box is valid").0,
        10.,
        [0., 10.],
    )
}

/// `part` with its face at height `z` on a degree-one NURBS patch with the plane's own parameters,
/// over the square from `low` to `high` in x and in y.
fn with_a_patch_top(part: Part, z: f64, [low, high]: [f64; 2]) -> Part {
    let (top, surface, same_sense) = part
        .faces()
        .find_map(|(f, rec)| {
            let (_, p) = part.face(f).ok()?.point_inside_local()?;
            (p.z == z).then(|| (f, rec.surface_local().retained(), rec.same_sense()))
        })
        .expect("the part has a top");
    let corners = [[low, low], [high, low], [low, high], [high, high]].map(|[x, y]| {
        surface
            .project(&Point3::new(x, y, z), None)
            .expect("the corner is on the plane")
    });
    let (lo, hi) = corners
        .iter()
        .fold((corners[0].0, corners[0].0), |(lo, hi), uv| {
            (lo.min(uv.0), hi.max(uv.0))
        });
    let knots = |a: f64, b: f64| {
        golf_core::nurbs::KnotVector::new(vec![a, a, b, b], 1, false).expect("knots")
    };
    let points = [lo.x, hi.x]
        .iter()
        .flat_map(|&u| [lo.y, hi.y].map(|v| Point3::new(u, v, 0.)))
        .collect();
    let patch =
        golf_core::nurbs::NurbsSurface::new(knots(lo.x, hi.x), knots(lo.y, hi.y), points, None)
            .expect("a flat patch");
    let patch = golf_core::geometry::Placed::new(
        golf_core::geometry::Surface::Nurbs(Box::new(golf_core::geometry::NurbsSurface::new(
            patch,
        ))),
        surface.isometry,
    );
    edit_fork(&part, |part| {
        part.edit(|operation| {
            let mut batch = operation.batch()?;
            let face = batch.face(top)?;
            let support = batch.add_surface(patch.geometry.clone())?;
            batch.set_face_surface(face, support, patch.isometry, same_sense)?;
            batch.materialize()?;
            Ok::<_, golf_core::part::OperationError>(())
        })
    })
    .expect("the patch replaces the top")
    .0
}

#[test]
fn rounding_a_box_edge_beside_a_flat_patch_carries_the_patch_on_past_its_ends() {
    let part = box_with_a_patch_top();
    assert_eq!(part.validate(), Vec::<Issue>::new());
    let edge = edges(&part, |a, b| {
        a.z == 10. && b.z == 10. && a.y == 0. && b.y == 0.
    });
    assert_eq!(edge.len(), 1);
    let (round, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &edge, 2.)).expect("the edge rounds");
    check(&round, 1000. - 10. * (4. - PI), 7, 15);
}

#[test]
fn rounding_a_cylinders_rim_beside_a_flat_patch_is_the_circles_round_within_its_tolerance() {
    let cylinder = golf_ops::cylinder(5., 10.).expect("a cylinder").0;
    let part = with_a_patch_top(cylinder.fork().expect("a fork").0, 10., [-6., 6.]);
    assert_eq!(part.validate(), Vec::<Issue>::new());
    let rim = |part: &Part| edges(part, |a, b| a == b && a.z == 10.);
    let (old, _) = edit_fork(&cylinder, |target| {
        golf_ops::fillet(target, &rim(&cylinder), 1.)
    })
    .expect("the plane's rim rounds");
    let (new, _) = edit_fork(&part, |target| golf_ops::fillet(target, &rim(&part), 1.))
        .expect("the patch's rim rounds");
    assert_eq!(new.validate(), Vec::<Issue>::new());
    mesh_closed(&new);
    // The round is within its faces' tolerance of the torus: its area times that bounds the
    // change of volume.
    let tolerance = new
        .faces()
        .map(|(_, rec)| rec.tolerance())
        .fold(0., f64::max);
    let area = 2. * PI * 5. * PI / 2.;
    let (v_old, v_new) = (volume(&old), volume(&new));
    assert!(
        (v_old - v_new).abs() <= area * tolerance + VOLUME * v_old,
        "{v_old} {v_new}"
    );
}

/// A 10 box less what is above the plane through (0, 0, 10) that rises 1 along y for 4 along x.
fn slanted_box() -> Part {
    let mut part = golf_ops::cuboid(10., 10., 10.).expect("the box is valid").0;
    let turn = Rotation3::from_rotation_y(-(1_f64 / 4.).atan());
    let at = Isometry3::from_parts(Vector3::new(0., 0., 10.), turn)
        * Isometry3::from_translation(Vector3::new(-20., -20., 0.));
    let block = common::placed(&golf_ops::cuboid(60., 60., 20.).expect("a box").0, &at);
    golf_ops::boolean(&mut part, &block, BooleanOp::Cut).expect("the slant is cut");
    part
}

#[test]
fn an_edge_ending_on_a_slanted_face_through_the_general_step_is_as_through_the_planes_step() {
    let part = slanted_box();
    let edge = edges(&part, |a, b| {
        a.x == 10. && b.x == 10. && a.y == 0. && b.y == 0.
    });
    assert_eq!(edge.len(), 1);
    let (old, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &edge, 1.5)).expect("the edge rounds");
    let (new, _) = edit_fork(&part, |target| {
        golf_ops::fillet_by_general_step(target, &edge, 1.5)
    })
    .expect("the edge rounds through the general step");
    assert_eq!(new.validate(), Vec::<Issue>::new());
    assert_eq!(kinds(&new), kinds(&old));
    same_vertices(&old, &new);
    let (v_old, v_new) = (volume(&old), volume(&new));
    assert!((v_old - v_new).abs() <= VOLUME * v_old, "{v_old} {v_new}");
    mesh_closed(&new);
}

#[test]
fn an_inner_edge_through_the_general_step_is_as_through_the_planes_step() {
    let mut part = golf_ops::cuboid(10., 10., 10.).expect("the box is valid").0;
    let notch = common::placed(
        &golf_ops::cuboid(6., 6., 12.).expect("a box").0,
        &Isometry3::from_translation(Vector3::new(4., 4., -1.)),
    );
    golf_ops::boolean(&mut part, &notch, BooleanOp::Cut).expect("the notch is cut");
    let inner = edges(&part, |a, b| {
        a.x == 4. && b.x == 4. && a.y == 4. && b.y == 4.
    });
    assert_eq!(inner.len(), 1);
    let (old, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &inner, 2.)).expect("the edge rounds");
    let (new, _) = edit_fork(&part, |target| {
        golf_ops::fillet_by_general_step(target, &inner, 2.)
    })
    .expect("the edge rounds through the general step");
    check(&new, 1000. - 360. + 10. * (4. - PI), 9, 21);
    assert_eq!(kinds(&new), kinds(&old));
    same_vertices(&old, &new);
}

#[test]
fn rounds_too_large_for_a_face_or_reaching_past_it_are_refused() {
    // Past the cylinder's radius, its face moved by the radius turns over.
    let part = cut_cylinder();
    let n = Vector3::new(-1., 0., 2.).normalize();
    let rim = edges(&part, |a, b| a == b && (a.dot(n) - 20.).abs() <= PICK);
    assert_eq!(
        edit_fork(&part, |target| golf_ops::fillet(target, &rim, 6.)).err(),
        Some(OpError::Invalid(
            "a fillet's ball is too large for a face's curvature"
        ))
    );
    // The ball touches the groove's top past its far edge.
    let part = grooved();
    let edge = edges(&part, |a, b| {
        [a, b]
            .iter()
            .all(|p| (p.y - 2.).abs() <= PICK && (p.z - 10.).abs() <= PICK)
    });
    assert_eq!(
        edit_fork(&part, |target| golf_ops::fillet(target, &edge, 3.)).err(),
        Some(OpError::Unsupported(
            "a blend reaching another feature of the face"
        ))
    );
}

/// A box 20 × 10 × 10 with a half cylinder of radius 5 on its end at x = 20: in plan, a D. The
/// top meets the two long sides along lines and the half cylinder along a half circle, which meet
/// the lines tangentially.
fn d_shape() -> Part {
    let mut part = golf_ops::cuboid(20., 10., 10.).expect("the box is valid").0;
    let end = common::placed(
        &golf_ops::cylinder(5., 10.).expect("a cylinder").0,
        &Isometry3::from_translation(Vector3::new(20., 5., 0.)),
    );
    golf_ops::boolean(&mut part, &end, BooleanOp::Fuse).expect("the end fuses");
    part
}

/// The top's edges other than the one across the box's flat end.
fn d_chain(part: &Part, z: f64) -> Vec<EdgeKey> {
    edges(part, |a, b| {
        (a.z - z).abs() <= PICK
            && (b.z - z).abs() <= PICK
            && !(a.x.abs() <= PICK && b.x.abs() <= PICK)
    })
}

/// The share of the square of a ball's radius r that a round of a right-angled convex edge takes
/// off its section, `1 - π/4`, and its centroid's distance from the edge along each face, as a
/// share of r, `(10 - 3π) / (12 - 3π)`.
fn corner_region() -> (f64, f64) {
    (1. - PI / 4., (10. - 3. * PI) / (12. - 3. * PI))
}

#[test]
fn a_chain_of_lines_and_an_arc_through_the_general_step_is_as_through_the_chains_step() {
    let part = d_shape();
    let chain = d_chain(&part, 10.);
    let r = 1.;
    let (old, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &chain, r)).expect("the chain rounds");
    let (new, _) = edit_fork(&part, |target| {
        golf_ops::fillet_by_general_step(target, &chain, r)
    })
    .expect("the chain rounds through the general step");
    // Each straight side loses the section along its length; the half circle loses it turned
    // half way about the axis, its centroid inside the radius of 5 (Pappus).
    let (area, centroid) = corner_region();
    let removed = area * r * r * 40. + area * r * r * PI * (5. - centroid * r);
    let expected = 2000. + 125. * PI - removed;
    for round in [&old, &new] {
        assert_eq!(round.validate(), Vec::<Issue>::new());
        let found = volume(round);
        assert!(
            (found - expected).abs() <= VOLUME * expected,
            "{found} {expected}"
        );
        mesh_closed(round);
    }
    assert_eq!(kinds(&new), kinds(&old));
    same_vertices(&old, &new);
}

/// A box 20 × 10 × 10 with its upright edges rounded to a radius of 3.
fn rounded_box() -> Part {
    let part = golf_ops::cuboid(20., 10., 10.).expect("the box is valid").0;
    let upright = edges(&part, |a, b| a.x == b.x && a.y == b.y);
    assert_eq!(upright.len(), 4);
    edit_fork(&part, |target| golf_ops::fillet(target, &upright, 3.))
        .expect("the upright edges round")
        .0
}

/// The volume of [`rounded_box`] with the loop round its top rounded to radius `r`.
fn rounded_box_rounded(r: f64) -> f64 {
    let (area, centroid) = corner_region();
    let base = 2000. - 4. * area * 9. * 10.;
    // Four straight sides of 14 and 4, and four quarter circles of radius 3 making a whole turn.
    base - area * r * r * 36. - area * r * r * 2. * PI * (3. - centroid * r)
}

#[test]
fn a_closed_chain_round_a_rounded_box_top_through_the_general_step_is_as_through_the_chains_step() {
    let part = rounded_box();
    let top = edges(&part, |a, b| {
        (a.z - 10.).abs() <= PICK && (b.z - 10.).abs() <= PICK
    });
    assert_eq!(top.len(), 8);
    let (old, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &top, 1.)).expect("the top rounds");
    let (new, _) = edit_fork(&part, |target| {
        golf_ops::fillet_by_general_step(target, &top, 1.)
    })
    .expect("the top rounds through the general step");
    check(&new, rounded_box_rounded(1.), 18, 40);
    assert_eq!(kinds(&new), kinds(&old));
    same_vertices(&old, &new);
}

#[test]
fn a_closed_chain_round_a_rounded_box_top_that_is_a_patch_rounds_through_fillet() {
    let part = with_a_patch_top(rounded_box(), 10., [-1., 21.]);
    assert_eq!(part.validate(), Vec::<Issue>::new());
    let top = edges(&part, |a, b| {
        (a.z - 10.).abs() <= PICK && (b.z - 10.).abs() <= PICK
    });
    assert_eq!(top.len(), 8);
    let (round, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &top, 1.)).expect("the top rounds");
    check(&round, rounded_box_rounded(1.), 18, 40);
}

/// [`d_shape`] less what is above the plane through (0, 0, 9) that rises 1 along x for 40: the
/// top meets the sides along a line and half an ellipse.
fn sloping_d() -> Part {
    let mut part = d_shape();
    let turn = Rotation3::from_rotation_y(-(1_f64 / 40.).atan());
    let at = Isometry3::from_parts(Vector3::new(0., 0., 9.), turn)
        * Isometry3::from_translation(Vector3::new(-20., -20., 0.));
    let block = common::placed(&golf_ops::cuboid(80., 60., 20.).expect("a box").0, &at);
    golf_ops::boolean(&mut part, &block, BooleanOp::Cut).expect("the slope is cut");
    part
}

#[test]
fn a_chain_of_a_line_and_an_ellipse_runs_a_cylinder_and_a_pipe_joined_where_they_meet() {
    let part = sloping_d();
    let chain = edges(&part, |a, b| {
        let top = |p: Point3| (p.z - 9. - p.x / 40.).abs() <= PICK;
        top(a) && top(b) && !(a.x.abs() <= PICK && b.x.abs() <= PICK)
    });
    assert_eq!(chain.len(), 3);
    let (round, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &chain, 1.)).expect("the chain rounds");
    assert_eq!(round.validate(), Vec::<Issue>::new());
    mesh_closed(&round);
    assert!(volume(&round) < volume(&part));
    // The pipe's edges are within its tolerance of each face beside them.
    let (_, pipe) = round
        .faces()
        .find(|(_, rec)| {
            matches!(
                rec.surface_local().geometry.as_ref(),
                golf_core::geometry::Surface::Sweep(_)
            )
        })
        .expect("the round along the ellipse is a pipe");
    let tolerance = pipe.tolerance();
    let rims = pipe
        .loops()
        .iter()
        .flatten()
        .map(|c| c.edge_key())
        .collect::<Vec<_>>();
    for (f, face) in round.faces() {
        let shared = face
            .loops()
            .iter()
            .flatten()
            .map(|c| c.edge_key())
            .filter(|e| rims.contains(e))
            .collect::<Vec<_>>();
        let gap = furthest(&round, &shared, &face.surface_local().retained());
        assert!(gap <= tolerance, "{f:?}: {gap} beyond {tolerance}");
    }
}

/// `part` with edge `edge` split in two at the share `at` of its range, and every face's pcurves
/// left to be found again.
fn split(part: &Part, edge: EdgeKey, at: f64) -> Part {
    let rec = part.edge_record(edge).expect("the edge");
    let [v, w] = rec.ends();
    let (from, to) = rec.range();
    let (curve, placement) = rec.curve_local().as_free().expect("a free curve");
    let curve = golf_core::geometry::SpaceCurve::free(curve.into_owned(), placement);
    let middle = from.0 + (to.0 - from.0) * at;
    let tolerance = rec.tolerance();
    let faces = part
        .faces()
        .map(|(f, face)| {
            let loops = face
                .loops()
                .iter()
                .map(|l| {
                    l.iter()
                        .map(|c| (c.edge_key(), c.reversed))
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>();
            (f, loops)
        })
        .collect::<Vec<_>>();
    edit_fork(part, |part| {
        part.edit(|operation| {
            let mut batch = operation.batch()?;
            let start = batch.vertex(v)?;
            let finish = batch.vertex(w)?;
            let split =
                batch.add_vertex(curve.point(golf_core::geometry::Umm(middle)), tolerance)?;
            let first = batch.add_placed_edge(
                &curve,
                (from, golf_core::geometry::Umm(middle)),
                [start, split],
                tolerance,
            )?;
            let second = batch.add_placed_edge(
                &curve,
                (golf_core::geometry::Umm(middle), to),
                [split, finish],
                tolerance,
            )?;
            for (f, loops) in &faces {
                let loops = loops
                    .iter()
                    .map(|l| {
                        l.iter()
                            .try_fold(Vec::new(), |mut coedges, &(e, reversed)| {
                                match (e == edge, reversed) {
                                    (true, false) => coedges.extend([
                                        golf_core::part::Coedge::new(first, false),
                                        golf_core::part::Coedge::new(second, false),
                                    ]),
                                    (true, true) => coedges.extend([
                                        golf_core::part::Coedge::new(second, true),
                                        golf_core::part::Coedge::new(first, true),
                                    ]),
                                    (false, _) => coedges.push(golf_core::part::Coedge::new(
                                        batch.edge(e)?,
                                        reversed,
                                    )),
                                }
                                Ok::<_, golf_core::part::OperationError>(coedges)
                            })
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let face = batch.face(*f)?;
                batch.set_face_loops(face, loops)?;
            }
            let old = batch.edge(edge)?;
            batch.remove_edge(old)?;
            batch.materialize()?;
            Ok::<_, golf_core::part::OperationError>(())
        })
    })
    .expect("the edge splits")
    .0
}

#[test]
fn a_rim_split_in_two_rounds_as_the_whole_rim_does() {
    let part = plate_with_hole();
    let on_rim =
        |p: Point3| (p.z - 10.).abs() <= PICK && ((p.x - 20.).hypot(p.y - 15.) - 6.).abs() <= PICK;
    let rim = |part: &Part| edges(part, |a, b| on_rim(a) && on_rim(b));
    let whole = edges(&part, |a, b| a == b && a.z == 10.);
    assert_eq!(whole.len(), 1);
    let halves = split(&part, whole[0], 0.5);
    assert_eq!(halves.validate(), Vec::<Issue>::new());
    let chain = rim(&halves);
    assert_eq!(chain.len(), 2);
    let (old, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &whole, 1.5)).expect("the rim rounds");
    let (new, _) = edit_fork(&halves, |target| golf_ops::fillet(target, &chain, 1.5))
        .expect("the halves round");
    assert_eq!(new.validate(), Vec::<Issue>::new());
    mesh_closed(&new);
    let (v_old, v_new) = (volume(&old), volume(&new));
    assert!((v_old - v_new).abs() <= VOLUME * v_old, "{v_old} {v_new}");
    assert_eq!(
        kinds(&new).iter().filter(|k| **k == "torus").count(),
        2,
        "{:?}",
        kinds(&new)
    );
}

#[test]
fn an_aslant_rim_split_where_its_spine_does_not_close_rounds_as_the_whole_rim_does() {
    let part = cut_cylinder();
    let n = Vector3::new(-1., 0., 2.).normalize();
    let on_top = |p: Point3| (p.dot(n) - 20.).abs() <= PICK;
    let whole = edges(&part, |a, b| a == b && on_top(a));
    assert_eq!(whole.len(), 1);
    // Split a third of the way round, so that one piece runs across where the spine starts.
    let pieces = split(&part, whole[0], 1. / 3.);
    let chain = edges(&pieces, |a, b| a != b && on_top(a) && on_top(b));
    assert_eq!(chain.len(), 2);
    let (old, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &whole, 1.)).expect("the rim rounds");
    let (new, _) = edit_fork(&pieces, |target| golf_ops::fillet(target, &chain, 1.))
        .expect("the pieces round");
    assert_eq!(new.validate(), Vec::<Issue>::new());
    mesh_closed(&new);
    let tolerance = new
        .faces()
        .chain(old.faces())
        .map(|(_, rec)| rec.tolerance())
        .fold(0., f64::max);
    // Both rounds are within their tolerance of the true round, about 2π·5 long and π/2 across.
    let area = 2. * PI * 5. * 1.2 * PI / 2.;
    let (v_old, v_new) = (volume(&old), volume(&new));
    assert!(
        (v_old - v_new).abs() <= 2. * area * tolerance + VOLUME * v_old,
        "{v_old} {v_new}"
    );
}

/// `part` with face `face` on `surface`, placed as the face's surface is and then by `inner` in
/// its frame, which must hold the face's vertices; the face's pcurves are found again.
fn with_surface(
    part: &Part,
    face: golf_core::part::FaceKey,
    surface: golf_core::geometry::Surface,
    inner: Isometry3,
) -> Part {
    let rec = part.face_record(face).expect("the face");
    let old = rec.surface_local().retained();
    let same_sense = rec.same_sense();
    let inner = golf_spaces::Rigid::new(inner).expect("a placement");
    let new = golf_core::geometry::Placed::new(
        surface,
        old.isometry.compose(inner).expect("a placement"),
    );
    let loops = rec
        .loops()
        .iter()
        .map(|l| {
            l.iter()
                .map(|c| (c.edge_key(), c.reversed))
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    for &(e, _) in loops.iter().flatten() {
        for v in part.edge_record(e).expect("the edge").ends() {
            let p = point(part, v);
            let uv = new.project(&p, None).expect("the vertex projects");
            assert!(
                (new.point(uv) - p).length() <= PICK,
                "{p:?} is off the surface"
            );
        }
    }
    edit_fork(part, |part| {
        part.edit(|operation| {
            let mut batch = operation.batch()?;
            let reference = batch.face(face)?;
            let support = batch.add_surface(new.geometry.clone())?;
            batch.set_face_surface(reference, support, new.isometry, same_sense)?;
            let loops = loops
                .iter()
                .map(|l| {
                    l.iter()
                        .map(|&(e, reversed)| {
                            Ok(golf_core::part::Coedge::new(batch.edge(e)?, reversed))
                        })
                        .collect::<Result<Vec<_>, golf_core::part::OperationError>>()
                })
                .collect::<Result<Vec<_>, _>>()?;
            batch.set_face_loops(reference, loops)?;
            batch.materialize()?;
            Ok::<_, golf_core::part::OperationError>(())
        })
    })
    .expect("the surface replaces the face's")
    .0
}

/// The face of `part` on a surface `kind` accepts.
fn face_of(
    part: &Part,
    kind: impl Fn(&golf_core::geometry::Surface) -> bool,
) -> golf_core::part::FaceKey {
    part.faces()
        .find(|(_, rec)| kind(rec.surface_local().geometry))
        .map(|(f, _)| f)
        .expect("a face of that kind")
}

/// The top of [`cut_cylinder`].
fn aslant_top(part: &Part) -> golf_core::part::FaceKey {
    let n = Vector3::new(-1., 0., 2.).normalize();
    part.faces()
        .find(|(f, _)| {
            part.face(*f)
                .ok()
                .and_then(|face| face.point_inside_local())
                .is_some_and(|(_, p)| (p.dot(n) - 20.).abs() <= PICK)
        })
        .map(|(f, _)| f)
        .expect("the top")
}

/// `part`'s closed edge `rim` picks rounded by 1 with `face` on `surface`, the same surface with
/// another description placed by `inner`, against it rounded as it is: the two are within their
/// tolerance of each other, over a round of about `area`.
fn rounded_on(
    part: &Part,
    face: golf_core::part::FaceKey,
    surface: golf_core::geometry::Surface,
    inner: Isometry3,
    rim: impl Fn(Point3) -> bool,
    area: f64,
) {
    let kind = surface.kind();
    let replaced = with_surface(part, face, surface, inner);
    assert_eq!(replaced.validate(), Vec::<Issue>::new());
    let rims = |part: &Part| edges(part, |a, b| a == b && rim(a));
    assert_eq!(rims(part).len(), 1);
    let (old, _) = edit_fork(part, |target| golf_ops::fillet(target, &rims(part), 1.))
        .expect("the rim rounds");
    let (new, _) = edit_fork(&replaced, |target| {
        golf_ops::fillet(target, &rims(&replaced), 1.)
    })
    .expect("the rim beside the other surface rounds");
    assert_eq!(new.validate(), Vec::<Issue>::new());
    mesh_closed(&new);
    assert!(
        new.faces()
            .any(|(_, rec)| rec.surface_local().geometry.kind() == kind),
        "{:?}",
        kinds(&new)
    );
    let tolerance = new
        .faces()
        .chain(old.faces())
        .map(|(_, rec)| rec.tolerance())
        .fold(0., f64::max);
    let (v_old, v_new) = (volume(&old), volume(&new));
    assert!(
        (v_old - v_new).abs() <= 2. * area * tolerance + VOLUME * v_old,
        "{v_old} {v_new}"
    );
}

/// A prism 10 high on the sector of radius 10 from -75° to 75° about the z axis, its wall the
/// one rational quadratic span of that arc, with weights 1, cos 75°, 1, run straight up.
fn rational_sector() -> Part {
    let (radius, half) = (10., 75_f64.to_radians());
    let at = |angle: f64| Point2::new(radius * angle.cos(), radius * angle.sin());
    let mut sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    sketch.segment(Point2::ZERO, at(-half));
    sketch
        .arc(Point2::ZERO, at(-half), 2. * half)
        .expect("an arc");
    sketch.segment(at(half), Point2::ZERO);
    let region = golf_sketch::regions(&golf_sketch::wires(&sketch, 1e-9).expect("valid curves"))
        .pop()
        .expect("the curves bound a region");
    let part = golf_ops::extrude(&region, &Isometry3::IDENTITY, 10.)
        .expect("it extrudes")
        .0;
    let wall = face_of(&part, |s| {
        matches!(s, golf_core::geometry::Surface::Cylinder(_))
    });
    let corner = Point2::new(radius / half.cos(), 0.);
    let net = [at(-half), corner, at(half)]
        .into_iter()
        .flat_map(|p| [0., 10.].map(|z| Point3::new(p.x, p.y, z)))
        .collect();
    let weights = [1., half.cos(), 1.]
        .into_iter()
        .flat_map(|w| [w; 2])
        .collect();
    let patch = golf_core::nurbs::NurbsSurface::new(
        golf_core::nurbs::KnotVector::bezier(2).expect("degree 2"),
        golf_core::nurbs::KnotVector::bezier(1).expect("degree 1"),
        net,
        Some(weights),
    )
    .expect("a rational patch");
    let surface = golf_core::geometry::Surface::Nurbs(Box::new(
        golf_core::geometry::NurbsSurface::new(patch),
    ));
    let placement = part
        .face_record(wall)
        .expect("the wall")
        .surface_local()
        .isometry;
    let inner = *placement.inverse().expect("a placement").raw();
    with_surface(&part, wall, surface, inner)
}

#[test]
fn rounding_beside_a_rational_patch_carries_it_on_with_positive_weights() {
    // The patch's one span carried on as far as the round needs has a weight below zero; short
    // spans past its ends have none.
    let part = rational_sector();
    assert_eq!(part.validate(), Vec::<Issue>::new());
    let rim = edges(&part, |a, b| {
        a.z == 10. && b.z == 10. && a.x > 1. && b.x > 1.
    });
    assert_eq!(rim.len(), 1);
    let r = 2.;
    let (round, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &rim, r)).expect("the rim rounds");
    // The round's section turned through 150° about the axis, by Pappus.
    let turn = 150_f64.to_radians();
    let (area, centroid) = corner_region();
    let expected = turn / 2. * 100. * 10. - turn * area * r * r * (10. - centroid * r);
    let tolerance = tolerance_of(&round);
    let found = volume(&round);
    assert_eq!(round.validate(), Vec::<Issue>::new());
    assert_eq!((round.faces().count(), round.edges().count()), (6, 12));
    mesh_closed(&round);
    // The contacts are within the round's tolerance of the patch, about 25 long.
    assert!(
        (found - expected).abs() <= 2. * 25. * PI / 2. * r * tolerance + VOLUME * expected,
        "{found} {expected}"
    );
}

/// A prism 10 high on the arc of radius 10 about the z axis from -75° to 75°, closed by lines from
/// its ends to (0, ±3) and between those: its sides meet the arc aslant.
fn aslant_sector() -> Part {
    let (radius, half) = (10., 75_f64.to_radians());
    let at = |angle: f64| Point2::new(radius * angle.cos(), radius * angle.sin());
    let mut sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    sketch.segment(Point2::new(0., -3.), at(-half));
    sketch
        .arc(Point2::ZERO, at(-half), 2. * half)
        .expect("an arc");
    sketch.segment(at(half), Point2::new(0., 3.));
    sketch.segment(Point2::new(0., 3.), Point2::new(0., -3.));
    let region = golf_sketch::regions(&golf_sketch::wires(&sketch, 1e-9).expect("valid curves"))
        .pop()
        .expect("the curves bound a region");
    golf_ops::extrude(&region, &Isometry3::IDENTITY, 10.)
        .expect("it extrudes")
        .0
}

#[test]
fn an_arc_ending_on_planes_aslant_to_it_rounds_through_the_general_step() {
    let part = aslant_sector();
    let rim = edges(&part, |a, b| {
        a.z == 10. && b.z == 10. && a.x > 1. && b.x > 1.
    });
    assert_eq!(rim.len(), 1);
    let (radius, r) = (10., 2.);
    let (round, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &rim, r)).expect("the rim rounds");
    // The round takes off its section at each distance ρ from the axis, `h(ρ)` deep, through the
    // angle the sides leave there, which they cross aslant; ρ = 8 + 2 sin φ smooths `h`.
    let side = |rho: f64| {
        // Where the side from (0, 3) to the arc's end at 75° is ρ from the axis.
        let (p, q) = (
            Point2::new(0., 3.),
            Point2::new(
                radius * 75_f64.to_radians().cos(),
                radius * 75_f64.to_radians().sin(),
            ),
        );
        let d = q - p;
        let (a, b, c) = (d.dot(d), 2. * p.dot(d), p.dot(p) - rho * rho);
        let t = (-b + (b * b - 4. * a * c).sqrt()) / (2. * a);
        let x = p + d * t;
        x.y.atan2(x.x)
    };
    let rule = golf_spaces::quadrature::GaussLegendre::new(64.try_into().expect("not zero"));
    let removed = rule.integrate(0., PI / 2., |phi| {
        let rho = radius - r + r * phi.sin();
        rho * 2. * side(rho) * r * (1. - phi.cos()) * r * phi.cos()
    });
    let turn = 150_f64.to_radians();
    let ends =
        [-75_f64, 75.].map(|d| (radius * d.to_radians().cos(), radius * d.to_radians().sin()));
    // The quadrilateral (0, -3), the arc's ends, (0, 3), and the arc's segment beyond its chord.
    let quadrilateral =
        ends[0].0 * 3. + ends[1].0 * 3. + (ends[0].0 * ends[1].1 - ends[1].0 * ends[0].1);
    let area = quadrilateral / 2. + radius * radius / 2. * (turn - turn.sin());
    let expected = area * 10. - removed;
    let tolerance = tolerance_of(&round);
    assert_eq!(round.validate(), Vec::<Issue>::new());
    assert_eq!((round.faces().count(), round.edges().count()), (7, 15));
    mesh_closed(&round);
    let found = volume(&round);
    assert!(
        (found - expected).abs() <= 2. * 30. * PI / 2. * r * tolerance + VOLUME * expected,
        "{found} {expected}"
    );
}

/// A 10 box less what is past the planes x + y/2 = 10 and x - z/2 = 5, which meet along a line
/// through (10, 0, 10), so that the top's edge along x at y = 0 ends at a vertex of four edges.
fn box_with_a_crease_at_its_end() -> Part {
    let mut part = golf_ops::cuboid(10., 10., 10.).expect("the box is valid").0;
    let block = golf_ops::cuboid(100., 100., 100.).expect("a block").0;
    // Each block's face x = 0 on the plane through `on` with normal `normal`, the block beyond.
    for (on, rotation) in [
        (
            Vector3::new(10., 0., 0.),
            Rotation3::from_rotation_z(0.5_f64.atan()),
        ),
        (
            Vector3::new(10., 0., 10.),
            Rotation3::from_rotation_y(0.5_f64.atan()),
        ),
    ] {
        let at = Isometry3::from_parts(on - rotation * Vector3::new(0., 50., 50.), rotation);
        golf_ops::boolean(&mut part, &common::placed(&block, &at), BooleanOp::Cut)
            .expect("the block is cut off");
    }
    part
}

#[test]
fn a_round_ending_at_a_vertex_of_four_edges_is_cut_by_both_faces_beyond_it() {
    let part = box_with_a_crease_at_its_end();
    let end = Point3::new(10., 0., 10.);
    assert_eq!(
        part.vertices()
            .filter(|(_, rec)| (rec.point_local() - end).length() <= PICK)
            .count(),
        1
    );
    let edge = edges(&part, |a, b| {
        [a, b]
            .iter()
            .all(|p| p.y.abs() <= PICK && (p.z - 10.).abs() <= PICK)
    });
    assert_eq!(edge.len(), 1);
    let r = 1.;
    let (round, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &edge, r)).expect("the edge rounds");
    // The round takes off its section, the corner square less the quarter disc about (y, z) =
    // (1, 9), along x from 0 to the nearer of the two planes, in polar coordinates about that
    // centre on each side of the diagonal where the planes cross it.
    let rule = golf_spaces::quadrature::GaussLegendre::new(32.try_into().expect("not zero"));
    let length = |y: f64, z: f64| (10. - y / 2.).min(5. + z / 2.);
    let half = |from: f64, to: f64, reach: fn(f64) -> f64| {
        rule.integrate(from, to, |theta| {
            let (sin, cos) = theta.sin_cos();
            rule.integrate(1., reach(theta), |rho| {
                length(1. + rho * cos, 9. + rho * sin) * rho
            })
        })
    };
    let removed =
        half(PI / 2., 3. * PI / 4., |t| 1. / t.sin()) + half(3. * PI / 4., PI, |t| -1. / t.cos());
    let expected = volume(&part) - removed;
    let tolerance = tolerance_of(&round);
    assert_eq!(round.validate(), Vec::<Issue>::new());
    mesh_closed(&round);
    assert_eq!(
        (round.faces().count(), round.edges().count()),
        (part.faces().count() + 1, part.edges().count() + 4)
    );
    let found = volume(&round);
    assert!(
        (found - expected).abs() <= 2. * 10. * PI / 2. * r * tolerance + VOLUME * expected,
        "{found} {expected}"
    );
}

/// The bottom and front faces of a 10 cube, sewn into one sheet that meets along the x axis.
fn bottom_and_front() -> Part {
    let (cube, _) = golf_ops::cuboid(10., 10., 10.).expect("a cube");
    let kept = cube
        .faces()
        .filter(|(f, _)| {
            let view = cube.face(*f).expect("a face");
            let (_, at) = view.point_inside_local().expect("a point inside the face");
            let n = view.surface_normal_at_local(at).expect("a normal");
            n.z < -0.5 || n.y < -0.5
        })
        .map(|(f, _)| (&cube, f))
        .collect::<Vec<_>>();
    golf_ops::sew(&kept, 1e-9).expect("the faces join").0
}

#[test]
fn rounding_an_edge_of_a_sheet_ends_the_round_where_the_sheet_ends() {
    let part = bottom_and_front();
    assert_eq!(part.sheets().count(), 1);
    let crease = edges(&part, |a, b| {
        a.y == 0. && a.z == 0. && b.y == 0. && b.z == 0.
    });
    assert_eq!(crease.len(), 1);
    let r = 1.;
    let (round, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &crease, r)).expect("the crease rounds");
    let (general, _) = edit_fork(&part, |target| {
        golf_ops::fillet_by_general_step(target, &crease, r)
    })
    .expect("the sheet's crease rounds through the general step");
    same_vertices(&round, &general);
    assert_eq!(general.validate(), Vec::<Issue>::new());
    assert_eq!((general.sheets().count(), general.bodies().count()), (1, 0));
    assert_eq!(round.validate(), Vec::<Issue>::new());
    assert_eq!((round.sheets().count(), round.bodies().count()), (1, 0));
    assert_eq!((round.faces().count(), round.edges().count()), (3, 10));
    // Each square loses a strip of width r along the crease, and a quarter cylinder joins them.
    let expected = 2. * 10. * (10. - r) + PI / 2. * r * 10.;
    let found = round
        .mass_properties()
        .expect("every face has a domain")
        .area;
    let tolerance = tolerance_of(&round);
    assert!(
        (found - expected).abs() <= 2. * 10. * tolerance + VOLUME * expected,
        "{found} {expected}"
    );
}

/// A prism 10 high on the L of the square 0 to 10 less the square 5 to 10, in x and y.
fn ell_prism() -> Part {
    let mut sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    sketch.polygon(&[
        Point2::new(0., 0.),
        Point2::new(10., 0.),
        Point2::new(10., 5.),
        Point2::new(5., 5.),
        Point2::new(5., 10.),
        Point2::new(0., 10.),
    ]);
    let region = golf_sketch::regions(&golf_sketch::wires(&sketch, 1e-9).expect("valid curves"))
        .pop()
        .expect("the sides bound a region");
    golf_ops::extrude(&region, &Isometry3::IDENTITY, 10.)
        .expect("it extrudes")
        .0
}

#[test]
fn a_concave_edge_and_the_convex_edges_meeting_it_round_the_concave_edge_first() {
    let part = ell_prism();
    let at_corner = |p: Point3| p.x == 5. && p.y == 5.;
    let chosen = edges(&part, |a, b| {
        (at_corner(a) && at_corner(b))
            || (a.z == 10. && b.z == 10. && (at_corner(a) || at_corner(b)))
    });
    assert_eq!(chosen.len(), 3);
    let r = 1.;
    let (round, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &chosen, r)).expect("the edges round");
    // The concave edge's round adds its section along the height; the convex rounds then take
    // theirs off along the top's sides, 5 - r long each, and round the concave round's arc,
    // turned through a quarter about its axis, 2r from it less the section's centroid.
    let (area, centroid) = corner_region();
    let added = area * r * r * 10.;
    let removed = 2. * area * r * r * (5. - r) + PI / 2. * area * r * r * (r + centroid * r);
    let expected = 750. + added - removed;
    let tolerance = tolerance_of(&round);
    assert_eq!(round.validate(), Vec::<Issue>::new());
    mesh_closed(&round);
    let found = volume(&round);
    assert!(
        (found - expected).abs() <= 2. * 20. * r * tolerance + VOLUME * expected,
        "{found} {expected}"
    );
}

#[test]
fn a_round_of_an_arc_running_on_smoothly_into_lines_ends_on_flat_ends_square_to_it() {
    // One quarter circle of the rounded box's top: past each end the top's edge runs on along a
    // line, which is not rounded, and the corner's cylinder into a plane.
    let part = rounded_box();
    let top = |p: Point3| (p.z - 10.).abs() <= PICK;
    let arc = edges(&part, |a, b| {
        top(a) && top(b) && a.x > 16. && b.x > 16. && a.y < 4. && b.y < 4. && (a - b).length() > 1.
    });
    assert_eq!(arc.len(), 1);
    let r = 1.;
    let (round, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &arc, r)).expect("the arc rounds");
    // The flat ends lie on the planes through the corner's axis, so the round takes off its
    // section turned through a quarter about the axis, 3 less the centroid's distance from it.
    let (area, centroid) = corner_region();
    let expected = volume(&part) - PI / 2. * area * r * r * (3. - centroid * r);
    assert_eq!(round.validate(), Vec::<Issue>::new());
    mesh_closed(&round);
    assert_eq!(
        (
            round.faces().count(),
            round.edges().count(),
            round.vertices().count()
        ),
        (
            part.faces().count() + 3,
            part.edges().count() + 7,
            part.vertices().count() + 4
        )
    );
    let tolerance = tolerance_of(&round);
    let found = volume(&round);
    assert!(
        (found - expected).abs() <= 2. * 5. * r * tolerance + VOLUME * expected,
        "{found} {expected}"
    );
}

#[test]
fn a_round_of_a_line_running_on_smoothly_into_arcs_leaves_through_the_corners() {
    // The front of the rounded box's top, from x = 3 to 17: past each end the top's edge runs on
    // round a corner of radius 3, which is not rounded, and the front into the corner's cylinder.
    let part = rounded_box();
    let top = |p: Point3| (p.z - 10.).abs() <= PICK && p.y.abs() <= PICK;
    let line = edges(&part, |a, b| top(a) && top(b));
    assert_eq!(line.len(), 1);
    let r = 1.;
    let (round, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &line, r)).expect("the line rounds");
    // Each point of the section, the corner square less the quarter disc about (y, z) = (1, 9),
    // is taken off along x out to where it leaves the corners' cylinders of radius 3 about
    // (3, 3) and (17, 3): 14 plus twice the square root of 9 less its distance from y = 3 squared.
    let rule = golf_spaces::quadrature::GaussLegendre::new(32.try_into().expect("not zero"));
    let length = |y: f64| 14. + 2. * (9. - (3. - y) * (3. - y)).sqrt();
    let half = |from: f64, to: f64, reach: fn(f64) -> f64| {
        rule.integrate(from, to, |theta| {
            let cos = theta.cos();
            rule.integrate(1., reach(theta), |rho| length(1. + rho * cos) * rho)
        })
    };
    let removed =
        half(PI / 2., 3. * PI / 4., |t| 1. / t.sin()) + half(3. * PI / 4., PI, |t| -1. / t.cos());
    let expected = volume(&part) - removed;
    assert_eq!(round.validate(), Vec::<Issue>::new());
    mesh_closed(&round);
    assert_eq!(
        (
            round.faces().count(),
            round.edges().count(),
            round.vertices().count()
        ),
        (
            part.faces().count() + 1,
            part.edges().count() + 3,
            part.vertices().count() + 2
        )
    );
    let tolerance = tolerance_of(&round);
    let found = volume(&round);
    assert!(
        (found - expected).abs() <= 2. * 20. * r * tolerance + VOLUME * expected,
        "{found} {expected}"
    );
}

/// [`cut_cylinder`]'s rim rounded with its wall on `surface`, as [`rounded_on`].
fn aslant_rim_on(surface: golf_core::geometry::Surface) {
    let part = cut_cylinder();
    let wall = face_of(&part, |s| {
        matches!(s, golf_core::geometry::Surface::Cylinder(_))
    });
    let n = Vector3::new(-1., 0., 2.).normalize();
    let rim = |p: Point3| (p.dot(n) - 20.).abs() <= PICK;
    // The round is about 2π·5 long and about π/2 across, more where the rim is aslant.
    let area = 2. * PI * 5. * 1.2 * PI / 2.;
    rounded_on(&part, wall, surface, Isometry3::IDENTITY, rim, area);
}

#[test]
fn an_aslant_rim_beside_an_extrusion_rounds_as_beside_the_cylinder() {
    let circle = golf_core::geometry::Circle::full(5.).expect("a circle");
    let wall = golf_core::geometry::Extrusion::new(
        golf_core::geometry::Curve::Circle(circle),
        golf_spaces::Isometry2::IDENTITY,
    )
    .expect("an extrusion");
    aslant_rim_on(wall.into());
}

#[test]
fn an_aslant_rim_beside_a_revolution_rounds_as_beside_the_cylinder() {
    let (line, placement) =
        golf_core::geometry::Line::between(&Point2::new(5., 0.), &Point2::new(5., 40.))
            .expect("a line");
    let wall =
        golf_core::geometry::Revolution::new(golf_core::geometry::Curve::Line(line), placement)
            .expect("clear of the axis");
    aslant_rim_on(wall.into());
}

#[test]
fn an_aslant_rim_beside_a_loft_rounds_as_beside_the_cylinder() {
    let circle = golf_core::geometry::Circle::full(5.).expect("a circle");
    let section = |z: f64| golf_core::geometry::LoftSection {
        curve: golf_core::geometry::Curve::Circle(circle),
        isometry: golf_spaces::Rigid::new(Isometry3::translation(0., 0., z)).expect("a placement"),
        range: (0., circle.period()),
    };
    let wall = golf_core::geometry::Loft::new(
        vec![section(0.), section(40.)],
        vec![0., 40.],
        circle.period(),
        true,
        None,
    )
    .expect("a loft");
    aslant_rim_on(wall.into());
}

#[test]
fn an_aslant_rim_beside_a_sweep_rounds_as_beside_the_cylinder() {
    let (line, placement) =
        golf_core::geometry::Line::between(&Point3::ZERO, &Point3::new(0., 0., 40.))
            .expect("a line");
    let path = golf_core::geometry::Placed::new(
        golf_core::geometry::Curve::Line(line),
        golf_spaces::Rigid::new(placement).expect("a placement"),
    );
    let samples = [0., 10., 20., 30., 40.].map(|u| (golf_core::geometry::Umm(u), Vector3::X));
    let frame = golf_core::geometry::HermiteFrame::new(path, &samples).expect("a frame");
    let profile = golf_core::geometry::Pcurve::new(
        golf_core::geometry::Circle::full(5.)
            .expect("a circle")
            .into(),
        golf_spaces::Rigid::IDENTITY,
    );
    let wall = golf_core::geometry::Sweep::new(
        profile,
        std::sync::Arc::new(golf_core::geometry::SweepFrame::interpolated(frame)),
        [golf_core::geometry::Umm(0.), golf_core::geometry::Umm(40.)],
    )
    .expect("a tube");
    aslant_rim_on(wall.into());
}

#[test]
fn a_rim_beside_a_sweep_that_starts_at_it_rounds_as_beside_the_cylinder() {
    // The wall's sweep starts at the bottom, so the contact on it is near the end of the sweep's
    // parameters.
    let (line, placement) =
        golf_core::geometry::Line::between(&Point3::ZERO, &Point3::new(0., 0., 40.))
            .expect("a line");
    let path = golf_core::geometry::Placed::new(
        golf_core::geometry::Curve::Line(line),
        golf_spaces::Rigid::new(placement).expect("a placement"),
    );
    let samples = [0., 10., 20., 30., 40.].map(|u| (golf_core::geometry::Umm(u), Vector3::X));
    let frame = golf_core::geometry::HermiteFrame::new(path, &samples).expect("a frame");
    let profile = golf_core::geometry::Pcurve::new(
        golf_core::geometry::Circle::full(5.)
            .expect("a circle")
            .into(),
        golf_spaces::Rigid::IDENTITY,
    );
    let wall = golf_core::geometry::Sweep::new(
        profile,
        std::sync::Arc::new(golf_core::geometry::SweepFrame::interpolated(frame)),
        [golf_core::geometry::Umm(0.), golf_core::geometry::Umm(40.)],
    )
    .expect("a tube");
    let part = cut_cylinder();
    let face = face_of(&part, |s| {
        matches!(s, golf_core::geometry::Surface::Cylinder(_))
    });
    let bottom = |p: Point3| p.z.abs() <= PICK;
    rounded_on(
        &part,
        face,
        wall.into(),
        Isometry3::IDENTITY,
        bottom,
        2. * PI * 5. * PI / 2.,
    );
}

#[test]
fn an_aslant_rim_beside_an_offset_top_rounds_as_beside_the_plane() {
    let knots = |a: f64, b: f64| {
        golf_core::nurbs::KnotVector::new(vec![a, a, b, b], 1, false).expect("knots")
    };
    let points = [-100., 100.]
        .iter()
        .flat_map(|&u| [-100., 100.].map(|v| Point3::new(u, v, 0.)))
        .collect();
    let patch =
        golf_core::nurbs::NurbsSurface::new(knots(-100., 100.), knots(-100., 100.), points, None)
            .expect("a flat patch");
    let base = std::sync::Arc::new(golf_core::geometry::Surface::Nurbs(Box::new(
        golf_core::geometry::NurbsSurface::new(patch),
    )));
    let options = golf_core::geometry::OffsetOptions {
        bases: golf_core::geometry::OffsetBases::Every,
        ..golf_core::geometry::OffsetOptions::default()
    };
    let range = [
        golf_core::geometry::UVmm::new(-100., -100.),
        golf_core::geometry::UVmm::new(100., 100.),
    ];
    let top = golf_core::geometry::Offset::new(base, 1., range, &options).expect("regular");
    let part = cut_cylinder();
    let face = aslant_top(&part);
    let n = Vector3::new(-1., 0., 2.).normalize();
    let rim = |p: Point3| (p.dot(n) - 20.).abs() <= PICK;
    // The base patch 1 below the top, moved 1 along its normal.
    let below = Isometry3::from_translation(Vector3::new(0., 0., -1.));
    rounded_on(
        &part,
        face,
        top.into(),
        below,
        rim,
        2. * PI * 5. * 1.2 * PI / 2.,
    );
}

/// A cylinder of radius 7.9375 and height 4 whose wall has a seam edge, as many files give one.
const SEAMED_CYLINDER: &str = "ISO-10303-21;
HEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;
DATA;
#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=CARTESIAN_POINT('',(0.,0.,4.));
#3=CARTESIAN_POINT('',(-7.9375,0.,0.));
#4=CARTESIAN_POINT('',(-7.9375,0.,4.));
#5=DIRECTION('',(0.,0.,1.));
#6=DIRECTION('',(1.,0.,0.));
#8=AXIS2_PLACEMENT_3D('',#1,#5,#6);
#9=AXIS2_PLACEMENT_3D('',#2,#5,#6);
#10=CYLINDRICAL_SURFACE('',#8,7.9375);
#11=PLANE('',#8);
#12=PLANE('',#9);
#13=CIRCLE('',#8,7.9375);
#14=CIRCLE('',#9,7.9375);
#15=VECTOR('',#5,1.);
#16=LINE('',#3,#15);
#20=VERTEX_POINT('',#3);
#21=VERTEX_POINT('',#4);
#30=EDGE_CURVE('',#20,#20,#13,.T.);
#31=EDGE_CURVE('',#21,#21,#14,.T.);
#32=EDGE_CURVE('',#20,#21,#16,.T.);
#40=ORIENTED_EDGE('',*,*,#30,.T.);
#41=ORIENTED_EDGE('',*,*,#32,.T.);
#42=ORIENTED_EDGE('',*,*,#31,.F.);
#43=ORIENTED_EDGE('',*,*,#32,.F.);
#44=ORIENTED_EDGE('',*,*,#30,.F.);
#45=ORIENTED_EDGE('',*,*,#31,.T.);
#50=EDGE_LOOP('',(#40,#41,#42,#43));
#51=FACE_OUTER_BOUND('',#50,.T.);
#52=ADVANCED_FACE('',(#51),#10,.T.);
#53=EDGE_LOOP('',(#44));
#54=FACE_OUTER_BOUND('',#53,.T.);
#55=ADVANCED_FACE('',(#54),#11,.F.);
#56=EDGE_LOOP('',(#45));
#57=FACE_OUTER_BOUND('',#56,.T.);
#58=ADVANCED_FACE('',(#57),#12,.T.);
#60=CLOSED_SHELL('',(#52,#55,#58));
#61=MANIFOLD_SOLID_BREP('',#60);
#62=AXIS2_PLACEMENT_3D('',#1,$,$);
#63=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));
#64=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNIT_ASSIGNED_CONTEXT((#63))REPRESENTATION_CONTEXT('',''));
#65=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#62,#61),#64);
ENDSEC;
END-ISO-10303-21;";

/// [`SEAMED_CYLINDER`] as golf reads it.
fn seamed_cylinder() -> Part {
    let read = golf_step_io::read(SEAMED_CYLINDER.as_bytes(), &Default::default())
        .expect("the file reads");
    let (_, entry) = read.assembly.parts().next().expect("one part");
    entry.fork().expect("an independent part").0
}

/// The volume of [`SEAMED_CYLINDER`] with `rims` of its rims rounded to radius `r`: each round
/// takes off its section turned about the axis, by Pappus.
fn seamed_cylinder_rounded(rims: f64, r: f64) -> f64 {
    let radius = 7.9375;
    let (area, centroid) = corner_region();
    PI * radius * radius * 4. - rims * area * r * r * 2. * PI * (radius - centroid * r)
}

#[test]
fn a_rim_whose_vertex_has_a_seam_on_it_rounds_and_the_seam_runs_to_the_round() {
    let part = seamed_cylinder();
    let top = edges(&part, |a, b| a == b && a.z > 2.);
    assert_eq!(top.len(), 1);
    let (round, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &top, 1.)).expect("the rim rounds");
    // The seam runs from the bottom rim to where the round touches the wall.
    check(&round, seamed_cylinder_rounded(1., 1.), 4, 4);
    has_vertex(&round, Point3::new(-7.9375, 0., 3.));
}

#[test]
fn every_edge_of_a_cylinder_with_a_seam_rounds_its_rims_and_leaves_its_seam() {
    let part = seamed_cylinder();
    let all = part.edges().map(|(e, _)| e).collect::<Vec<_>>();
    assert_eq!(all.len(), 3);
    let (round, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &all, 1.)).expect("the rims round");
    check(&round, seamed_cylinder_rounded(2., 1.), 5, 5);
    has_vertex(&round, Point3::new(-7.9375, 0., 1.));
    has_vertex(&round, Point3::new(-7.9375, 0., 3.));
    let seam = edges(&part, |a, b| a != b);
    assert_eq!(
        edit_fork(&part, |target| golf_ops::fillet(target, &seam, 1.)).err(),
        Some(OpError::Invalid("no edges to blend"))
    );
}

#[test]
fn a_round_whose_top_runs_on_onto_one_plane_ends_on_a_flat_end() {
    // The box's front top edge, from x = 0 to 20: past x = 20 the front runs on smoothly into the
    // end's half cylinder of radius 5 about (20, 5), and the top runs on into the end's top on one
    // plane, so it is that face which runs on smoothly, and the round ends on the plane x = 20.
    let part = d_shape();
    let side = edges(&part, |a, b| {
        a.z == 10. && b.z == 10. && a.y == 0. && b.y == 0.
    });
    assert_eq!(side.len(), 1);
    let (round, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &side, 1.)).expect("the side rounds");
    let (area, _) = corner_region();
    let removed = area * 20.;
    let expected = volume(&part) - removed;
    assert_eq!(round.validate(), Vec::<Issue>::new());
    mesh_closed(&round);
    let found = volume(&round);
    assert!(
        (found - expected).abs() <= 2. * 25. * tolerance_of(&round) + VOLUME * expected,
        "{found} {expected}"
    );
}

#[test]
fn a_round_whose_end_face_it_does_not_reach_is_refused() {
    // The front ends at x = 5 on a face turned 3° from it: the ball touching the top would cross
    // that face about 19 radii further on.
    let mut part = golf_ops::cuboid(10., 10., 10.).expect("the box is valid").0;
    let at = Isometry3::from_parts(
        Vector3::new(5., 0., -5.),
        Rotation3::from_rotation_z(3_f64.to_radians()),
    ) * Isometry3::from_translation(Vector3::new(-20., -40., 0.));
    let wedge = common::placed(&golf_ops::cuboid(40., 40., 40.).expect("a box").0, &at);
    golf_ops::boolean(&mut part, &wedge, BooleanOp::Cut).expect("the wedge is cut");
    let edge = edges(&part, |a, b| {
        a.z == 10. && b.z == 10. && a.y == 0. && b.y == 0.
    });
    assert_eq!(edge.len(), 1);
    assert_eq!(
        edit_fork(&part, |target| golf_ops::fillet_by_general_step(
            target, &edge, 1.
        ))
        .err(),
        Some(OpError::Unsupported(
            "a fillet's end that does not cross its end face"
        ))
    );
}

/// A prism 10 high on a cubic from (0, 0) up and over to (10, 0), closed below by three lines
/// through (10, -5) and (0, -5): its curved wall is an extrusion of the cubic, which ends where
/// the cubic does.
fn arched_prism() -> Part {
    use golf_sketch::Entity;
    let cubic = golf_core::nurbs::NurbsCurve::new(
        golf_core::nurbs::KnotVector::bezier(3).expect("cubic knots"),
        vec![
            Point2::new(0., 0.),
            Point2::new(3., 3.),
            Point2::new(7., 3.),
            Point2::new(10., 0.),
        ],
        None,
    )
    .expect("a cubic");
    let mut sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    sketch.add(Entity::Spline(cubic));
    sketch.segment(Point2::new(10., 0.), Point2::new(10., -5.));
    sketch.segment(Point2::new(10., -5.), Point2::new(0., -5.));
    sketch.segment(Point2::new(0., -5.), Point2::new(0., 0.));
    let region = golf_sketch::regions(&golf_sketch::wires(&sketch, 1e-9).expect("valid curves"))
        .pop()
        .expect("the curves bound a region");
    golf_ops::extrude(&region, &Isometry3::IDENTITY, 10.)
        .expect("it extrudes")
        .0
}

#[test]
fn a_round_that_needs_a_face_past_its_surface_is_refused() {
    let part = arched_prism();
    assert!(
        part.faces().any(|(_, rec)| matches!(
            rec.surface_local().geometry.as_ref(),
            golf_core::geometry::Surface::Extrusion(_)
        )),
        "{:?}",
        kinds(&part)
    );
    let arch = edges(&part, |a, b| {
        a.z == 10. && b.z == 10. && a.y.abs() <= PICK && b.y.abs() <= PICK && a != b
    });
    assert_eq!(arch.len(), 1);
    assert_eq!(
        edit_fork(&part, |target| golf_ops::fillet(target, &arch, 1.)).err(),
        Some(OpError::Unsupported(
            "a fillet whose ball runs past a face's surface"
        ))
    );
}

/// The volume a round of radius `r` takes off a 10 box's corner and the three edges from it,
/// which run on to the faces at their far ends: each edge's section over its length past the
/// corner's cube, and the corner's cube less the ball's eighth.
fn corner_removed(r: f64) -> f64 {
    let (area, _) = corner_region();
    3. * area * r * r * (10. - r) + r * r * r * (1. - PI / 6.)
}

/// The three edges at the corner of `part` at `corner`.
fn at_corner(part: &Part, corner: Point3) -> Vec<EdgeKey> {
    edges(part, |a, b| {
        (a - corner).length() <= PICK || (b - corner).length() <= PICK
    })
}

#[test]
fn a_box_corner_through_the_general_step_is_as_through_the_planes_step() {
    let part = golf_ops::cuboid(10., 10., 10.).expect("the box is valid").0;
    let corner = at_corner(&part, Point3::new(10., 10., 10.));
    assert_eq!(corner.len(), 3);
    let (old, _) = edit_fork(&part, |target| golf_ops::fillet(target, &corner, 2.))
        .expect("the corner rounds");
    let (new, _) = edit_fork(&part, |target| {
        golf_ops::fillet_by_general_step(target, &corner, 2.)
    })
    .expect("the corner rounds through the general step");
    check(&new, 1000. - corner_removed(2.), 10, 21);
    assert_eq!(kinds(&new), kinds(&old));
    same_vertices(&old, &new);
}

#[test]
fn a_box_corner_beside_a_flat_patch_rounds_with_a_ball() {
    let part = box_with_a_patch_top();
    let corner = at_corner(&part, Point3::new(10., 10., 10.));
    assert_eq!(corner.len(), 3);
    let (round, _) = edit_fork(&part, |target| golf_ops::fillet(target, &corner, 2.))
        .expect("the corner rounds");
    check(&round, 1000. - corner_removed(2.), 10, 21);
    assert!(kinds(&round).contains(&"sphere"), "{:?}", kinds(&round));
}

#[test]
fn a_corner_of_a_groove_and_two_planes_rounds_with_a_ball() {
    let part = grooved();
    let corner = at_corner(&part, Point3::new(0., 2., 10.));
    assert_eq!(corner.len(), 3);
    let (round, _) = edit_fork(&part, |target| golf_ops::fillet(target, &corner, 0.5))
        .expect("the corner rounds");
    assert_eq!(round.validate(), Vec::<Issue>::new());
    mesh_closed(&round);
    assert!(volume(&round) < volume(&part));
    assert!(kinds(&round).contains(&"sphere"), "{:?}", kinds(&round));
}

#[test]
fn a_corner_of_convex_and_concave_rounds_through_the_general_step_rounds_the_concave_edge_first() {
    let mut part = golf_ops::cuboid(10., 10., 10.).expect("the box is valid").0;
    let notch = common::placed(
        &golf_ops::cuboid(6., 6., 12.).expect("a box").0,
        &Isometry3::from_translation(Vector3::new(4., 4., -1.)),
    );
    golf_ops::boolean(&mut part, &notch, BooleanOp::Cut).expect("the notch is cut");
    let corner = at_corner(&part, Point3::new(4., 4., 10.));
    assert_eq!(corner.len(), 3);
    let r = 1.;
    let (round, _) = edit_fork(&part, |target| {
        golf_ops::fillet_by_general_step(target, &corner, r)
    })
    .expect("the corner rounds");
    // As the L prism's corner: the concave edge's round adds its section along the height, and
    // the convex rounds take theirs off along the top's sides, 6 - r long each, and round the
    // concave round's arc.
    let (area, centroid) = corner_region();
    let added = area * r * r * 10.;
    let removed = 2. * area * r * r * (6. - r) + PI / 2. * area * r * r * (r + centroid * r);
    let expected = 640. + added - removed;
    assert_eq!(round.validate(), Vec::<Issue>::new());
    let found = volume(&round);
    assert!(
        (found - expected).abs() <= 2. * 20. * r * tolerance_of(&round) + VOLUME * expected,
        "{found} {expected}"
    );
}

#[test]
fn two_rounds_at_a_box_corner_through_the_general_step_are_as_through_the_planes_step() {
    let part = golf_ops::cuboid(10., 10., 10.).expect("the box is valid").0;
    let two = edges(&part, |a, b| {
        let top = a.z == 10. && b.z == 10.;
        top && ((a.x == 10. && b.x == 10.) || (a.y == 10. && b.y == 10.))
    });
    assert_eq!(two.len(), 2);
    let r = 2.;
    let (old, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &two, r)).expect("the edges round");
    let (new, _) = edit_fork(&part, |target| {
        golf_ops::fillet_by_general_step(target, &two, r)
    })
    .expect("the edges round through the general step");
    // Each edge loses its section along its length; where the two meet, the part both take is
    // counted once: the integral over the height w past the balls' centres of (r - √(r² - w²))².
    let (area, _) = corner_region();
    let both = r * r * r * (5. / 3. - PI / 2.);
    assert_eq!(new.validate(), Vec::<Issue>::new());
    let found = volume(&new);
    let expected = 1000. - 2. * area * r * r * 10. + both;
    assert!(
        (found - expected).abs() <= VOLUME * expected,
        "{found} {expected}"
    );
    mesh_closed(&new);
    assert_eq!(kinds(&new), kinds(&old));
    same_vertices(&old, &new);
}

/// Asserts that every edge of `part` is within its tolerance, or its faces', of the surface of each
/// face it bounds, at 200 steps along it.
fn edges_on_faces(part: &Part) {
    for (f, face) in part.faces() {
        let surface = face.surface_local().retained();
        for c in face.loops().iter().flatten() {
            let e = c.edge_key();
            let tolerance = part
                .edge_record(e)
                .expect("the edge")
                .tolerance()
                .max(face.tolerance());
            let gap = furthest(part, &[e], &surface);
            assert!(gap <= tolerance, "{f:?} {e:?}: {gap} beyond {tolerance}");
        }
    }
}

/// `part` with `two` rounded by `r` through `round`, checked: it validates and meshes closed,
/// its edges are on their faces, and it loses at least what either edge rounded alone loses and
/// less than both together, the part both take being counted once.
fn rounded_corner(
    part: &Part,
    two: &[EdgeKey],
    r: f64,
    round: impl Fn(&mut Part, &[EdgeKey], f64) -> Result<golf_core::part::OperationRecord, OpError>,
) -> Part {
    let (rounded, _) = edit_fork(part, |target| round(target, two, r)).expect("the edges round");
    assert_eq!(rounded.validate(), Vec::<Issue>::new());
    mesh_closed(&rounded);
    edges_on_faces(&rounded);
    let alone = two
        .iter()
        .map(|&e| {
            let (one, _) =
                edit_fork(part, |target| round(target, &[e], r)).expect("the edge rounds alone");
            volume(part) - volume(&one)
        })
        .collect::<Vec<_>>();
    let removed = volume(part) - volume(&rounded);
    assert!(
        alone[0].max(alone[1]) < removed && removed < alone[0] + alone[1],
        "{removed} {alone:?}"
    );
    rounded
}

#[test]
fn two_rounds_at_a_corner_of_a_groove_reaching_its_end_apart_meet_and_one_runs_on() {
    // The ball on the top and the groove reaches the groove's end at another point than the ball
    // on the top and the end face, so one round runs on past where they cross to the end.
    let part = grooved();
    let corner = Point3::new(0., 2., 10.);
    let two = edges(&part, |a, b| {
        let at = (a - corner).length() <= PICK || (b - corner).length() <= PICK;
        at && (a.z - 10.).abs() <= PICK && (b.z - 10.).abs() <= PICK && (a.y - b.y).abs() < 5.
    });
    assert_eq!(two.len(), 2);
    let round = rounded_corner(&part, &two, 0.5, golf_ops::fillet);
    // The ball on the top, the end face and the groove: 0.5 below the top, 0.5 in from the end,
    // and 3.5 from the groove's axis; the rounds are tangent where it touches the top.
    let (r, y) = (0.5, 5. - 12_f64.sqrt());
    has_vertex(&round, Point3::new(r, y, 10.));
    // The groove's end is cut back to where one round reaches it: the ball on the top and the
    // groove, or the ball on the top and the end face.
    let groove = Point3::new(0., 5., 10.);
    let on_groove = groove + (Point3::new(0., y, 10. - r) - groove) * (3. / 3.5);
    let on_end = Point3::new(0., 5. - (9. - r * r).sqrt(), 10. - r);
    let near = |p: Point3| {
        round
            .vertices()
            .any(|(_, rec)| (rec.point_local() - p).length() <= tolerance_of(&round))
    };
    assert!(near(on_groove) != near(on_end), "{on_groove:?} {on_end:?}");
}

/// The largest tolerance of `part`'s faces and edges.
fn tolerance_of(part: &Part) -> f64 {
    part.faces()
        .map(|(_, rec)| rec.tolerance())
        .chain(part.edges().map(|(_, rec)| rec.tolerance()))
        .fold(golf_core::part::BASE_TOLERANCE, f64::max)
}

/// Asserts that `part` has a vertex within its tolerance of `p`.
fn has_vertex(part: &Part, p: Point3) {
    let tolerance = tolerance_of(part);
    assert!(
        part.vertices()
            .any(|(_, rec)| (rec.point_local() - p).length() <= tolerance),
        "no vertex at {p:?}"
    );
}

/// A 10 box less what is above the plane through (0, 10, 10) that falls 1 along y for 5 toward
/// y = 0.
fn sloping_box() -> Part {
    let mut part = golf_ops::cuboid(10., 10., 10.).expect("the box is valid").0;
    let turn = Rotation3::from_rotation_x((0.2_f64).atan());
    let at = Isometry3::from_parts(Vector3::new(0., 10., 10.), turn)
        * Isometry3::from_translation(Vector3::new(-20., -40., 0.));
    let block = common::placed(&golf_ops::cuboid(60., 60., 20.).expect("a box").0, &at);
    golf_ops::boolean(&mut part, &block, BooleanOp::Cut).expect("the slope is cut");
    part
}

#[test]
fn two_rounds_at_a_corner_of_a_sloping_box_reaching_its_edge_apart_meet_and_one_runs_on() {
    let part = sloping_box();
    let corner = Point3::new(10., 10., 10.);
    let two = edges(&part, |a, b| {
        let at = (a - corner).length() <= PICK || (b - corner).length() <= PICK;
        at && a.z > 5. && b.z > 5.
    });
    assert_eq!(two.len(), 2);
    rounded_corner(&part, &two, 1., golf_ops::fillet_by_general_step);
}

/// A 10 × 10 × 20 box less what is outside the ball of radius 15 about (10, 10, 0): its top is
/// part of the ball, and its upright edge at (10, 10) runs through the ball's centre.
fn domed_box() -> Part {
    let mut part = golf_ops::cuboid(10., 10., 20.).expect("the box is valid").0;
    let ball = common::placed(
        &golf_ops::sphere(15.).expect("a ball").0,
        &Isometry3::from_translation(Vector3::new(10., 10., 0.)),
    );
    golf_ops::boolean(&mut part, &ball, BooleanOp::Common).expect("the dome is cut");
    part
}

#[test]
fn two_rounds_at_a_corner_of_a_dome_meet_along_the_curve_where_they_cross() {
    // The dome is the same each side of the plane through the upright edge between the two
    // sides, so both rounds reach that edge at one point.
    let part = domed_box();
    let corner = Point3::new(10., 10., 15.);
    let two = edges(&part, |a, b| {
        let at = (a - corner).length() <= PICK || (b - corner).length() <= PICK;
        at && (a.z > 4. && b.z > 4.) && (a.x - b.x).abs().max((a.y - b.y).abs()) > 1.
    });
    assert_eq!(two.len(), 2);
    let round = rounded_corner(&part, &two, 1., golf_ops::fillet);
    // The ball touching the dome and both sides is 14 from the dome's centre, at (9, 9, √194);
    // the rounds are tangent at its foot on the dome, and reach the upright edge at √195, where
    // the ball on the dome and either side touches it.
    let (dome, ball) = (
        Point3::new(10., 10., 0.),
        Point3::new(9., 9., 194_f64.sqrt()),
    );
    has_vertex(&round, dome + (ball - dome) * (15. / 14.));
    has_vertex(&round, Point3::new(10., 10., 195_f64.sqrt()));
}

#[test]
fn two_convex_rounds_at_an_inside_corner_meet_where_they_cross() {
    // The upright edge between the rounds' side faces is concave.
    let mut part = golf_ops::cuboid(10., 10., 10.).expect("the box is valid").0;
    let notch = common::placed(
        &golf_ops::cuboid(6., 6., 12.).expect("a box").0,
        &Isometry3::from_translation(Vector3::new(4., 4., -1.)),
    );
    golf_ops::boolean(&mut part, &notch, BooleanOp::Cut).expect("the notch is cut");
    let corner = Point3::new(4., 4., 10.);
    let two = edges(&part, |a, b| {
        let at = (a - corner).length() <= PICK || (b - corner).length() <= PICK;
        at && (a.z - 10.).abs() <= PICK && (b.z - 10.).abs() <= PICK
    });
    assert_eq!(two.len(), 2);
    let (round, _) = edit_fork(&part, |target| {
        golf_ops::fillet_by_general_step(target, &two, 1.)
    })
    .expect("the edges round");
    assert_eq!(round.validate(), Vec::<Issue>::new());
    mesh_closed(&round);
    edges_on_faces(&round);
    // Both rounds reach the upright edge 1 below the top.
    has_vertex(&round, Point3::new(4., 4., 9.));
    // Each loses its section over its length of 6, and each takes the half of the unit square at
    // the corner nearer its edge: at s from the corner's inside, (1 - s) across times the height
    // 1 - √(1 - s²) its section loses, which integrates to 5/6 - π/4.
    let (area, _) = corner_region();
    let expected = 640. - 2. * area * 6. - 2. * (5. / 6. - PI / 4.);
    let found = volume(&round);
    assert!(
        (found - expected).abs() <= VOLUME * expected,
        "{found} {expected}"
    );
}

#[test]
fn a_groove_end_on_a_plane_just_off_its_axis_is_cut_as_traced() {
    // The groove's axis is just below the top and leans just off it, within the tolerance: the
    // round's end is not taken as the circle about the axis, but traced and bounded, or refused.
    let tolerance = golf_core::part::BASE_TOLERANCE;
    let mut part = golf_ops::cuboid(10., 10., 10.).expect("the box is valid").0;
    let at = Isometry3::from_parts(
        Vector3::new(-1., 5., 10. - 0.9 * tolerance),
        Rotation3::from_rotation_y(PI / 2. + 0.9 * tolerance / 3.5),
    );
    let pin = common::placed(&golf_ops::cylinder(3., 12.).expect("a cylinder").0, &at);
    golf_ops::boolean(&mut part, &pin, BooleanOp::Cut).expect("the groove is cut");
    let arc = edges(&part, |a, b| {
        a.x.abs() <= PICK && b.x.abs() <= PICK && (a.y - b.y).abs() > 5. && a.z > 9.
    });
    assert_eq!(arc.len(), 1);
    match edit_fork(&part, |target| {
        golf_ops::fillet_by_general_step(target, &arc, 0.5)
    }) {
        Ok((round, _)) => {
            assert_eq!(round.validate(), Vec::<Issue>::new());
            edges_on_faces(&round);
        }
        Err(error) => assert_eq!(
            error,
            OpError::Unsupported("a fillet whose end cannot be bounded within the tolerance")
        ),
    }
}

#[test]
fn a_groove_end_through_the_general_step_is_as_through_the_chains_step() {
    // The round turned about the groove's axis is cut by the top, a plane through that axis, along
    // its circle there.
    let part = grooved();
    let arc = edges(&part, |a, b| {
        a.x.abs() <= PICK && b.x.abs() <= PICK && (a.y - b.y).abs() > 5. && a.z == 10.
    });
    assert_eq!(arc.len(), 1);
    let (old, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &arc, 0.5)).expect("the arc rounds");
    let (new, _) = edit_fork(&part, |target| {
        golf_ops::fillet_by_general_step(target, &arc, 0.5)
    })
    .expect("the arc rounds through the general step");
    assert_eq!(new.validate(), Vec::<Issue>::new());
    mesh_closed(&new);
    assert_eq!(kinds(&new), kinds(&old));
    same_vertices(&old, &new);
    let (v_old, v_new) = (volume(&old), volume(&new));
    assert!((v_old - v_new).abs() <= VOLUME * v_old, "{v_old} {v_new}");
}

/// The face of `part` whose point inside `keep` accepts.
fn face_where(part: &Part, keep: impl Fn(Point3) -> bool) -> golf_core::part::FaceKey {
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

/// `chamfer_offsets` of `edges` of `part` by `distances` from `reference`.
fn chamfered(
    part: &Part,
    edges: &[EdgeKey],
    distances: [f64; 2],
    reference: Option<golf_core::part::FaceKey>,
) -> Result<Part, OpError> {
    edit_fork(part, |target| {
        golf_ops::chamfer_offsets(target, edges, distances, reference)
    })
    .map(|(part, _)| part)
}

/// [`chamfered`] through `chamfer_offsets_by_general_step`.
fn chamfered_by_general_step(
    part: &Part,
    edges: &[EdgeKey],
    distances: [f64; 2],
    reference: Option<golf_core::part::FaceKey>,
) -> Result<Part, OpError> {
    edit_fork(part, |target| {
        golf_ops::chamfer_offsets_by_general_step(target, edges, distances, reference)
    })
    .map(|(part, _)| part)
}

#[test]
fn a_box_edge_chamfered_through_the_general_step_is_as_through_the_planes_step() {
    let part = golf_ops::cuboid(10., 10., 10.).expect("the box is valid").0;
    let edge = edges(&part, |a, b| {
        a.x == 0. && b.x == 0. && a.y == 0. && b.y == 0.
    });
    assert_eq!(edge.len(), 1);
    let side = face_where(&part, |p| p.x == 0.);
    // The offsets from square faces are the setbacks along the other face: a triangle of legs 1
    // and 3 comes off along the edge's length.
    for (distances, reference, removed) in [([2., 2.], None, 2.), ([1., 3.], Some(side), 1.5)] {
        let old = chamfered(&part, &edge, distances, reference).expect("the edge bevels");
        let new = chamfered_by_general_step(&part, &edge, distances, reference)
            .expect("the edge bevels through the general step");
        check(&new, 1000. - 10. * removed, 7, 15);
        assert_eq!(kinds(&new), kinds(&old));
        same_vertices(&old, &new);
    }
}

/// The volume a chamfer of distance `d` takes off the edge of a 10 box where its face at height
/// 10 meets a groove of radius 3 about the line 10 up through its middle, per unit length: the
/// triangle between the edge and the chamfer's feet, less the circle's segment between the edge
/// and the foot on the groove.
fn groove_chamfer_area(d: f64) -> f64 {
    // About the groove's axis, the edge at (3, 0), the ball's centre d below the top and 3 + d
    // from the axis.
    let centre = Point2::new((9. + 6. * d).sqrt(), -d);
    let (top, edge, wall) = (
        Point2::new(centre.x, 0.),
        Point2::new(3., 0.),
        centre * (3. / (3. + d)),
    );
    let triangle = (edge - top).perp_dot(wall - top).abs() / 2.;
    let phi = d.atan2(centre.x);
    triangle - 4.5 * (phi - phi.sin())
}

#[test]
fn chamfering_a_line_between_a_plane_and_a_cylinder_lays_a_plane_along_it() {
    let part = grooved();
    let lip = edges(&part, |a, b| {
        let on = |p: Point3| (p.y - 8.).abs() <= PICK && (p.z - 10.).abs() <= PICK;
        on(a) && on(b)
    });
    assert_eq!(lip.len(), 1);
    let d = 1.;
    let bevel = chamfered(&part, &lip, [d; 2], None).expect("the lip bevels");
    let groove = 1000. - 10. * 4.5 * PI;
    check(&bevel, groove - 10. * groove_chamfer_area(d), 9, 21);
    assert_eq!(
        kinds(&bevel),
        [
            "cylinder", "plane", "plane", "plane", "plane", "plane", "plane", "plane", "plane"
        ]
    );
}

#[test]
fn chamfering_a_box_edge_beside_a_flat_patch_takes_off_its_triangle() {
    let part = box_with_a_patch_top();
    let edge = edges(&part, |a, b| {
        a.z == 10. && b.z == 10. && a.y == 0. && b.y == 0.
    });
    assert_eq!(edge.len(), 1);
    let top = face_where(&part, |p| p.z == 10.);
    let bevel = chamfered(&part, &edge, [1., 3.], Some(top)).expect("the edge bevels");
    check(&bevel, 1000. - 10. * 1.5, 7, 15);
}

#[test]
fn a_hole_rim_chamfered_through_the_general_step_is_as_through_the_circles_step() {
    let part = plate_with_hole();
    let rim = edges(&part, |a, b| a == b && a.z == 10.);
    assert_eq!(rim.len(), 1);
    let d = 1.5;
    let old = chamfered(&part, &rim, [d; 2], None).expect("the rim bevels");
    let new = chamfered_by_general_step(&part, &rim, [d; 2], None)
        .expect("the rim bevels through the general step");
    // The triangle of legs d turned about the hole's axis, its centroid d / 3 outside the hole
    // (Pappus).
    let removed = 2. * PI * (6. + d / 3.) * d * d / 2.;
    check(&new, 12000. - 360. * PI - removed, 8, 15);
    assert_eq!(kinds(&new), kinds(&old));
    assert!(kinds(&new).contains(&"cone"), "{:?}", kinds(&new));
    same_vertices(&old, &new);
}

/// The volume of a cylinder of radius 5 and height 10 with its top rim chamfered by `d`: the
/// triangle of legs d turned about the axis, its centroid d / 3 inside the rim (Pappus).
fn cylinder_chamfered(d: f64) -> f64 {
    250. * PI - 2. * PI * (5. - d / 3.) * d * d / 2.
}

#[test]
fn chamfering_a_cylinders_rim_beside_a_flat_patch_is_the_circles_cone_within_its_tolerance() {
    let cylinder = golf_ops::cylinder(5., 10.).expect("a cylinder").0;
    let part = with_a_patch_top(cylinder, 10., [-6., 6.]);
    let rim = edges(&part, |a, b| a == b && a.z == 10.);
    assert_eq!(rim.len(), 1);
    let d = 1.;
    let bevel = chamfered(&part, &rim, [d; 2], None).expect("the patch's rim bevels");
    assert_eq!(bevel.validate(), Vec::<Issue>::new());
    mesh_closed(&bevel);
    edges_on_faces(&bevel);
    // The strip is within its faces' tolerance of the cone: its area times that bounds the change
    // of volume.
    let area = 2. * PI * (5. - d / 2.) * d * 2_f64.sqrt();
    let found = volume(&bevel);
    let expected = cylinder_chamfered(d);
    assert!(
        (found - expected).abs() <= area * tolerance_of(&bevel) + VOLUME * expected,
        "{found} {expected}"
    );
    assert_eq!(
        chamfered(&part, &rim, [6.; 2], None).err(),
        Some(OpError::Invalid(
            "a chamfer too large for a face's curvature"
        ))
    );
}

#[test]
fn a_chain_of_lines_and_an_arc_chamfered_through_the_general_step_is_as_through_the_chains_step() {
    let part = d_shape();
    let chain = d_chain(&part, 10.);
    let top = face_where(&part, |p| p.z == 10.);
    // From the top 1 and from the sides 2: the sides' offset is the setback along the top, so a
    // triangle of legs 2 along the top and 1 down the sides comes off, its centroid 2 / 3 in from
    // the half circle's radius of 5.
    let old = chamfered(&part, &chain, [1., 2.], Some(top)).expect("the chain bevels");
    let new = chamfered_by_general_step(&part, &chain, [1., 2.], Some(top))
        .expect("the chain bevels through the general step");
    let removed = 40. + PI * (5. - 2. / 3.);
    let expected = 2000. + 125. * PI - removed;
    for bevel in [&old, &new] {
        assert_eq!(bevel.validate(), Vec::<Issue>::new());
        let found = volume(bevel);
        assert!(
            (found - expected).abs() <= VOLUME * expected,
            "{found} {expected}"
        );
        mesh_closed(bevel);
    }
    assert_eq!(kinds(&new), kinds(&old));
    same_vertices(&old, &new);
}

#[test]
fn a_closed_chain_round_a_rounded_box_top_that_is_a_patch_chamfers_through_chamfer_offsets() {
    let part = with_a_patch_top(rounded_box(), 10., [-1., 21.]);
    let top = edges(&part, |a, b| {
        (a.z - 10.).abs() <= PICK && (b.z - 10.).abs() <= PICK
    });
    assert_eq!(top.len(), 8);
    let d = 1.;
    let bevel = chamfered(&part, &top, [d; 2], None).expect("the top bevels");
    let (area, _) = corner_region();
    let base = 2000. - 4. * area * 9. * 10.;
    // Four straight sides of 14 and 4, and four quarter circles of radius 3 making a whole turn,
    // the triangle's centroid d / 3 inside them.
    let removed = d * d / 2. * 36. + d * d / 2. * 2. * PI * (3. - d / 3.);
    check(&bevel, base - removed, 18, 40);
}

#[test]
fn a_box_corner_beside_a_flat_patch_chamfers_with_the_plane_through_the_feet() {
    let plain = golf_ops::cuboid(10., 10., 10.).expect("the box is valid").0;
    let patched = box_with_a_patch_top();
    let d = 2.;
    // The three edges' triangles of legs d, less the parts two or three of them share, and the
    // tetrahedron between them that the plane through the feet of the corner's ball takes off.
    let removed = 15. * d * d - 2. * d * d * d / 3.;
    let corner = Point3::new(10., 10., 10.);
    let old = chamfered(&plain, &at_corner(&plain, corner), [d; 2], None)
        .expect("the plain corner bevels");
    let new = chamfered(&patched, &at_corner(&patched, corner), [d; 2], None)
        .expect("the patch's corner bevels");
    check(&old, 1000. - removed, 10, 21);
    check(&new, 1000. - removed, 10, 21);
    same_vertices(&old, &new);
}

#[test]
fn two_chamfers_at_a_box_corner_beside_a_flat_patch_meet_as_beside_the_plane() {
    let plain = golf_ops::cuboid(10., 10., 10.).expect("the box is valid").0;
    let patched = box_with_a_patch_top();
    let two = |part: &Part| {
        edges(part, |a, b| {
            let top = a.z == 10. && b.z == 10.;
            top && ((a.x == 10. && b.x == 10.) || (a.y == 10. && b.y == 10.))
        })
    };
    let d = 2.;
    // Each edge's triangle along its length, the part both take counted once.
    let expected = 1000. - 10. * d * d + d * d * d / 3.;
    let old = chamfered(&plain, &two(&plain), [d; 2], None).expect("the plain edges bevel");
    let new = chamfered(&patched, &two(&patched), [d; 2], None).expect("the patch's edges bevel");
    for bevel in [&old, &new] {
        assert_eq!(bevel.validate(), Vec::<Issue>::new());
        let found = volume(bevel);
        assert!(
            (found - expected).abs() <= VOLUME * expected,
            "{found} {expected}"
        );
        mesh_closed(bevel);
    }
    same_vertices(&old, &new);
}

#[test]
fn two_chamfers_at_a_corner_of_a_dome_meet_along_the_line_where_they_cross() {
    let part = domed_box();
    let corner = Point3::new(10., 10., 15.);
    let two = edges(&part, |a, b| {
        let at = (a - corner).length() <= PICK || (b - corner).length() <= PICK;
        at && (a.z > 4. && b.z > 4.) && (a.x - b.x).abs().max((a.y - b.y).abs()) > 1.
    });
    assert_eq!(two.len(), 2);
    let bevel = rounded_corner(&part, &two, 1., |target, edges, d| {
        golf_ops::chamfer_offsets(target, edges, [d; 2], None)
    });
    // The ball 1 from the dome and both sides is 14 from the dome's centre, at (9, 9, √194); the
    // chamfers meet at its foot on the dome, and reach the upright edge at √195.
    let (dome, ball) = (
        Point3::new(10., 10., 0.),
        Point3::new(9., 9., 194_f64.sqrt()),
    );
    has_vertex(&bevel, dome + (ball - dome) * (15. / 14.));
    has_vertex(&bevel, Point3::new(10., 10., 195_f64.sqrt()));
}

#[test]
fn a_rim_whose_vertex_has_a_seam_on_it_chamfers_and_the_seam_runs_to_the_chamfer() {
    let part = seamed_cylinder();
    let top = edges(&part, |a, b| a == b && a.z > 2.);
    assert_eq!(top.len(), 1);
    let d = 1.;
    let bevel = chamfered(&part, &top, [d; 2], None).expect("the rim bevels");
    let radius = 7.9375;
    let expected = PI * radius * radius * 4. - 2. * PI * (radius - d / 3.) * d * d / 2.;
    check(&bevel, expected, 4, 4);
    has_vertex(&bevel, Point3::new(-radius, 0., 3.));
    assert!(kinds(&bevel).contains(&"cone"), "{:?}", kinds(&bevel));
}

#[test]
fn an_inner_edge_chamfered_through_the_general_step_is_as_through_the_planes_step() {
    let mut part = golf_ops::cuboid(10., 10., 10.).expect("the box is valid").0;
    let notch = common::placed(
        &golf_ops::cuboid(6., 6., 12.).expect("a box").0,
        &Isometry3::from_translation(Vector3::new(4., 4., -1.)),
    );
    golf_ops::boolean(&mut part, &notch, BooleanOp::Cut).expect("the notch is cut");
    let inner = edges(&part, |a, b| {
        a.x == 4. && b.x == 4. && a.y == 4. && b.y == 4.
    });
    assert_eq!(inner.len(), 1);
    let old = chamfered(&part, &inner, [2.; 2], None).expect("the edge bevels");
    let new = chamfered_by_general_step(&part, &inner, [2.; 2], None)
        .expect("the edge bevels through the general step");
    // A concave edge gains the triangle of legs 2 along its length.
    check(&new, 1000. - 360. + 10. * 2., 9, 21);
    assert_eq!(kinds(&new), kinds(&old));
    same_vertices(&old, &new);
}

#[test]
fn a_chamfer_ending_on_a_dome_is_cut_where_it_crosses_the_dome() {
    let part = domed_box();
    let upright = edges(&part, |a, b| {
        a.x == 10. && b.x == 10. && (a.y - 10.).abs() <= PICK && (b.y - 10.).abs() <= PICK
    });
    assert_eq!(upright.len(), 1);
    let d = 1.;
    let bevel = chamfered(&part, &upright, [d; 2], None).expect("the upright edge bevels");
    assert_eq!(bevel.validate(), Vec::<Issue>::new());
    mesh_closed(&bevel);
    edges_on_faces(&bevel);
    // The chamfer's feet, d back along each side, reach the dome of radius 15 about (10, 10, 0)
    // at the height √(15² - d²); the plane end at the bottom is a line between them, the dome
    // end the chamfer's crossing with the dome, traced.
    let top = (225. - d * d).sqrt();
    has_vertex(&bevel, Point3::new(10., 10. - d, top));
    has_vertex(&bevel, Point3::new(10. - d, 10., top));
    let tolerance = tolerance_of(&bevel);
    let across = edges(&bevel, |a, b| {
        (a.z - top).abs() <= tolerance && (b.z - top).abs() <= tolerance && a != b
    });
    let lines = across
        .iter()
        .filter(|&&e| {
            let rec = bevel.edge_record(e).expect("the edge");
            matches!(
                rec.curve_local().as_free(),
                Some((c, _)) if matches!(c.as_ref(), golf_core::geometry::Curve::Line(_))
            )
        })
        .count();
    assert_eq!((across.len(), lines), (1, 0));
}

#[test]
fn a_corner_of_a_groove_and_two_planes_chamfers_with_the_plane_through_the_feet() {
    let part = grooved();
    let corner = at_corner(&part, Point3::new(0., 2., 10.));
    assert_eq!(corner.len(), 3);
    let d = 0.5;
    let bevel = chamfered(&part, &corner, [d; 2], None).expect("the corner bevels");
    assert_eq!(bevel.validate(), Vec::<Issue>::new());
    mesh_closed(&bevel);
    edges_on_faces(&bevel);
    assert!(volume(&bevel) < volume(&part));
    // The ball d from the top, the end face and the groove of radius 3 about the line through
    // (0, 5, 10) along x: its feet are the corner's.
    let centre = Point3::new(d, 5. - ((3. + d) * (3. + d) - d * d).sqrt(), 10. - d);
    let axis = Point3::new(d, 5., 10.);
    has_vertex(&bevel, Point3::new(d, centre.y, 10.));
    has_vertex(&bevel, Point3::new(0., centre.y, 10. - d));
    has_vertex(&bevel, axis + (centre - axis) * (3. / (3. + d)));
}

#[test]
fn an_aslant_rim_chamfered_through_the_general_step_is_as_through_the_rims_step() {
    let part = cut_cylinder();
    let n = Vector3::new(-1., 0., 2.).normalize();
    let rim = edges(&part, |a, b| a == b && (a.dot(n) - 20.).abs() <= PICK);
    assert_eq!(rim.len(), 1);
    let old = chamfered(&part, &rim, [1.; 2], None).expect("the rim bevels");
    let new = chamfered_by_general_step(&part, &rim, [1.; 2], None)
        .expect("the rim bevels through the general step");
    assert_eq!(new.validate(), Vec::<Issue>::new());
    mesh_closed(&new);
    edges_on_faces(&new);
    // Both are within their faces' tolerances of the true chamfer: the band's area times those
    // bounds the difference of volume.
    let area = 2. * PI * 5. * 2. * 2_f64.sqrt();
    let (v_old, v_new) = (volume(&old), volume(&new));
    let tolerance = tolerance_of(&old) + tolerance_of(&new);
    assert!(
        (v_old - v_new).abs() <= area * tolerance + VOLUME * v_old,
        "{v_old} {v_new}"
    );
}

/// `part` with edge `edge` and its two vertices given the tolerance `tolerance`.
fn with_loose_edge(part: Part, edge: EdgeKey, tolerance: f64) -> Part {
    let ends = part.edge_record(edge).expect("the edge").ends();
    let mut operation = golf_core::part::Operation::new(part).expect("the part is current");
    let mut edit = operation.batch().expect("the operation is editable");
    let reason = golf_core::part::Reason::Gap;
    let reference = edit.edge(edge).expect("the edge");
    edit.raise_edge_tolerance(reference, tolerance, reason)
        .expect("the edge is in the part");
    for v in ends {
        let reference = edit.vertex(v).expect("the vertex");
        edit.raise_vertex_tolerance(reference, tolerance, reason)
            .expect("the vertex is in the part");
    }
    edit.materialize()
        .expect("the batch keeps the part's structure");
    operation.commit().expect("the edit is accepted").0
}

#[test]
fn rounds_ending_near_each_other_beside_one_loose_edge_keep_their_own_vertices() {
    // A wall 3 thick whose two top edges round by 1: on the end face y = 0 the rounds' contacts
    // with the top end 1 apart, on that face's top edge, whose tolerance is a fifth of that.
    let (wall, _) = golf_ops::cuboid(3., 10., 6.).expect("a box");
    let end_top = edges(&wall, |a, b| {
        a.y == 0. && b.y == 0. && a.z == 6. && b.z == 6.
    });
    assert_eq!(end_top.len(), 1);
    let part = with_loose_edge(wall, end_top[0], 0.2);
    let tops = edges(&part, |a, b| a.z == 6. && b.z == 6. && a.x == b.x);
    assert_eq!(tops.len(), 2);
    let r = 1.;
    let (round, _) = edit_fork(&part, |target| {
        golf_ops::fillet_by_general_step(target, &tops, r)
    })
    .expect("the edges round");
    // Each round takes off its section along the wall's length.
    let (area, _) = corner_region();
    check(&round, 3. * 10. * 6. - 2. * area * r * r * 10., 8, 18);
    for x in [1., 2.] {
        has_vertex(&round, Point3::new(x, 0., 6.));
        has_vertex(&round, Point3::new(x, 10., 6.));
    }
}

/// A slab 5 thick under z = 0 on the L of x from 0 to 20 and y from 5 to 25, with the strip from
/// y = 0 to 5 and x from 0 to `front`, and on it a block from (0, 5, 0) to (10, 25, 10).
fn block_on_slab(front: f64) -> Part {
    let mut sketch = golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY);
    sketch.polygon(&[
        Point2::new(0., 0.),
        Point2::new(front, 0.),
        Point2::new(front, 5.),
        Point2::new(20., 5.),
        Point2::new(20., 25.),
        Point2::new(0., 25.),
    ]);
    let region = golf_sketch::regions(&golf_sketch::wires(&sketch, 1e-9).expect("valid curves"))
        .pop()
        .expect("the sides bound a region");
    let down = Isometry3::from_translation(Vector3::new(0., 0., -5.));
    let mut slab = golf_ops::extrude(&region, &down, 5.)
        .expect("it extrudes")
        .0;
    let (block, _) = golf_ops::cuboid(10., 20., 10.).expect("a box");
    let block = common::placed(
        &block,
        &Isometry3::from_translation(Vector3::new(0., 5., 0.)),
    );
    golf_ops::boolean(&mut slab, &block, BooleanOp::Fuse).expect("the block joins the slab");
    slab
}

#[test]
fn a_concave_round_carrying_an_edge_on_past_another_edge_of_its_face_is_refused() {
    // The concave edge where the block's side x = 10 meets the slab's top ends at (10, 5, 0), where
    // the slab's top turns round the block's front: the round's contact with the top, 1 from the
    // block, crosses the line of the block's front at x = 11, past that edge's end.
    let r = 1.;
    let concave = |part: &Part| {
        edges(part, |a, b| {
            a.x == 10. && b.x == 10. && a.z == 0. && b.z == 0.
        })
    };
    // Where the slab's top runs on to x = 12 along that line, the edge is carried on to x = 11.
    let room = block_on_slab(12.);
    assert_eq!(concave(&room).len(), 1);
    let (round, _) = edit_fork(&room, |target| {
        golf_ops::fillet_by_general_step(target, &concave(&room), r)
    })
    .expect("the edge rounds");
    assert_eq!(round.validate(), Vec::<Issue>::new());
    has_vertex(&round, Point3::new(11., 5., 0.));
    // Where the slab's top turns at x = 10.5, within the radius of the vertex along that line, the
    // carried-on edge runs along the slab's own edge there, and the round is refused.
    let tight = block_on_slab(10.5);
    assert_eq!(concave(&tight).len(), 1);
    assert_eq!(
        edit_fork(&tight, |target| {
            golf_ops::fillet_by_general_step(target, &concave(&tight), r)
        })
        .err(),
        Some(OpError::Unsupported(
            "a blend reaching another feature of the face"
        ))
    );
}

/// A prism 4 high on a closed quadratic B-spline through (0, 0) with control points (10, -8),
/// (20, 0) and (10, 8), one face round its side whose seam, up from the origin, is a crease: its
/// first and last spans leave the origin in different directions.
const CREASED_SEAM: &str = "ISO-10303-21;
HEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;
DATA;
#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=CARTESIAN_POINT('',(0.,0.,4.));
#3=CARTESIAN_POINT('',(10.,-8.,0.));
#4=CARTESIAN_POINT('',(10.,-8.,4.));
#5=CARTESIAN_POINT('',(20.,0.,0.));
#6=CARTESIAN_POINT('',(20.,0.,4.));
#7=CARTESIAN_POINT('',(10.,8.,0.));
#8=CARTESIAN_POINT('',(10.,8.,4.));
#9=DIRECTION('',(0.,0.,1.));
#10=DIRECTION('',(1.,0.,0.));
#11=AXIS2_PLACEMENT_3D('',#1,#9,#10);
#12=AXIS2_PLACEMENT_3D('',#2,#9,#10);
#13=B_SPLINE_SURFACE_WITH_KNOTS('',2,1,((#1,#2),(#3,#4),(#5,#6),(#7,#8),(#1,#2)),.UNSPECIFIED.,.T.,.F.,.F.,(3,1,1,3),(2,2),(0.,1.,2.,3.),(0.,4.),.UNSPECIFIED.);
#14=PLANE('',#11);
#15=PLANE('',#12);
#16=B_SPLINE_CURVE_WITH_KNOTS('',2,(#1,#3,#5,#7,#1),.UNSPECIFIED.,.T.,.F.,(3,1,1,3),(0.,1.,2.,3.),.UNSPECIFIED.);
#17=B_SPLINE_CURVE_WITH_KNOTS('',2,(#2,#4,#6,#8,#2),.UNSPECIFIED.,.T.,.F.,(3,1,1,3),(0.,1.,2.,3.),.UNSPECIFIED.);
#18=VECTOR('',#9,1.);
#19=LINE('',#1,#18);
#20=VERTEX_POINT('',#1);
#21=VERTEX_POINT('',#2);
#30=EDGE_CURVE('',#20,#20,#16,.T.);
#31=EDGE_CURVE('',#21,#21,#17,.T.);
#32=EDGE_CURVE('',#20,#21,#19,.T.);
#40=ORIENTED_EDGE('',*,*,#30,.T.);
#41=ORIENTED_EDGE('',*,*,#32,.T.);
#42=ORIENTED_EDGE('',*,*,#31,.F.);
#43=ORIENTED_EDGE('',*,*,#32,.F.);
#44=ORIENTED_EDGE('',*,*,#30,.F.);
#45=ORIENTED_EDGE('',*,*,#31,.T.);
#50=EDGE_LOOP('',(#40,#41,#42,#43));
#51=FACE_OUTER_BOUND('',#50,.T.);
#52=ADVANCED_FACE('',(#51),#13,.T.);
#53=EDGE_LOOP('',(#44));
#54=FACE_OUTER_BOUND('',#53,.T.);
#55=ADVANCED_FACE('',(#54),#14,.F.);
#56=EDGE_LOOP('',(#45));
#57=FACE_OUTER_BOUND('',#56,.T.);
#58=ADVANCED_FACE('',(#57),#15,.T.);
#60=CLOSED_SHELL('',(#52,#55,#58));
#61=MANIFOLD_SOLID_BREP('',#60);
#62=AXIS2_PLACEMENT_3D('',#1,$,$);
#63=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));
#64=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNIT_ASSIGNED_CONTEXT((#63))REPRESENTATION_CONTEXT('',''));
#65=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#62,#61),#64);
ENDSEC;
END-ISO-10303-21;";

#[test]
fn a_seam_along_which_its_face_meets_itself_at_a_crease_is_refused() {
    let read =
        golf_step_io::read(CREASED_SEAM.as_bytes(), &Default::default()).expect("the file reads");
    let (_, entry) = read.assembly.parts().next().expect("one part");
    let part = entry.fork().expect("an independent part").0;
    let seam = edges(&part, |a, b| a != b);
    assert_eq!(seam.len(), 1);
    assert_eq!(
        edit_fork(&part, |target| golf_ops::fillet(target, &seam, 1.)).err(),
        Some(OpError::Unsupported(
            "a blend of a seam along which its face meets itself at a crease"
        ))
    );
}

/// [`SEAMED_CYLINDER`] with its top split along y = 0 into two faces, and its top rim into two
/// arcs, one on each side, which meet at the seam's top end and at (7.9375, 0, 4).
const SEAMED_CYLINDER_SPLIT_TOP: &str = "ISO-10303-21;
HEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;
DATA;
#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=CARTESIAN_POINT('',(0.,0.,4.));
#3=CARTESIAN_POINT('',(-7.9375,0.,0.));
#4=CARTESIAN_POINT('',(-7.9375,0.,4.));
#5=DIRECTION('',(0.,0.,1.));
#6=DIRECTION('',(1.,0.,0.));
#7=CARTESIAN_POINT('',(7.9375,0.,4.));
#8=AXIS2_PLACEMENT_3D('',#1,#5,#6);
#9=AXIS2_PLACEMENT_3D('',#2,#5,#6);
#10=CYLINDRICAL_SURFACE('',#8,7.9375);
#11=PLANE('',#8);
#12=PLANE('',#9);
#13=CIRCLE('',#8,7.9375);
#14=CIRCLE('',#9,7.9375);
#15=VECTOR('',#5,1.);
#16=LINE('',#3,#15);
#17=VECTOR('',#6,1.);
#18=LINE('',#4,#17);
#20=VERTEX_POINT('',#3);
#21=VERTEX_POINT('',#4);
#22=VERTEX_POINT('',#7);
#30=EDGE_CURVE('',#20,#20,#13,.T.);
#31=EDGE_CURVE('',#22,#21,#14,.T.);
#33=EDGE_CURVE('',#21,#22,#14,.T.);
#32=EDGE_CURVE('',#20,#21,#16,.T.);
#34=EDGE_CURVE('',#21,#22,#18,.T.);
#40=ORIENTED_EDGE('',*,*,#30,.T.);
#41=ORIENTED_EDGE('',*,*,#32,.T.);
#42=ORIENTED_EDGE('',*,*,#31,.F.);
#46=ORIENTED_EDGE('',*,*,#33,.F.);
#43=ORIENTED_EDGE('',*,*,#32,.F.);
#44=ORIENTED_EDGE('',*,*,#30,.F.);
#45=ORIENTED_EDGE('',*,*,#31,.T.);
#47=ORIENTED_EDGE('',*,*,#34,.T.);
#48=ORIENTED_EDGE('',*,*,#33,.T.);
#49=ORIENTED_EDGE('',*,*,#34,.F.);
#50=EDGE_LOOP('',(#40,#41,#42,#46,#43));
#51=FACE_OUTER_BOUND('',#50,.T.);
#52=ADVANCED_FACE('',(#51),#10,.T.);
#53=EDGE_LOOP('',(#44));
#54=FACE_OUTER_BOUND('',#53,.T.);
#55=ADVANCED_FACE('',(#54),#11,.F.);
#56=EDGE_LOOP('',(#45,#47));
#57=FACE_OUTER_BOUND('',#56,.T.);
#58=ADVANCED_FACE('',(#57),#12,.T.);
#66=EDGE_LOOP('',(#48,#49));
#67=FACE_OUTER_BOUND('',#66,.T.);
#68=ADVANCED_FACE('',(#67),#12,.T.);
#60=CLOSED_SHELL('',(#52,#55,#58,#68));
#61=MANIFOLD_SOLID_BREP('',#60);
#62=AXIS2_PLACEMENT_3D('',#1,$,$);
#63=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));
#64=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNIT_ASSIGNED_CONTEXT((#63))REPRESENTATION_CONTEXT('',''));
#65=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#62,#61),#64);
ENDSEC;
END-ISO-10303-21;";

#[test]
fn half_a_rim_ending_where_its_top_runs_on_smoothly_at_the_seam_rounds_as_half_the_rim() {
    let read = golf_step_io::read(SEAMED_CYLINDER_SPLIT_TOP.as_bytes(), &Default::default())
        .expect("the file reads");
    let (_, entry) = read.assembly.parts().next().expect("one part");
    let part = entry.fork().expect("an independent part").0;
    assert_eq!(part.validate(), Vec::<Issue>::new());
    let r = 1.;
    // Each arc rounds alone; its round ends at both ends on the plane y = 0 square to it, so it
    // is half the round of the whole rim.
    for side in [1., -1.] {
        let arc = part
            .edges()
            .filter(|(_, rec)| {
                let (from, to) = rec.range();
                let middle = rec
                    .curve_local()
                    .point(golf_core::geometry::Umm((from.0 + to.0) / 2.));
                middle.z == 4. && middle.y * side > 1.
            })
            .map(|(e, _)| e)
            .collect::<Vec<_>>();
        assert_eq!(arc.len(), 1);
        let (round, _) =
            edit_fork(&part, |target| golf_ops::fillet(target, &arc, r)).expect("the arc rounds");
        assert_eq!(round.validate(), Vec::<Issue>::new());
        mesh_closed(&round);
        let expected = seamed_cylinder_rounded(0.5, r);
        let found = volume(&round);
        let tolerance = tolerance_of(&round);
        assert!(
            (found - expected).abs() <= 2. * PI * 7.9375 * r * tolerance + VOLUME * expected,
            "{found} {expected}"
        );
        has_vertex(&round, Point3::new(-7.9375, 0., 4. - r));
    }
}

#[test]
fn a_concave_edge_and_convex_edges_meeting_it_round_as_before_where_one_is_split() {
    // The top's side y = 5 split in two along its length: both pieces lie between the same two
    // faces, and the second pass takes the one the first pass shortened, on its own curve.
    let part = ell_prism();
    let side = edges(&part, |a, b| {
        a.z == 10. && b.z == 10. && a.y == 5. && b.y == 5.
    });
    assert_eq!(side.len(), 1);
    let part = split(&part, side[0], 0.5);
    let at_corner = |p: Point3| p.x == 5. && p.y == 5.;
    let chosen = edges(&part, |a, b| {
        let top = a.z == 10. && b.z == 10.;
        (at_corner(a) && at_corner(b))
            || (top && (at_corner(a) || at_corner(b)))
            || (top && a.y == 5. && b.y == 5.)
    });
    assert_eq!(chosen.len(), 4);
    let r = 1.;
    let (round, _) =
        edit_fork(&part, |target| golf_ops::fillet(target, &chosen, r)).expect("the edges round");
    let (area, centroid) = corner_region();
    let added = area * r * r * 10.;
    let removed = 2. * area * r * r * (5. - r) + PI / 2. * area * r * r * (r + centroid * r);
    let expected = 750. + added - removed;
    let tolerance = tolerance_of(&round);
    assert_eq!(round.validate(), Vec::<Issue>::new());
    mesh_closed(&round);
    let found = volume(&round);
    assert!(
        (found - expected).abs() <= 2. * 20. * r * tolerance + VOLUME * expected,
        "{found} {expected}"
    );
}

/// The box of [`a_corner_of_convex_and_concave_rounds_through_the_general_step_rounds_the_concave_edge_first`]
/// less its notch: an L prism 10 high whose inner upright edge at (4, 4) is concave.
fn notched_box() -> Part {
    let mut part = golf_ops::cuboid(10., 10., 10.).expect("the box is valid").0;
    let notch = common::placed(
        &golf_ops::cuboid(6., 6., 12.).expect("a box").0,
        &Isometry3::from_translation(Vector3::new(4., 4., -1.)),
    );
    golf_ops::boolean(&mut part, &notch, BooleanOp::Cut).expect("the notch is cut");
    part
}

/// The volume of [`notched_box`] with its inner upright edge and the two top edges from it
/// chamfered by `d`. The concave edge gains the triangle of legs d along its height of 10. The top
/// edges then run on round the concave chamfer's top edge, its walls upright, so at depth `t` the
/// top loses the band within `d - t` of the chain of the three, mitred at its two corners, which
/// turn a quarter of a right angle each away from the band: a band of width w along the chain's
/// length L loses `w L + 2 w² tan(π/8)`.
fn notched_box_chamfered(d: f64) -> f64 {
    let length = 2. * (6. - d) + d * 2_f64.sqrt();
    640. + 10. * d * d / 2. - (length * d * d / 2. + 2. * (PI / 8.).tan() * d * d * d / 3.)
}

#[test]
fn a_corner_of_convex_and_concave_chamfers_bevels_the_concave_edge_first() {
    let plain = notched_box();
    let patched = with_a_patch_top(notched_box(), 10., [-1., 11.]);
    let corner = Point3::new(4., 4., 10.);
    let d = 1.;
    let expected = notched_box_chamfered(d);
    let old = chamfered(&plain, &at_corner(&plain, corner), [d; 2], None)
        .expect("the plain corner bevels");
    let general = chamfered_by_general_step(&plain, &at_corner(&plain, corner), [d; 2], None)
        .expect("the plain corner bevels through the general step");
    let new = chamfered(&patched, &at_corner(&patched, corner), [d; 2], None)
        .expect("the patch's corner bevels");
    for bevel in [&old, &general, &new] {
        check(bevel, expected, 12, 28);
    }
    same_vertices(&old, &general);
    same_vertices(&old, &new);
}

#[test]
fn a_mixed_corner_chamfered_by_two_distances_keeps_its_reference_for_the_convex_edge() {
    let part = notched_box();
    let upright = edges(&part, |a, b| {
        a.x == 4. && b.x == 4. && a.y == 4. && b.y == 4.
    });
    let top = edges(&part, |a, b| {
        a.x == 4. && b.x == 4. && (a.z - 10.).abs() <= PICK && (b.z - 10.).abs() <= PICK
    });
    let wall = face_where(&part, |p| p.x == 4.);
    let bevel = chamfered(&part, &[upright, top].concat(), [1., 2.], Some(wall))
        .expect("the mixed corner bevels with its reference carried forward");
    // The concave bevel adds a triangle of area 1 over height 10. The top removes a
    // band along a chain of length 4 + √5, width 1 - depth/2 over depth 2.
    // Its miter contributes (√5 - 2) width²; its end at y = 4 removes width²/4.
    let expected = 650. - (4. + 5_f64.sqrt()) - 2. / 3. * (5_f64.sqrt() - 2.25);
    check(&bevel, expected, 11, 26);
}

#[test]
fn chamfering_an_edge_of_a_sheet_ends_the_chamfer_where_the_sheet_ends() {
    let part = bottom_and_front();
    let crease = edges(&part, |a, b| {
        a.y == 0. && a.z == 0. && b.y == 0. && b.z == 0.
    });
    assert_eq!(crease.len(), 1);
    let d = 1.;
    let bevel = chamfered(&part, &crease, [d; 2], None).expect("the crease bevels");
    assert_eq!(bevel.validate(), Vec::<Issue>::new());
    assert_eq!((bevel.sheets().count(), bevel.bodies().count()), (1, 0));
    assert_eq!((bevel.faces().count(), bevel.edges().count()), (3, 10));
    // Each square loses a strip of width d along the crease, and a strip d √2 wide joins them.
    let expected = 2. * 10. * (10. - d) + 10. * d * 2_f64.sqrt();
    let found = bevel
        .mass_properties()
        .expect("every face has a domain")
        .area;
    assert!(
        (found - expected).abs() <= VOLUME * expected,
        "{found} {expected}"
    );
}
