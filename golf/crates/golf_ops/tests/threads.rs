/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Threads a part records on its cylinders, and how edits carry them.

use core::f64::consts::PI;

use golf_core::geometry::Mirror;
use golf_core::geometry::Placed;
use golf_core::geometry::Plane;
use golf_core::geometry::Surface;
use golf_core::part::Entity;
use golf_core::part::EntityIdentity;
use golf_core::part::FaceKey;
use golf_core::part::Owner;
use golf_core::part::Part;
use golf_core::part::ThreadBound;
use golf_core::part::ThreadKey;
use golf_core::part::ThreadNote;
use golf_ops::BooleanOp;
use golf_spaces::Isometry3;
use golf_spaces::Point3;
use golf_spaces::Rigid;
use golf_spaces::Vector3;
use golf_threads::Hand;
use golf_threads::Side;
use golf_threads::Spec;

/// The rod's radius: an M6 thread's major radius.
const RADIUS: f64 = 3.;
const LENGTH: f64 = 10.;

fn cylinder_faces(part: &Part) -> Vec<FaceKey> {
    part.faces()
        .filter(|(_, face)| matches!(**face.surface_local().geometry, Surface::Cylinder(_)))
        .map(|(key, _)| key)
        .collect()
}

/// An M6 thread along the rod's whole length, on no faces yet.
fn m6() -> ThreadNote {
    ThreadNote {
        faces: Vec::new(),
        spec: Spec::named("M6").expect("M6 is listed"),
        side: Side::External,
        frame: Rigid::IDENTITY,
        radius: RADIUS,
        band: [ThreadBound::End(0.), ThreadBound::End(LENGTH)],
        ends: [None, None],
        phase: 0.,
    }
}

/// Records `thread` on `faces` of `part`; gives its key.
fn record(part: &mut Part, thread: ThreadNote, faces: &[FaceKey]) -> ThreadKey {
    let mut key = None;
    part.edit(|op| {
        let mut batch = op.batch()?;
        let faces = faces
            .iter()
            .map(|&f| batch.face(f))
            .collect::<Result<Vec<_>, _>>()?;
        batch.add_thread(thread, &faces, Vec::new())?;
        key = batch.materialize()?.threads().first().copied();
        Ok::<_, golf_core::part::OperationError>(())
    })
    .expect("the thread is recorded");
    key.expect("the batch added a thread")
}

/// A rod along z from 0 to [`LENGTH`] with an M6 thread over all of it.
fn rod() -> (Part, ThreadKey) {
    let (mut part, _) = golf_ops::cylinder(RADIUS, LENGTH).expect("a rod");
    let faces = cylinder_faces(&part);
    let key = record(&mut part, m6(), &faces);
    (part, key)
}

fn only_thread(part: &Part) -> (ThreadKey, ThreadNote) {
    let threads = part
        .threads()
        .map(|(key, thread)| (key, thread.clone()))
        .collect::<Vec<_>>();
    assert_eq!(threads.len(), 1, "one thread");
    threads[0].clone()
}

/// Runs `edit` on `part` and settles its marks and threads against the part before it.
fn settled(
    part: &mut Part,
    edit: impl FnOnce(&mut golf_core::part::Operation) -> Result<(), golf_ops::OpError>,
) -> golf_core::part::OperationRecord {
    let before = part.snapshot().expect("a snapshot of the part");
    part.edit_with_report(|op| {
        edit(op)?;
        golf_ops::settle(op, &[&before])
    })
    .expect("the edit succeeds")
}

#[test]
fn a_thread_moves_with_its_part() {
    let (mut part, key) = rod();
    let id = part.tracked_id(key).expect("the thread is tracked");
    part.edit(|op| op.move_by(&Isometry3::translation(1., 2., 3.)))
        .expect("the rod moves");
    let (moved, thread) = only_thread(&part);
    assert_eq!(part.resolve(id), Ok(vec![moved]));
    assert_eq!(thread.frame.translation(), Vector3::new(1., 2., 3.));
    assert_eq!(thread.faces, cylinder_faces(&part));
}

#[test]
fn a_thread_moves_with_its_owner() {
    let (mut part, _) = rod();
    let owner = part.owners().next().expect("the rod's body");
    part.edit(|op| op.move_owner_by(owner, &Isometry3::translation(0., 5., 0.)))
        .expect("the body moves");
    let (_, thread) = only_thread(&part);
    assert_eq!(thread.frame.translation(), Vector3::new(0., 5., 0.));
}

