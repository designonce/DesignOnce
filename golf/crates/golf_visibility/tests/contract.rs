/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The contract in CONTRACT.md, on parts golf_ops builds.

use core::f64::consts::FRAC_1_SQRT_2;
use core::f64::consts::FRAC_PI_2;
use core::f64::consts::FRAC_PI_4;
use core::f64::consts::PI;

use golf_core::geometry::FaceKey;
use golf_core::geometry::Surface;
use golf_core::mesh::MeshError;
use golf_core::part::Part;
use golf_ops::BooleanOp;
use golf_sketch::Sketch;
use golf_sketch::SketchSurface;
use golf_spaces::Isometry3;
use golf_spaces::MeshTolerance;
use golf_spaces::Point2;
use golf_spaces::Vector3;
use golf_visibility::FaceVisibility;
use golf_visibility::Facing;
use golf_visibility::MeshedBody;
use golf_visibility::Skipped;
use golf_visibility::View;
use golf_visibility::Visibility;
use golf_visibility::VisibilityError;

/// The chord the parts are meshed for.
const CHORD: f64 = 0.01;

/// How far an area found on a mesh of planes may be from its closed form by rounding.
const ROUNDING: f64 = 1e-9;

fn block(x: f64, y: f64, z: f64) -> Part {
    golf_ops::cuboid(x, y, z).expect("a block").0
}

fn cylinder(radius: f64, height: f64) -> Part {
    golf_ops::cylinder(radius, height).expect("a cylinder").0
}

/// `target` less `tool` moved by `(x, y, z)`.
fn cut(target: &mut Part, mut tool: Part, (x, y, z): (f64, f64, f64)) {
    tool.edit(|op| op.move_by(&Isometry3::translation(x, y, z)))
        .expect("the tool moves");
    golf_ops::boolean(target, &tool, BooleanOp::Cut).expect("the cut");
}

/// `target` with `tool` moved by `(x, y, z)` added.
fn fuse(target: &mut Part, mut tool: Part, (x, y, z): (f64, f64, f64)) {
    tool.edit(|op| op.move_by(&Isometry3::translation(x, y, z)))
        .expect("the tool moves");
    golf_ops::boolean(target, &tool, BooleanOp::Fuse).expect("the fuse");
}

/// The plane face with outward normal `normal` whose box holds `point`, on its plane.
fn plane(part: &Part, normal: Vector3, point: Vector3) -> FaceKey {
    part.faces()
        .find(|(key, _)| {
            let face = part.face(*key).expect("a listed face");
            let held = face
                .bounds_local()
                .is_ok_and(|b| b.grown(ROUNDING).distance_squared(&point) == 0.);
            held && face
                .plane_frame_local()
                .ok()
                .flatten()
                .is_some_and(|frame| {
                    frame.z_dir.dot(normal) > 1. - ROUNDING
                        && (point - frame.origin).dot(frame.z_dir).abs() <= ROUNDING
                })
        })
        .expect("the plane face")
        .0
}

fn faces_on(part: &Part, keep: impl Fn(&Surface) -> bool) -> Vec<FaceKey> {
    part.faces()
        .filter(|(_, f)| keep(f.surface_local().geometry))
        .map(|(key, _)| key)
        .collect()
}

/// Each owner of `part` meshed within `tolerance`, the meshes joined.
fn joined(
    part: &Part,
    tolerance: &MeshTolerance,
) -> Result<golf_core::mesh::PartMesh, golf_core::mesh::MeshError> {
    let owners = part.owners().map(|owner| {
        golf_core::mesh::mesh(part, owner, tolerance, golf_core::mesh::UvSource::Pcurve)
    });
    golf_core::mesh::join_owners(owners, tolerance)
}

fn meshed(part: &Part) -> MeshedBody {
    MeshedBody::new(part, &MeshTolerance::new(CHORD, 0.5)).expect("the mesh")
}

