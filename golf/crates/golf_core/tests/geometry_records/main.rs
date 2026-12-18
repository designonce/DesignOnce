/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The keys and handles, records and queries, parts of the contract in
//! src/geometry/CONTRACT.md, read from a part.

mod common;
mod relations;

use std::sync::Arc;

use common::Build;
use common::cube;
use golf_core::geometry::AccessError;
use golf_core::geometry::BASE_TOLERANCE;
use golf_core::geometry::Edge;
use golf_core::geometry::Entity;
use golf_core::geometry::Face;
use golf_core::geometry::FaceKey;
use golf_core::geometry::Handle;
use golf_core::geometry::Keyed;
use golf_core::geometry::ShellError;
use golf_core::geometry::ShellKey;
use golf_core::geometry::ShellKind;
use golf_core::geometry::SlotMap;
use golf_core::geometry::Vertex;
use golf_core::geometry::VertexQuery;
use golf_spaces::Isometry3;
use golf_spaces::Point3;
use golf_spaces::Vector3;

/// A box of side 3 with a cube of side 1 hollowed out of its middle: the outer shell and the void.
fn hollow_box() -> (Build, ShellKey, ShellKey) {
    let mut build = Build::new();
    let (outer, _) = build.add_cube(Point3::ZERO, 3., ShellKind::Outer);
    let (void, _) = build.add_cube(Point3::splat(1.), 1., ShellKind::Void);
    (build, outer, void)
}

#[test]
fn the_faces_round_a_void_hold_it_and_nothing_holds_the_outer_shell() {
    let (build, outer, void) = hollow_box();
    let nesting = |shell| {
        build
            .part()
            .shell(shell)
            .expect("the part has the shell")
            .nesting(BASE_TOLERANCE)
    };
    assert_eq!(nesting(outer), Ok(ShellKind::Outer));
    assert_eq!(nesting(void), Ok(ShellKind::Void));
}

#[test]
fn the_nesting_of_faces_the_part_does_not_have_is_an_access_error() {
    let (build, _, _) = hollow_box();
    assert_eq!(
        golf_core::geometry::nesting_of_faces(
            build.part().view(),
            &[FaceKey::default()],
            BASE_TOLERANCE
        ),
        Err(ShellError::Access(AccessError::Missing {
            part: build.part().key(),
            entity: Entity::Face(FaceKey::default()),
        }))
    );
}

#[test]
fn a_hollow_box_is_one_solid_of_its_outer_shell_then_its_void() {
    let (build, outer, void) = hollow_box();
    let part = build.part();
    assert_eq!(
        golf_core::geometry::grouped_solids(part.view(), BASE_TOLERANCE),
        Ok(vec![vec![outer, void]])
    );
    for shell in [outer, void] {
        assert_eq!(
            part.shell(shell)
                .expect("the part has the shell")
                .solid(BASE_TOLERANCE),
            Ok(vec![outer, void])
        );
    }
}

#[test]
fn a_void_belongs_to_the_deepest_outer_shell_that_holds_it() {
    // A hollow box with an island in its void, the island hollow too, and a cube apart from both.
    let (mut build, outer, void) = hollow_box();
    let (island, _) = build.add_cube(Point3::splat(1.25), 0.5, ShellKind::Outer);
    let (island_void, _) = build.add_cube(Point3::splat(1.375), 0.25, ShellKind::Void);
    let (apart, _) = build.add_cube(Point3::new(10., 0., 0.), 1., ShellKind::Outer);
    assert_eq!(
        golf_core::geometry::grouped_solids(build.part().view(), BASE_TOLERANCE),
        Ok(vec![
            vec![outer, void],
            vec![island, island_void],
            vec![apart]
        ])
    );
    assert_eq!(
        build
            .part()
            .shell(island_void)
            .expect("the part has the shell")
            .solid(BASE_TOLERANCE),
        Ok(vec![island, island_void])
    );
}