#[test]
fn a_mirrored_thread_keeps_its_hand() {
    let (mut part, key) = rod();
    let id = part.tracked_id(key).expect("the thread is tracked");
    let mirror = Mirror::new(Point3::new(5., 0., 0.), Vector3::X).expect("a plane");
    part.edit(|op| op.mirror_by(&mirror))
        .expect("the rod mirrors");
    let (mirrored, thread) = only_thread(&part);
    assert_eq!(part.resolve(id), Ok(vec![mirrored]));
    assert_eq!(thread.faces, cylinder_faces(&part));
    assert_eq!(thread.spec.hand(), Hand::Right);
    assert_eq!(thread.side, Side::External);
    let near = golf_spaces::rounding::of(10.);
    assert!((thread.frame.translation() - Vector3::new(10., 0., 0.)).length() <= near);
    assert!((thread.frame.transform_vector(Vector3::X) + Vector3::X).length() <= near);
    assert!((thread.frame.transform_vector(Vector3::Z) - Vector3::Z).length() <= near);
}

#[test]
fn snapshots_and_forks_keep_a_thread_where_its_faces_are() {
    let (rod, _) = rod();
    let (block, _) = golf_ops::cuboid(2., 2., 2.).expect("a box");
    let (both, _) = golf_ops::combined_in_frames(
        &[
            (&rod, Isometry3::IDENTITY),
            (&block, Isometry3::translation(10., 0., 0.)),
        ],
        None,
        None,
    )
    .expect("the parts combine");
    let (_, thread) = only_thread(&both);
    assert_eq!(thread.faces, cylinder_faces(&both));
    let snapshot = both.snapshot().expect("a snapshot");
    assert_eq!(only_thread(&snapshot).1, thread);
    let (fork, _) = both.fork().expect("a fork");
    assert_eq!(only_thread(&fork).1, thread);
    let owner_of = |faces: &[FaceKey]| -> Owner {
        both.owners()
            .find(|&owner| {
                both.owner_members(owner)
                    .is_ok_and(|members| faces.iter().all(|f| members.faces.contains(f)))
            })
            .expect("an owner holds the faces")
    };
    let threaded = owner_of(&thread.faces);
    let other = both
        .owners()
        .find(|&owner| owner != threaded)
        .expect("the box");
    let (own, _) = both.fork_owners(&[threaded]).expect("a fork of the rod");
    assert_eq!(only_thread(&own).1, thread);
    let (other, _) = both.fork_owners(&[other]).expect("a fork of the box");
    assert_eq!(other.threads().count(), 0);
}

#[test]
fn a_face_replaced_one_for_one_keeps_its_thread() {
    let (mut part, _) = rod();
    let [old] = cylinder_faces(&part)[..] else {
        panic!("the rod has one cylinder face");
    };
    part.edit(|op| {
        let mut batch = op.batch()?;
        let face = batch.face(old)?;
        batch.set_face_tolerance(face, 1e-5, false)?;
        batch.materialize().map(|_| ())
    })
    .expect("the tolerance is raised");
    let [new] = cylinder_faces(&part)[..] else {
        panic!("the rod has one cylinder face");
    };
    assert_ne!(new, old);
    assert_eq!(only_thread(&part).1.faces, vec![new]);
}

/// Slices the rod at height `z` in a plane square to its axis, keeping both halves.
fn slice_across(op: &mut golf_core::part::Operation, z: f64) -> Result<(), golf_ops::OpError> {
    let isometry =
        golf_core::geometry::isometry_from_axes(Point3::new(0., 0., z), Vector3::Z, Vector3::X)
            .expect("a unit normal");
    let plane = Placed::new(
        Surface::Plane(Plane),
        Rigid::new(isometry).expect("a finite placement"),
    );
    golf_ops::apply_slice_by_surface(op, plane, true).map(|_| ())
}

#[test]
fn a_thread_keeps_both_pieces_of_a_split_face() {
    let (mut part, key) = rod();
    let record = settled(&mut part, |op| slice_across(op, LENGTH / 2.));
    assert_eq!(part.bodies().count(), 2);
    let faces = cylinder_faces(&part);
    assert_eq!(faces.len(), 2);
    let (kept, thread) = only_thread(&part);
    assert_eq!(kept, key);
    assert_eq!(thread.faces, faces);
    assert_eq!(record.dropped_threads, vec![]);
}