fn seen(part: &Part, direction: Vector3) -> Visibility {
    let found = meshed(part).visibility(direction).expect("the visibility");
    assert_eq!(found.skipped, vec![], "no face is skipped");
    found
}

fn total(found: &Visibility, faces: &[FaceKey], measure: impl Fn(&FaceVisibility) -> f64) -> f64 {
    faces.iter().map(|f| measure(&found.faces[f])).sum()
}

#[test]
fn a_block_seen_from_above_shows_all_its_top_and_its_sides_edge_on() {
    let part = block(4., 3., 2.);
    let found = seen(&part, Vector3::Z);
    let top = plane(&part, Vector3::Z, Vector3::new(0., 0., 2.));
    let bottom = plane(&part, -Vector3::Z, Vector3::ZERO);
    assert_eq!(found.faces.len(), 6);
    for (&key, face) in &found.faces {
        let (facing, share) = match key {
            k if k == top => (Facing::Toward, Some(1.)),
            k if k == bottom => (Facing::Away, None),
            _ => (Facing::Across, Some(1.)),
        };
        assert_eq!(face.facing, facing, "{key:?}");
        assert_eq!(face.visible_share(), share, "{key:?}");
        assert_eq!(face.blocked_by, vec![]);
    }
    assert!((found.faces[&top].projected_area - 12.).abs() <= ROUNDING);
}

#[test]
fn the_higher_step_hides_half_the_lower_seen_from_above_its_far_side() {
    let mut part = block(4., 3., 2.);
    cut(&mut part, block(2., 3., 1.), (2., 0., 1.));
    let found = seen(&part, Vector3::new(-1., 0., 1.));
    let [high, low] =
        [(2., 0.), (1., 2.)].map(|(z, x)| plane(&part, Vector3::Z, Vector3::new(x, 0., z)));
    let riser = plane(&part, Vector3::X, Vector3::new(2., 0., 1.5));
    assert_eq!(found.faces[&riser].facing, Facing::Away);
    let low = &found.faces[&low];
    assert_eq!(low.blocked_by, vec![high]);
    let share = low
        .visible_share()
        .expect("the lower step faces the viewer");
    assert!((share - 0.5).abs() <= ROUNDING, "{share}");
    assert_eq!(found.faces[&high].visible_share(), Some(1.));
}

#[test]
fn the_view_s_axes_are_right_handed_from_the_world_axis_least_along_it() {
    let view = View::new(Vector3::new(1., 2., 3.)).expect("a direction");
    let direction = Vector3::new(1., 2., 3.).normalize();
    assert!((view.direction - direction).length() <= ROUNDING);
    // The x axis is the world's x moved square to the direction.
    let x = (Vector3::X - direction * direction.x).normalize();
    assert!((view.x - x).length() <= ROUNDING);
    assert!((view.x.cross(view.y) - view.direction).length() <= ROUNDING);
    let p = Vector3::new(0.5, -1., 2.);
    assert!((view.depth(p + direction) - view.depth(p) - 1.).abs() <= ROUNDING);
    assert!((view.project(p + direction) - view.project(p)).length() <= ROUNDING);
}

#[test]
fn a_zero_direction_and_a_chord_that_is_not_positive_are_errors() {
    let part = block(1., 1., 1.);
    assert!(matches!(
        meshed(&part).visibility(Vector3::ZERO),
        Err(VisibilityError::Direction(_))
    ));
    assert!(matches!(
        meshed(&part).visibility(Vector3::new(f64::NAN, 0., 1.)),
        Err(VisibilityError::Direction(_))
    ));
    assert!(matches!(
        meshed(&part).visibility(Vector3::new(f64::INFINITY, 0., 1.)),
        Err(VisibilityError::Direction(_))
    ));
    for chord in [0., -0.1, f64::INFINITY] {
        assert_eq!(
            MeshedBody::new(&part, &MeshTolerance::new(chord, 0.5)).err(),
            Some(VisibilityError::Chord(chord))
        );
    }
    assert!(matches!(
        MeshedBody::new(&part, &MeshTolerance::new(f64::NAN, 0.5)),
        Err(VisibilityError::Chord(_))
    ));
}