#[test]
fn queries_of_every_record_come_in_the_part_s_key_order_with_its_records() {
    let (mut build, outer, void) = hollow_box();
    let boxed = build.part().faces().map(|(key, _)| key).collect::<Vec<_>>();
    // Two faces in no shell. A face added after one is removed takes its slot, so it comes before
    // the faces added after the removed one.
    let loose = || {
        let (plane, placement) =
            golf_core::geometry::Plane::about(Point3::ZERO, Vector3::Z, Vector3::X)
                .expect("a plane");
        (golf_core::geometry::Surface::Plane(plane), placement)
    };
    let (surface, placement) = loose();
    let early = build.add_face_on(surface, placement, true, &[]);
    let (surface, placement) = loose();
    let later = build.add_face_on(surface, placement, true, &[]);
    build.remove_face(early);
    let (surface, placement) = loose();
    let refilled = build.add_face_on(surface, placement, true, &[]);
    assert_eq!(refilled.index(), early.index());
    assert_ne!(refilled, early);
    let faces = boxed
        .into_iter()
        .chain([refilled, later])
        .collect::<Vec<_>>();
    let part = build.part();
    fn in_key_order<K: Ord>(keys: &[K]) -> bool {
        keys.windows(2).all(|pair| pair[0] < pair[1])
    }
    // Two cubes: 8 vertices and 12 edges each.
    let vertices = golf_core::geometry::VertexQuery::all(part.view())
        .map(|v| v.key())
        .collect::<Vec<_>>();
    assert_eq!(vertices.len(), 16);
    assert!(in_key_order(&vertices));
    let vertices = part.vertices().map(|(key, _)| key).collect::<Vec<_>>();
    assert_eq!(vertices.len(), 16);
    assert!(in_key_order(&vertices));
    let edges = golf_core::geometry::EdgeQuery::all(part.view())
        .map(|v| v.key())
        .collect::<Vec<_>>();
    assert_eq!(edges.len(), 24);
    assert!(in_key_order(&edges));
    let edges = part.edges().map(|(key, _)| key).collect::<Vec<_>>();
    assert_eq!(edges.len(), 24);
    assert!(in_key_order(&edges));
    assert_eq!(
        golf_core::geometry::ShellQuery::all(part.view())
            .map(|v| v.key())
            .collect::<Vec<_>>(),
        vec![outer, void]
    );
    let queries = golf_core::geometry::Query::<Face>::all(part.view())
        .map(|query| (query.key(), std::ptr::from_ref::<Face>(&query)))
        .collect::<Vec<_>>();
    assert_eq!(
        queries.iter().map(|&(key, _)| key).collect::<Vec<_>>(),
        faces
    );
    for (key, record) in queries {
        let canonical = part.face_record(key).expect("the part has the face");
        assert!(std::ptr::eq(record, canonical));
    }
}

#[test]
fn a_handle_s_debug_output_is_its_key_alone_and_a_clone_shares_its_record() {
    struct Hidden;
    impl Keyed for Hidden {
        type Kind = Face;
    }
    let key = SlotMap::<Face, ()>::new().insert(());
    let handle = Handle::new(key, Arc::new(Hidden));
    assert_eq!(format!("{handle:?}"), format!("Handle {{ key: {key:?} }}"));
    assert!(Arc::ptr_eq(&handle.clone().pointer, &handle.pointer));
}

#[test]
fn outside_records_hold_handles() {
    #[derive(Clone, Debug)]
    struct Value(u32);
    impl Keyed for Value {
        type Kind = Vertex;
    }
    #[derive(Clone, Debug)]
    struct Child {
        value: u32,
        child: Handle<Value>,
    }
    impl Keyed for Child {
        type Kind = Edge;
    }
    struct Parent {
        child: Handle<Child>,
    }
    let mut keys = SlotMap::<Edge, ()>::new();
    let key = keys.insert(());
    let value = SlotMap::<Vertex, ()>::new().insert(());
    let parent = Parent {
        child: Handle::new(
            key,
            Arc::new(Child {
                value: 1,
                child: Handle::new(value, Arc::new(Value(2))),
            }),
        ),
    };
    let edge = &*parent.child;
    assert_eq!(edge.value + edge.child.0, 3);
    assert_eq!(parent.child.key, key);
}

#[test]
fn native_shell_containment_uses_retained_geometry_without_the_part() {
    let (build, shell, faces) = cube();
    let view = build.part().shell(shell).expect("the part has the shell");
    assert_eq!(
        view.face_tree_local()
            .expect("the cube's faces have boxes")
            .len(),
        faces.len()
    );
    /// How far the corners of a unit cube's box, made from its placed planes, may be from their
    /// closed forms by rounding.
    const BOX_ROUNDING: f64 = 4. * f64::EPSILON;
    let bounds = view
        .bounds_local()
        .expect("the cube's faces have bounds")
        .expect("the cube has faces");
    assert!(
        (bounds.min - Vector3::ZERO).abs().max_element() <= BOX_ROUNDING
            && (bounds.max - Vector3::ONE).abs().max_element() <= BOX_ROUNDING,
        "{bounds:?}"
    );
    let retained = build
        .part()
        .shell(shell)
        .expect("the part has the shell")
        .handle()
        .pointer;
    let mut outside = Build::new();
    let (moved, _) = outside.add_cube(Point3::new(2., 0., 0.), 1., ShellKind::Outer);
    let displaced = outside
        .part()
        .shell(moved)
        .expect("the part has the shell")
        .handle()
        .pointer;
    drop(build);
    drop(outside);
    let walls = golf_core::geometry::Walls::new(
        retained
            .face_records()
            .map(|face| face.uncached().ray_geometry_local())
            .collect(),
        BASE_TOLERANCE,
    );
    assert_eq!(walls.encloses(&Point3::new(0.5, 0.5, 0.5)), Some(true));
    assert_eq!(walls.encloses(&Point3::new(2.5, 0.5, 0.5)), Some(false));
    let enclosed = displaced.face_records().find_map(|face| {
        let (_, point) = face.uncached().point_inside_local()?;
        walls.encloses(&point)
    });
    assert_eq!(enclosed, Some(false));
}