#[test]
fn a_thread_whose_faces_leave_its_cylinder_is_removed_and_reported() {
    let (mut part, key) = rod();
    let input = part.key();
    let record = settled(&mut part, |op| golf_ops::apply_offset(op, 1.));
    assert_eq!(part.threads().count(), 0);
    assert_eq!(
        record.dropped_threads,
        vec![EntityIdentity {
            part: input,
            key: Entity::Thread(key),
        }]
    );
}

#[test]
fn a_thread_the_edit_removes_stays_removed() {
    let (mut part, key) = rod();
    let record = settled(&mut part, |op| {
        let mut batch = op.batch()?;
        batch.remove_thread(key)?;
        batch.materialize()?;
        Ok(())
    });
    assert_eq!(part.threads().count(), 0);
    assert_eq!(record.dropped_threads, vec![]);
}

/// A box from (-5, -5, -5) to (5, 5, 5), which holds the rod's lower half.
fn block() -> Part {
    let (mut part, _) = golf_ops::cuboid(10., 10., 10.).expect("a box");
    part.edit(|op| op.move_by(&Isometry3::translation(-5., -5., -5.)))
        .expect("the box moves");
    part
}

#[test]
fn a_fused_tool_brings_its_thread() {
    let (rod, key) = rod();
    let mut part = block();
    let record = golf_ops::boolean(&mut part, &rod, BooleanOp::Fuse).expect("the rod joins");
    let (made, thread) = only_thread(&part);
    assert_eq!(
        ThreadNote {
            faces: Vec::new(),
            ..thread.clone()
        },
        m6()
    );
    assert_eq!(thread.faces, cylinder_faces(&part));
    let source = EntityIdentity {
        part: rod.key(),
        key: Entity::Thread(key),
    };
    assert!(record.sources.contains(&(Entity::Thread(made), source)));
    assert_eq!(record.dropped_threads, vec![]);
}

/// How near a cut's volume must be to the volume of the solids it leaves, relative to it.
const VOLUME: f64 = 1e-9;

/// The radius of the hole an M6 thread is recorded in: its minor radius.
fn m6_hole_radius() -> f64 {
    m6().spec.blank_diameter(Side::Internal) / 2.
}

/// The radius of each cylinder face of `part`, in key order.
fn cylinder_radii(part: &Part) -> Vec<f64> {
    cylinder_faces(part)
        .into_iter()
        .map(|face| {
            let record = part.face_record(face).expect("a face");
            match &**record.surface_local().geometry {
                Surface::Cylinder(cylinder) => cylinder.radius(),
                _ => unreachable!("cylinder_faces gives cylinders"),
            }
        })
        .collect()
}

/// Asserts that `part` is valid, holds `volume` and has one thread, made by the cut in `record`
/// from `from`'s only thread to mate with it: `mate`, on the cylinder faces whose radius is
/// `mate.radius`.
fn mates(
    part: &Part,
    record: &golf_core::part::OperationRecord,
    from: &Part,
    mate: &ThreadNote,
    volume: f64,
) {
    assert_eq!(part.validate(), vec![]);
    let measured = part
        .mass_properties()
        .expect("the part has a volume")
        .volume;
    assert!(
        (measured - volume).abs() <= VOLUME * volume,
        "the volume is {measured}, not {volume}"
    );
    let (made, thread) = only_thread(part);
    let on = (cylinder_faces(part).into_iter())
        .zip(cylinder_radii(part))
        .filter(|&(_, radius)| radius == mate.radius)
        .map(|(face, _)| face)
        .collect::<Vec<_>>();
    assert_eq!(on.len(), 1);
    assert_eq!(
        thread,
        ThreadNote {
            faces: on,
            ..mate.clone()
        }
    );
    let (key, _) = only_thread(from);
    let identity = EntityIdentity {
        part: from.key(),
        key: Entity::Thread(key),
    };
    assert_eq!(record.made_threads, vec![(made, identity)]);
    assert!(record.sources.contains(&(Entity::Thread(made), identity)));
    assert_eq!(record.dropped_threads, vec![]);
}

/// The M6 internal thread that mates with `rod`'s thread, as `rod`'s cut leaves it.
fn hole_thread(rod: &Part) -> ThreadNote {
    let (_, thread) = only_thread(rod);
    ThreadNote {
        faces: Vec::new(),
        side: Side::Internal,
        radius: m6_hole_radius(),
        ends: [None, None],
        ..thread
    }
}