#[test]
fn a_face_the_mesher_cannot_mesh_is_skipped_and_hides_nothing() {
    // The step's mesh with the higher step's triangles taken out and the face listed as failed, as
    // the mesher gives a face it cannot mesh. Whole, the higher step hides half the lower.
    let mut part = block(4., 3., 2.);
    cut(&mut part, block(2., 3., 1.), (2., 0., 1.));
    let [high, low] =
        [(2., 0.), (1., 2.)].map(|(z, x)| plane(&part, Vector3::Z, Vector3::new(x, 0., z)));
    let tolerance = MeshTolerance::new(CHORD, 0.5);
    let mut made = joined(&part, &tolerance).expect("the mesh");
    assert_eq!(made.failed, vec![]);
    made.mesh.triangles.retain(|t| t.face != high);
    let error = MeshError::Stalled { face: high };
    made.failed.push((high, error.clone()));
    let found = MeshedBody::from_mesh(&part, made, &tolerance)
        .expect("the body")
        .visibility(Vector3::new(-1., 0., 1.))
        .expect("the visibility");
    assert_eq!(
        found.skipped,
        vec![Skipped {
            face: high,
            error: VisibilityError::Mesh(error)
        }]
    );
    assert_eq!(found.faces.len(), part.faces().count() - 1);
    assert!(!found.faces.contains_key(&high));
    assert!(found.faces.values().all(|f| !f.blocked_by.contains(&high)));
    let low = &found.faces[&low];
    assert_eq!(low.blocked_by, vec![]);
    assert_eq!(low.visible_share(), Some(1.));
}

#[test]
fn a_cylinder_seen_side_on_faces_partly_toward_the_viewer() {
    let part = cylinder(1., 2.);
    let found = seen(&part, Vector3::X);
    let side = faces_on(&part, |s| matches!(s, Surface::Cylinder(_)));
    assert_eq!(side.len(), 1);
    for key in side {
        assert_eq!(found.faces[&key].facing, Facing::Partly, "{key:?}");
    }
}

#[test]
fn a_t_slot_s_floor_shows_only_under_its_opening() {
    let mut part = block(6., 3., 4.);
    cut(&mut part, block(1., 5., 2.), (2.5, -1., 2.5));
    cut(&mut part, block(4., 5., 2.), (1., -1., 1.));
    let found = seen(&part, Vector3::Z);
    let floor = plane(&part, Vector3::Z, Vector3::new(3., 0., 1.));
    let mut tops = [(1., 4.), (5., 4.)]
        .map(|(x, z)| plane(&part, Vector3::Z, Vector3::new(x, 0., z)))
        .to_vec();
    tops.sort();
    let floor = &found.faces[&floor];
    assert!((floor.projected_area - 12.).abs() <= ROUNDING);
    assert!((floor.visible_area - 3.).abs() <= ROUNDING);
    assert_eq!(floor.blocked_by, tops);
}

#[test]
fn a_t_slot_s_walls_under_its_ledges_are_hidden_and_those_of_its_opening_seen() {
    let mut part = block(6., 3., 4.);
    cut(&mut part, block(1., 5., 2.), (2.5, -1., 2.5));
    cut(&mut part, block(4., 5., 2.), (1., -1., 1.));
    let found = seen(&part, Vector3::Z);
    let opening = &found.faces[&plane(&part, Vector3::X, Vector3::new(2.5, 0., 3.5))];
    assert_eq!(opening.facing, Facing::Across);
    assert_eq!(opening.visible_share(), Some(1.));
    let under = &found.faces[&plane(&part, Vector3::X, Vector3::new(1., 0., 2.))];
    assert_eq!(under.visible_share(), Some(0.));
    let ledge = plane(&part, Vector3::Z, Vector3::new(1., 0., 4.));
    assert_eq!(under.blocked_by, vec![ledge]);
}