#[test]
fn shell_walls_follow_the_coordinate_frame_of_the_part_view() {
    let (build, key, _) = cube();
    let identity = build.part().view();
    let translation = Isometry3::translation(2., 0., 0.);
    let placed = golf_core::part::PlacedPart::new(build.part(), translation)
        .expect("the cube's records have complete bindings");
    let moved = placed.view();
    let centre = Point3::splat(0.5);
    let shifted = translation * centre;
    for (part, inside, outside) in [(&identity, centre, shifted), (&moved, shifted, centre)] {
        let walls = part
            .shell(key)
            .expect("the view has the shell")
            .walls_local(BASE_TOLERANCE)
            .expect("the shell has walls");
        assert_eq!(walls.encloses(&inside), Some(true));
        assert_eq!(walls.encloses(&outside), Some(false));
    }
}

#[test]
fn retained_shell_rays_preserve_orientation_and_crossing_multiplicity() {
    let (mut build, shell, faces) = cube();
    let (reversed, reversed_faces) = build.add_cube(Point3::ZERO, 1., ShellKind::Void);
    let crossed_off = |key| {
        build
            .part()
            .shell(key)
            .expect("the part has the shell")
            .crossed_off_local(BASE_TOLERANCE)
    };
    assert_eq!(crossed_off(shell), Ok(Some(vec![])));
    assert_eq!(crossed_off(reversed), Ok(Some(vec![reversed_faces[1]])));
    let original = build
        .part()
        .shell(shell)
        .expect("the part has the shell")
        .handle()
        .pointer;
    drop(build);
    let walls = golf_core::geometry::FaceWalls::from_prepared(
        original
            .face_handles()
            .iter()
            .chain(original.face_handles())
            .map(|handle| (handle.key, handle.uncached().ray_geometry_local())),
        BASE_TOLERANCE,
    );
    assert_eq!(
        walls.crossed(&Point3::new(0.5, 0.5, 0.5), &Vector3::Z),
        Some(vec![faces[1], faces[1]])
    );
    assert_eq!(walls.crossed(&Point3::new(0.5, 0.5, 1.), &Vector3::X), None);
}

#[test]
fn a_box_edge_is_convex_and_a_floor_meeting_a_wall_behind_it_is_not() {
    let (top, front, along) = (Vector3::Z, -Vector3::Y, Vector3::X);
    assert!(golf_core::geometry::convex(&along, &top, &front));
    assert!(!golf_core::geometry::convex(&along, &top, &-front));
    assert!(!golf_core::geometry::convex(&along, &top, &Vector3::Y));
}

#[test]
fn prepared_face_geometry_keeps_domains_and_leaves_after_the_record_is_dropped() {
    let (build, _, faces) = cube();
    let weak = Arc::downgrade(
        &build
            .part()
            .face_handle(faces[0])
            .expect("the part has the face")
            .pointer,
    );
    let record = build
        .part()
        .face_record(faces[0])
        .expect("the part has the face");
    let surface = record.owned_surface_local();
    let query = record.uncached();
    let (_, inside) = query
        .point_inside_local()
        .expect("a cube face has an interior point");
    let bounds = query.bounds_local().expect("a cube face has bounds");
    let prepared = query
        .ray_geometry_local()
        .expect("a cube face has parametric geometry");
    let domain = match prepared.domain {
        golf_core::geometry::DomainRef::Shared(domain) => domain,
        golf_core::geometry::DomainRef::Borrowed(_) => {
            panic!("prepared geometry must retain its domain")
        }
    };
    let geometry = golf_core::geometry::FaceGeometry {
        trim_precision: None,
        surface: surface.borrowed(),
        domain: domain.into(),
        bounds: prepared.bounds,
        leaves: prepared.leaves,
        parts: None,
    };
    drop(build);
    assert!(weak.upgrade().is_none());
    assert_eq!(geometry.bounds(), bounds);
    assert!(geometry.contains(&inside, BASE_TOLERANCE));
    assert!(!geometry.contains(&Point3::splat(2.), BASE_TOLERANCE));
    let parts = geometry
        .leaf_parts()
        .expect("the retained plane has leaf parts");
    assert_eq!(parts.parts().count(), 1);
}