#[test]
fn a_rod_cut_through_a_block_leaves_the_mating_thread_in_its_hole() {
    let (mut rod, _) = golf_ops::cylinder(RADIUS, 2. * LENGTH).expect("a rod");
    let faces = cylinder_faces(&rod);
    record(
        &mut rod,
        ThreadNote {
            band: [ThreadBound::End(0.), ThreadBound::End(2. * LENGTH)],
            ..m6()
        },
        &faces,
    );
    rod.edit(|op| op.move_by(&Isometry3::translation(0., 0., -LENGTH)))
        .expect("the rod moves");
    let mut part = block();
    let record = golf_ops::boolean(&mut part, &rod, BooleanOp::Cut).expect("the rod cuts a hole");
    let r = m6_hole_radius();
    assert_eq!(cylinder_radii(&part), vec![r]);
    mates(
        &part,
        &record,
        &rod,
        &hole_thread(&rod),
        1000. - PI * r * r * 10.,
    );
}

#[test]
fn a_rod_reaching_half_into_a_block_leaves_the_mating_thread_in_its_blind_hole() {
    let (rod, _) = rod();
    let mut part = block();
    let record = golf_ops::boolean(&mut part, &rod, BooleanOp::Cut).expect("the rod cuts a hole");
    let r = m6_hole_radius();
    assert_eq!(cylinder_radii(&part), vec![r]);
    mates(
        &part,
        &record,
        &rod,
        &hole_thread(&rod),
        1000. - PI * r * r * 5.,
    );
}

#[test]
fn a_bolt_threaded_part_way_leaves_a_stepped_hole_threaded_where_it_was() {
    let (mut bolt, _) = golf_ops::cylinder(RADIUS, 2. * LENGTH).expect("a bolt's shank");
    let faces = cylinder_faces(&bolt);
    record(
        &mut bolt,
        ThreadNote {
            band: [ThreadBound::End(0.), ThreadBound::At(8.)],
            ..m6()
        },
        &faces,
    );
    bolt.edit(|op| op.move_by(&Isometry3::translation(0., 0., -8.)))
        .expect("the bolt moves");
    let mut part = block();
    let record = golf_ops::boolean(&mut part, &bolt, BooleanOp::Cut).expect("the bolt cuts a hole");
    let r = m6_hole_radius();
    let mut radii = cylinder_radii(&part);
    radii.sort_by(f64::total_cmp);
    assert_eq!(radii, vec![r, RADIUS]);
    // Threaded from the block's bottom face at z = -5 to z = 0, plain from there to its top.
    let volume = 1000. - PI * r * r * 5. - PI * RADIUS * RADIUS * 5.;
    mates(&part, &record, &bolt, &hole_thread(&bolt), volume);
}

#[test]
fn a_tool_with_a_tapped_hole_leaves_the_mating_thread_on_the_boss_it_cuts() {
    let r = m6_hole_radius();
    let (drill, _) = golf_ops::cylinder(r, 2. * LENGTH).expect("a drill");
    let mut tool = block();
    golf_ops::boolean(&mut tool, &lifted(&drill, -LENGTH), BooleanOp::Cut)
        .expect("the block is drilled");
    let faces = cylinder_faces(&tool);
    let internal = ThreadNote {
        side: Side::Internal,
        radius: r,
        frame: Rigid::try_from(Isometry3::translation(0., 0., -5.)).expect("a rigid frame"),
        ..m6()
    };
    record(&mut tool, internal.clone(), &faces);
    let (target, _) = golf_ops::cylinder(4., 16.).expect("a target");
    let mut part = lifted(&target, -8.);
    let record =
        golf_ops::boolean(&mut part, &tool, BooleanOp::Cut).expect("the block cuts the target");
    let mut radii = cylinder_radii(&part);
    radii.sort_by(f64::total_cmp);
    assert_eq!(radii, vec![RADIUS, 4., 4.]);
    let boss = ThreadNote {
        side: Side::External,
        radius: RADIUS,
        ends: [None, None],
        ..internal
    };
    // The target's ends past the block, 3 long each, and the boss through it.
    let volume = PI * 16. * 6. + PI * RADIUS * RADIUS * 10.;
    mates(&part, &record, &tool, &boss, volume);
}