#[test]
fn a_hole_s_wall_seen_end_on_is_seen_all_round() {
    let mut part = block(4., 3., 2.);
    cut(&mut part, cylinder(0.5, 4.), (2., 1.5, -1.));
    let found = seen(&part, Vector3::Z);
    let wall = faces_on(&part, |s| matches!(s, Surface::Cylinder(_)));
    for key in &wall {
        let face = &found.faces[key];
        assert_eq!(face.facing, Facing::Across);
        assert_eq!(face.visible_share(), Some(1.), "{key:?}");
    }
    let top = &found.faces[&plane(&part, Vector3::Z, Vector3::new(0., 0., 2.))];
    assert_eq!(top.visible_share(), Some(1.));
}

#[test]
fn a_boss_seen_end_on_has_its_side_across_and_hides_none_of_the_top() {
    let mut part = block(4., 3., 2.);
    fuse(&mut part, cylinder(0.5, 2.), (2., 1.5, 1.));
    let found = seen(&part, Vector3::Z);
    for key in faces_on(&part, |s| matches!(s, Surface::Cylinder(_))) {
        let face = &found.faces[&key];
        assert_eq!(face.facing, Facing::Across);
        assert_eq!(face.visible_share(), Some(1.), "{key:?}");
    }
    let top = &found.faces[&plane(&part, Vector3::Z, Vector3::new(0., 0., 2.))];
    assert_eq!(top.visible_share(), Some(1.));
    assert_eq!(top.blocked_by, vec![]);
}

#[test]
fn a_hole_seen_at_a_slant_shows_its_far_wall_through_its_opening() {
    let mut part = block(4., 3., 2.);
    cut(&mut part, cylinder(0.5, 4.), (2., 1.5, -1.));
    let mesh = meshed(&part);
    let found = mesh
        .visibility(Vector3::new(1., 0., 1.))
        .expect("the visibility");
    let wall = faces_on(&part, |s| matches!(s, Surface::Cylinder(_)));
    let top = plane(&part, Vector3::Z, Vector3::new(0., 0., 2.));
    // The far half of the wall, its diameter swept along the axis, foreshortened, and the opening,
    // an ellipse, of which all shows the far wall. Each is within the margin times its outline of
    // its closed form.
    let projected = total(&found, &wall, |f| f.projected_area);
    let fitted = |outline: f64| mesh.margin() * outline;
    assert!(
        (projected - 2. * FRAC_1_SQRT_2).abs() <= fitted(6.),
        "{projected}"
    );
    let visible = total(&found, &wall, |f| f.visible_area);
    assert!(
        (visible - FRAC_PI_4 * FRAC_1_SQRT_2).abs() <= fitted(PI),
        "{visible}"
    );
    assert!(
        wall.iter()
            .all(|f| found.faces[f].blocked_by.contains(&top))
    );
}

/// A thread: a square 0.6 across its diagonals, one of them along the radius, swept `turns` times
/// round a helix of radius 3 rising 2 a turn about `z`. It reaches from radius 2.7 to 3.3.
fn thread(turns: f64) -> Part {
    use golf_core::geometry::FrameMode;
    use golf_core::geometry::Placed;
    use golf_core::geometry::Sinusoid;
    use golf_core::geometry::SweepFrame;
    use golf_core::geometry::Umm;
    let mut sketch = Sketch::new(SketchSurface::XY);
    let p = Point2::new;
    sketch.polygon(&[p(0.3, 0.), p(0., 0.4), p(-0.3, 0.), p(0., -0.4)]);
    let region =
        golf_sketch::regions(&golf_sketch::wires(&sketch, 1e-9).expect("the wires")).remove(0);
    let path = Sinusoid::helix(3., 2., turns).expect("a helix");
    let length = path.span();
    let frame = std::sync::Arc::new(
        SweepFrame::analytic(
            Placed::new(path.into(), golf_spaces::Rigid::IDENTITY),
            -Vector3::X,
            FrameMode::Frenet,
        )
        .expect("the frame"),
    );
    golf_ops::sweep_framed(&region, frame, [Umm(0.), Umm(length)], &Default::default())
        .expect("the thread")
        .0
}