#[test]
fn surface_model_grouping_keeps_two_voids_and_the_island_inside_one() {
    let mut build = Build::new();
    let (outer, _) = build.add_cube(Point3::ZERO, 12., ShellKind::Outer);
    let (first, _) = build.add_cube(Point3::ONE, 4., ShellKind::Void);
    let (second, _) = build.add_cube(Point3::splat(7.), 3., ShellKind::Void);
    let (island, _) = build.add_cube(Point3::splat(2.), 1., ShellKind::Outer);
    assert_eq!(
        golf_core::geometry::nested_shell_kinds(
            build.part().view(),
            &[outer, first, second, island],
            BASE_TOLERANCE
        ),
        Ok(vec![
            ShellKind::Outer,
            ShellKind::Void,
            ShellKind::Void,
            ShellKind::Outer
        ])
    );
    assert_eq!(
        golf_core::geometry::grouped_solids(build.part().view(), BASE_TOLERANCE),
        Ok(vec![vec![outer, first, second], vec![island]])
    );
}

#[test]
fn a_void_in_two_overlapping_outer_shells_has_no_unique_owner() {
    let mut build = Build::new();
    let (outer, _) = build.add_cube(Point3::ZERO, 10., ShellKind::Outer);
    let (other, _) = build.add_cube(Point3::splat(2.), 10., ShellKind::Outer);
    let (void, _) = build.add_cube(Point3::splat(4.), 1., ShellKind::Void);
    let part = build.part();
    assert_eq!(
        golf_core::geometry::nested_shell_kinds(part.view(), &[outer, other, void], BASE_TOLERANCE),
        Err(ShellError::AmbiguousContainment)
    );
    assert_eq!(
        golf_core::geometry::grouped_solids(part.view(), BASE_TOLERANCE),
        Err(ShellError::AmbiguousContainment)
    );
}

#[test]
fn attached_queries_keep_their_versions_body_frame() -> Result<(), Box<dyn std::error::Error>> {
    let (build, shell, faces) = cube();
    let before = build.commit_body(shell);
    let placement = golf_core::geometry::BodyPlacement::from_parts(
        Vector3::new(12., -7., 5.),
        golf_spaces::Rotation3::from_rotation_z(0.4),
    )?;
    let mut after = before.fork()?.0;
    after.edit(|operation| operation.move_by(placement.raw()).map(|_| ()))?;
    let key = before.vertices().next().expect("cube vertex").0;
    let old = before.vertex_query(key)?;
    let handle = before.vertex_handle(key)?;
    let new = VertexQuery::attach(&handle, after.view())?;
    assert_eq!(old.point()?.raw(), old.point_local());
    assert_eq!(new.point()?.raw(), placement.rigid() * old.point_local());
    assert_eq!(handle.point_local(), new.point_local());
    let face = after.face(faces[0])?;
    let frame: golf_core::geometry::typed::PlaneFrame<golf_spaces::Part> =
        face.plane_frame()?.expect("cube plane");
    let centre = face.centre()?;
    assert!((frame.origin.raw() - centre.raw()).length() < BASE_TOLERANCE);
    let bounds: golf_core::geometry::typed::Bounds<golf_spaces::Part> = face.tight_bounds()?;
    assert!(bounds.min.raw().cmple(centre.raw()).all());
    assert!(bounds.max.raw().cmpge(centre.raw()).all());
    Ok(())
}

#[test]
fn a_mark_with_a_tolerance_below_zero_or_not_finite_is_a_tolerance_error() {
    use golf_core::geometry::Curve;
    use golf_core::geometry::GeometryError;
    use golf_core::geometry::Line;
    use golf_core::geometry::Mark;
    use golf_core::geometry::Pcurve;
    use golf_core::geometry::Umm;
    let line = || {
        Pcurve::new(
            Curve::Line(Line::new(1.).expect("a positive span")),
            golf_spaces::Rigid::IDENTITY,
        )
    };
    for tolerance in [-1., f64::INFINITY] {
        assert_eq!(
            Mark::new(line(), (Umm(0.), Umm(1.)), tolerance).map(|_| ()),
            Err(GeometryError::Tolerance(tolerance)),
            "{tolerance}"
        );
    }
    assert!(matches!(
        Mark::new(line(), (Umm(0.), Umm(1.)), f64::NAN),
        Err(GeometryError::Tolerance(t)) if t.is_nan()
    ));
    assert!(Mark::new(line(), (Umm(0.), Umm(1.)), 0.).is_ok());
}