/// Two rods, at x = 100 and x = 104 so that they overlap, as two bodies of one part, far from the
/// block.
fn two_rods() -> Part {
    let (rod, _) = rod();
    let (both, _) = golf_ops::combined_in_frames(
        &[
            (&rod, Isometry3::translation(100., 0., 0.)),
            (&rod, Isometry3::translation(104., 0., 0.)),
        ],
        None,
        None,
    )
    .expect("the rods combine");
    both
}

/// Asserts that `part` has one thread from each of `sources`, each on the cylinder faces at its
/// x, and that `record` names its source.
fn one_thread_from_each(
    part: &Part,
    record: &golf_core::part::OperationRecord,
    sources: &[(&Part, ThreadKey, f64)],
) {
    assert_eq!(part.threads().count(), sources.len());
    for &(source, key, x) in sources {
        let identity = EntityIdentity {
            part: source.key(),
            key: Entity::Thread(key),
        };
        let made = record
            .sources
            .iter()
            .filter(|(made, from)| matches!(made, Entity::Thread(_)) && *from == identity)
            .map(|&(made, _)| made)
            .collect::<Vec<_>>();
        let [Entity::Thread(made)] = made[..] else {
            panic!("one thread comes from {identity:?}, not {made:?}");
        };
        let thread = part.thread(made).expect("the thread is in the part");
        assert_eq!(thread.frame.translation(), Vector3::new(x, 0., 0.));
        assert_eq!(thread.faces, cylinder_faces_at(part, x));
    }
}

/// The cylinder faces of `part` whose axis passes through x on the x axis.
fn cylinder_faces_at(part: &Part, x: f64) -> Vec<FaceKey> {
    cylinder_faces(part)
        .into_iter()
        .filter(|&face| {
            let surface = part.face_record(face).expect("a face").surface_local();
            let placement = part
                .body_placement(Entity::Face(face))
                .expect("the face's body is placed")
                .rigid();
            (placement * Point3::from(surface.isometry.translation())).x == x
        })
        .collect()
}

#[test]
fn a_fused_tool_of_overlapping_bodies_brings_each_thread_once() {
    let tool = two_rods();
    let threads = tool.threads().map(|(key, _)| key).collect::<Vec<_>>();
    let mut part = block();
    let record = golf_ops::boolean(&mut part, &tool, BooleanOp::Fuse).expect("the rods join");
    one_thread_from_each(
        &part,
        &record,
        &[(&tool, threads[0], 100.), (&tool, threads[1], 104.)],
    );
}

#[test]
fn fused_tools_bring_each_thread_once() {
    let tool = two_rods();
    let threads = tool.threads().map(|(key, _)| key).collect::<Vec<_>>();
    let (rod, key) = rod();
    let mut part = block();
    let record =
        golf_ops::boolean_all(&mut part, &[&tool, &rod], BooleanOp::Fuse).expect("the rods join");
    one_thread_from_each(
        &part,
        &record,
        &[
            (&tool, threads[0], 100.),
            (&tool, threads[1], 104.),
            (&rod, key, 0.),
        ],
    );
}

#[test]
fn a_target_of_overlapping_bodies_keeps_each_of_its_threads_once() {
    let mut part = two_rods();
    let threads = part.threads().map(|(key, _)| key).collect::<Vec<_>>();
    let mut tool = block();
    tool.edit(|op| op.move_by(&Isometry3::translation(102., 0., 0.)))
        .expect("the box moves");
    let record = golf_ops::boolean(&mut part, &tool, BooleanOp::Fuse).expect("the box joins");
    assert_eq!(
        part.threads().map(|(key, _)| key).collect::<Vec<_>>(),
        threads
    );
    for (key, x) in [(threads[0], 100.), (threads[1], 104.)] {
        let thread = part.thread(key).expect("the thread is kept");
        assert_eq!(thread.frame.translation(), Vector3::new(x, 0., 0.));
        assert_eq!(thread.faces, cylinder_faces_at(&part, x));
    }
    assert_eq!(record.dropped_threads, vec![]);
}

/// A copy of `part` moved along z by `z`.
fn lifted(part: &Part, z: f64) -> Part {
    let (mut moved, _) = part.fork().expect("a fork");
    moved
        .edit(|op| op.move_by(&Isometry3::translation(0., 0., z)))
        .expect("the part moves");
    moved
}