#[test]
fn a_thread_seen_along_its_axis_shows_only_its_top_turn() {
    let part = thread(4.);
    let mesh = meshed(&part);
    let found = mesh.visibility(Vector3::Z).expect("the visibility");
    assert_eq!(found.skipped, vec![]);
    // Each turn of a flank that faces up covers the same ring as the others, and the top one
    // hides those below it.
    let flanks = faces_on(&part, |s| matches!(s, Surface::Sweep(_)))
        .into_iter()
        .filter(|key| found.faces[key].facing == Facing::Toward)
        .collect::<Vec<_>>();
    assert_eq!(flanks.len(), 2);
    for key in &flanks {
        assert!(found.faces[key].blocked_by.contains(key), "{key:?}");
    }
    // All that is seen is the ring from radius 2.7 to 3.3, once, within the margin times its
    // outline.
    let visible = found.faces.values().map(|f| f.visible_area).sum::<f64>();
    let ring = PI * (3.3 * 3.3 - 2.7 * 2.7);
    assert!(
        (visible - ring).abs() <= mesh.margin() * 2. * PI * 6.,
        "{visible} against {ring}"
    );
}

#[test]
fn an_internal_thread_s_crests_seen_along_its_axis_are_seen_all_round() {
    // A hole of radius 2.85 through a block with two grooves of a thread from radius 2.7 to 3.3,
    // each of nearly a turn, one a pitch above the other, cut into its wall: what is left of the
    // wall is the thread's crest, between the grooves, facing the axis.
    let mut part = block(10., 10., 6.);
    cut(&mut part, cylinder(2.85, 8.), (5., 5., -1.));
    cut(&mut part, thread(0.95), (5., 5., 1.5));
    cut(&mut part, thread(0.95), (5., 5., 3.5));
    let found = seen(&part, Vector3::Z);
    let crests = faces_on(
        &part,
        |s| matches!(s, Surface::Cylinder(c) if (c.radius() - 2.85).abs() <= ROUNDING),
    );
    assert_eq!(crests.len(), 1);
    // Each crest's own flanks, meshed, reach in across its circle by up to the mesh's deviation;
    // it is seen from beyond them.
    for key in crests {
        let face = &found.faces[&key];
        assert_eq!(face.facing, Facing::Across, "{key:?}");
        assert_eq!(face.visible_share(), Some(1.), "{key:?}");
    }
}

#[test]
fn internal_threads_crests_seen_along_x_and_y_are_seen_all_round() {
    // Two holes of radius 2.85, each with two grooves of a thread cut into its wall as in the hole
    // along z: one along x low in the block, one along y high in it. The views along x and y
    // take their axes from other world axes than the view along z does.
    let mut part = block(10., 10., 16.);
    // Each hole's turn from z to its axis, and where its axis enters the block.
    for (turn, axis, entry) in [
        (Vector3::Y * FRAC_PI_2, Vector3::X, Vector3::new(0., 5., 4.)),
        (
            Vector3::X * -FRAC_PI_2,
            Vector3::Y,
            Vector3::new(5., 0., 12.),
        ),
    ] {
        for (mut tool, along) in [
            (cylinder(2.85, 12.), -1.),
            (thread(0.95), 3.5),
            (thread(0.95), 5.5),
        ] {
            let at = entry + axis * along;
            tool.edit(|op| {
                op.move_by(&(Isometry3::translation(at.x, at.y, at.z) * Isometry3::rotation(turn)))
            })
            .expect("the tool moves");
            golf_ops::boolean(&mut part, &tool, BooleanOp::Cut).expect("the cut");
        }
    }
    for direction in [Vector3::X, Vector3::Y] {
        let crests = part
            .faces()
            .filter(|(key, _)| {
                let surface = part
                    .face(*key)
                    .expect("a listed face")
                    .surface()
                    .expect("a placed surface");
                matches!(surface.as_geometry(), Surface::Cylinder(c) if (c.radius() - 2.85).abs() <= ROUNDING)
                    && (surface.isometry.rotation() * Vector3::Z)
                        .cross(direction)
                        .length()
                        <= ROUNDING
            })
            .map(|(key, _)| key)
            .collect::<Vec<_>>();
        let [crest] = crests[..] else {
            panic!("one crest along {direction:?}, found {crests:?}");
        };
        let found = seen(&part, direction);
        let face = &found.faces[&crest];
        assert_eq!(face.facing, Facing::Across, "{crest:?}");
        assert_eq!(face.visible_share(), Some(1.), "{crest:?}");
    }
}

#[test]
fn a_mesh_made_elsewhere_gives_what_meshing_the_part_does() {
    let mut part = block(4., 3., 2.);
    cut(&mut part, cylinder(0.5, 4.), (2., 1.5, -1.));
    let tolerance = MeshTolerance::new(CHORD, 0.5);
    let made = joined(&part, &tolerance).expect("the mesh");
    let direction = Vector3::new(1., 0., 1.);
    let from_mesh = MeshedBody::from_mesh(&part, made, &tolerance)
        .expect("a positive chord")
        .visibility(direction)
        .expect("the visibility");
    let meshed = meshed(&part).visibility(direction).expect("the visibility");
    assert_eq!(from_mesh.faces, meshed.faces);
}

#[test]
fn a_mesh_of_two_owners_one_with_no_bound_takes_the_chord_for_its_deviation() {
    let mut part = block(1., 1., 1.);
    fuse(&mut part, block(1., 1., 1.), (3., 0., 0.));
    let owners = part.owners().collect::<Vec<_>>();
    assert_eq!(owners.len(), 2);
    let tolerance = MeshTolerance::new(CHORD, 0.5);
    let mesh = |owner| {
        golf_core::mesh::mesh(&part, owner, &tolerance, golf_core::mesh::UvSource::Pcurve)
            .expect("the part can be read")
    };
    let first = mesh(owners[0]);
    assert!(
        first.deviation.is_some(),
        "the first block's mesh has a bound"
    );
    // The second owner's mesh as it would be with a face that could not be meshed.
    let mut second = mesh(owners[1]);
    let face = second.mesh.triangles[0].face;
    second.mesh.triangles.retain(|t| t.face != face);
    second.failed = vec![(face, golf_core::mesh::MeshError::Omitted { face })];
    second.deviation = None;
    let made = golf_core::mesh::join_owners([Ok(first), Ok(second)], &tolerance)
        .expect("two blocks are within the point limit");
    let body = MeshedBody::from_mesh(&part, made, &tolerance).expect("a positive chord");
    assert_eq!(body.deviation(), CHORD);
    assert_eq!(
        body.failed(),
        &[(face, golf_core::mesh::MeshError::Omitted { face })]
    );
}

#[test]
fn a_mesh_face_seen_edge_on_is_seen() {
    // A square sheet of two triangles, seen along its plane.
    let points = vec![
        Vector3::new(0., 0., 0.),
        Vector3::new(1., 0., 0.),
        Vector3::new(1., 1., 0.),
        Vector3::new(0., 1., 0.),
    ];
    let facets = golf_facets::FacetBody::new(points, vec![[0, 1, 2], [0, 2, 3]])
        .expect("the indices are in range");
    let part = golf_core::part::from_facets(&facets, 2.).expect("the sheet converts");
    let found = seen(&part, Vector3::X);
    let face = found.faces.values().next().expect("the sheet's face");
    assert_eq!(face.facing, Facing::Across);
    assert_eq!(face.visible_share(), Some(1.));
}
