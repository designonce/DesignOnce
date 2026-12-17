/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! CONTRACT.md, Parts: primitives, measures, ids, records, errors and colours.

use core::f64::consts::PI;
use std::collections::BTreeSet;

use golf_modelling_api::Align;
use golf_modelling_api::Axis;
use golf_modelling_api::Colour;
use golf_modelling_api::EntityId;
use golf_modelling_api::EntityKind;
use golf_modelling_api::ErrorKind;
use golf_modelling_api::Filter;
use golf_modelling_api::IssueKind;
use golf_modelling_api::Location;
use golf_modelling_api::Part;
use golf_modelling_api::Plane;
use golf_modelling_api::Point2;
use golf_modelling_api::Point3;
use golf_modelling_api::RecordSource;
use golf_modelling_api::Sketch;
use golf_modelling_api::SketchCurve;
use golf_modelling_api::Vector3;

/// How near, relative to its closed form, an integrated volume or area must be.
const INTEGRATED: f64 = 1e-9;
/// How far an integrated centre may be from its closed form, in millimetres.
const CENTRE_ROUNDING: f64 = 1e-9;
/// How far a refined bounding box may be from its closed form, in millimetres.
const BOX_ROUNDING: f64 = 1e-9;
/// How far past the chord a mesh's deviation may be: its boundary points lie off the faces by up
/// to the edges' tolerance, the kernel's base tolerance on these parts.
const OFF_FACES: f64 = golf_core::part::BASE_TOLERANCE;

fn near(found: f64, expected: f64) -> bool {
    (found - expected).abs() <= INTEGRATED * expected.abs().max(1.)
}

fn plate_with_hole() -> Part {
    let mut plate = Part::cuboid(10., 20., 4., None).expect("a plate");
    let hole = Part::cylinder(3., 4., None).expect("a pin");
    plate.cut(&hole).expect("a hole through the plate");
    plate
}

#[test]
fn a_hollow_plate_with_a_through_hole_validates() {
    let mut part = Part::cuboid(10., 10., 5., None).expect("plate");
    let hole = Part::cylinder(
        2.,
        20.,
        Some(&Location::translation(0., 0., -10.).expect("finite location")),
    )
    .expect("drill");
    part.cut(&hole).expect("through hole");
    part.shell(0.5, &[]).expect("closed cavity");
    assert!(part.validate().is_empty());
    assert_eq!(part.validate_with_warnings(), (vec![], vec![]));
}

#[test]
fn a_boolean_keeps_a_void_touching_its_box_and_validate_reports_it() {
    let ball = Part::sphere(5., None).expect("a ball");
    let cube = Part::cuboid(10., 10., 10., None).expect("a box round the ball");
    let cut = Part::difference(&cube, &[&ball]).expect("the cut keeps its result");
    let mut either = cube.fork().expect("a fork of the box");
    either
        .exclusive_or(&ball)
        .expect("the exclusive or keeps its result");
    for part in [cut, either] {
        let issues = part.validate();
        assert_eq!(
            issues
                .iter()
                .map(|issue| (issue.kind, issue.entities.len()))
                .collect::<Vec<_>>(),
            [(IssueKind::ShellContainment, 3)]
        );
        assert!(!part.is_valid());
        assert!(near(
            part.volume().expect("a volume"),
            1000. - 4. / 3. * PI * 125.
        ));
        assert_eq!(part.faces().len(), 7);
        let mut chamfered = part.fork().expect("a fork of the hollow box");
        let edge = chamfered.edges()[0];
        assert_eq!(
            chamfered.chamfer(&[edge], 1.).map_err(|error| error.kind),
            Err(ErrorKind::Failed)
        );
    }
}

#[test]
fn a_cut_keeps_the_domains_of_untouched_faces_and_of_the_tool() {
    use std::sync::Arc;

    let domains = |part: &Part| {
        part.part()
            .faces()
            .map(|(key, _)| {
                (
                    key,
                    part.part()
                        .face(key)
                        .expect("the face exists")
                        .domain()
                        .expect("the face has a domain"),
                )
            })
            .collect::<Vec<_>>()
    };
    let plate = Part::cuboid(10., 20., 4., None).expect("plate");
    let drill = Part::cylinder(3., 8., None).expect("drill");
    let tool = Part::from_part(drill.into_part().with_empty_cache_for_test()).expect("cold drill");
    let tool_key = tool.part().key();
    let warm = domains(&plate);
    let tool_domains = domains(&tool);
    let mut cut = plate;
    cut.cut(&tool).expect("through hole");
    assert_eq!(tool.part().key(), tool_key);
    assert!(domains(&tool).iter().zip(&tool_domains).all(
        |((after_key, after), (before_key, before))| after_key == before_key
            && Arc::ptr_eq(after, before)
    ));
    let (side, domain) = warm
        .into_iter()
        .find(|(key, _)| cut.part().face_record(*key).is_ok())
        .expect("an untouched wall");
    assert!(Arc::ptr_eq(
        &domain,
        &cut.part()
            .face(side)
            .expect("wall")
            .domain()
            .expect("retained domain")
    ));
    let id = cut.part().key();
    let mut uncut = cut;
    uncut.cut_all([]).expect("no tools");
    assert_eq!(uncut.name(), None);
    let mut result = uncut;
    result.set_name("plate").expect("the part can be named");
    assert_eq!(result.name(), Some("plate"));
    assert_ne!(result.part().key(), id);
    assert!(Arc::ptr_eq(
        &domain,
        &result
            .part()
            .face(side)
            .expect("wall")
            .domain()
            .expect("retained domain")
    ));
}

#[test]
fn primitives_have_their_closed_form_volumes_about_the_origin() {
    // A cone's centre of mass is a quarter of the way up from its base, weighted by its radii.
    const CONE_CENTRE: f64 = 10. / 4. * (36. + 24. + 12.) / (36. + 12. + 4.) - 5.;
    for (part, volume, centre_z) in [
        (Part::cuboid(10., 20., 30., None), 6000., 0.),
        (Part::cylinder(5., 12., None), PI * 25. * 12., 0.),
        (
            Part::cone(6., 2., 10., None),
            PI * 10. / 3. * (36. + 12. + 4.),
            CONE_CENTRE,
        ),
        (Part::sphere(7., None), 4. / 3. * PI * 343., 0.),
        (Part::torus(10., 3., None), 2. * PI * PI * 10. * 9., 0.),
    ] {
        let part = part.expect("a primitive");
        let found = part.volume().expect("a closed part");
        assert!(near(found, volume), "{found} mm³, expected {volume}");
        let centre = part.centre().expect("a closed part");
        assert!(
            (centre - Point3::new(0., 0., centre_z)).length() <= CENTRE_ROUNDING,
            "{centre:?}"
        );
    }
    let b = Part::cylinder(5., 12., None)
        .expect("a cylinder")
        .bounding_box()
        .expect("a box");
    assert!(
        (b.min - Point3::new(-5., -5., -6.)).length() <= BOX_ROUNDING,
        "{b:?}"
    );
    assert!(
        (b.max - Point3::new(5., 5., 6.)).length() <= BOX_ROUNDING,
        "{b:?}"
    );
}

#[test]
fn a_bad_size_is_an_invalid_argument() {
    for result in [Part::cuboid(-1., 1., 1., None), Part::torus(1., 2., None)] {
        let error = result.expect_err("a refused size");
        assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error}");
    }
}

#[test]
fn a_part_aligns_by_its_box() {
    let mut part = Part::cuboid(10., 20., 30., None).expect("a box");
    part.align([Some(Align::Min), None, Some(Align::Max)])
        .expect("a box to align by");
    let b = part.bounding_box().expect("a box");
    assert!(
        (b.min - Point3::new(0., -10., -30.)).length() <= BOX_ROUNDING,
        "{b:?}"
    );
}

#[test]
fn independent_union_attributes_each_disjoint_body_to_its_input() -> golf_modelling_api::Result<()>
{
    let a = Part::cuboid(2., 3., 4., None)?;
    let b = Part::cuboid(1., 1., 1., Some(&Location::translation(12., 0., 0.)?))?;
    let union = Part::union(&[&a, &b])?;
    let [first, second]: [_; 2] = union.bodies().try_into().expect("two disjoint bodies");
    let expected = [(&a, first), (&b, second)].map(|(input, result)| {
        vec![RecordSource {
            entity: result.debug_record_key(),
            part: input.part().key(),
            from: input.bodies()[0].debug_record_key(),
        }]
    });
    assert_eq!(
        union.debug_record().expect("union history").body_operands,
        expected
    );
    Ok(())
}

#[test]
fn a_fuse_with_a_moved_fork_of_the_same_part_attributes_each_body_to_its_operand()
-> golf_modelling_api::Result<()> {
    // The fork shares the part's ids, so the part versions tell the operands apart.
    let mut part = Part::cuboid(2., 2., 2., None)?;
    let [body]: [_; 1] = part.bodies().try_into().expect("one cube");
    let mut copy = part.fork()?;
    copy.move_by(&Location::translation(1., 0., 0.)?)?;
    let [tool]: [_; 1] = copy.bodies().try_into().expect("one cube");
    let before = part.part().key();
    part.fuse(&copy)?;
    let [merged]: [_; 1] = part.bodies().try_into().expect("one merged body");
    assert_eq!(
        part.debug_record().expect("the fuse").body_operands,
        [
            (before, body.debug_record_key()),
            (copy.part().key(), tool.debug_record_key())
        ]
        .map(|(operand, from)| {
            vec![RecordSource {
                entity: merged.debug_record_key(),
                part: operand,
                from,
            }]
        })
    );
    Ok(())
}

#[test]
fn moving_one_body_reports_its_source_and_preserves_sibling_handles()
-> Result<(), Box<dyn std::error::Error>> {
    let a = Part::cuboid(2., 3., 4., None)?;
    let b = Part::cuboid(1., 1., 1., Some(&Location::translation(12., 0., 0.)?))?;
    let mut part = Part::union(&[&a, &b])?;
    let [first, sibling]: [_; 2] = part.bodies().try_into().expect("two separate bodies");
    let before = part.snapshot();
    let identity = Location::translation(0., 0., 0.)?;
    assert_eq!(first.move_by(&mut part, &identity)?, first);
    assert_eq!(before.part().key(), part.part().key());
    let shift = Location::translation(0., 5., 0.)?;
    let revised = first.move_by(&mut part, &shift)?;
    assert_ne!(first.debug_record_key(), revised.debug_record_key());
    let report = part.debug_record().expect("move report");
    assert_eq!(report.changed_keys, [revised.debug_record_key()]);
    assert!(report.made_keys.is_empty() && report.removed_keys.is_empty());
    assert_eq!(
        report.sources,
        [RecordSource {
            entity: revised.debug_record_key(),
            part: before.part().key(),
            from: first.debug_record_key()
        }]
    );
    assert_eq!(first.colour(&before)?, revised.colour(&part)?);
    assert_eq!(sibling.colour(&before)?, sibling.colour(&part)?);
    assert_eq!(first, revised);
    assert_eq!(first.resolve(&part)?, [revised]);
    assert_eq!(
        revised
            .move_by(&mut part.fork()?, &shift)
            .expect_err("different stream")
            .kind,
        ErrorKind::WrongPart
    );
    assert_eq!(
        part.faces().debug_record_keys(),
        before.faces().debug_record_keys()
    );
    let delta = part.centre()? - before.centre()?;
    assert!((delta.y - 5. * 24. / 25.).abs() < INTEGRATED);
    Ok(())
}

#[test]
fn the_same_script_gives_the_same_ids() {
    let ids = |p: &Part| {
        (
            p.faces().debug_record_keys(),
            p.edges().debug_record_keys(),
            p.vertices().debug_record_keys(),
        )
    };
    assert_eq!(ids(&plate_with_hole()), ids(&plate_with_hole()));
}

#[test]
fn an_operation_keeps_the_ids_of_the_entities_it_does_not_change() {
    let plate = Part::cuboid(10., 20., 4., None).expect("a plate");
    let pin = Part::cylinder(3., 4., None).expect("a pin");
    let mut cut = plate;
    let plate = cut.snapshot();
    cut.cut(&pin).expect("a hole through the plate");
    let record = cut.debug_record().expect("the cut's record");
    // The four sides of the plate are not touched by a hole through its middle.
    let sides = plate
        .faces()
        .filter_out(&plate, &Filter::Parallel(Axis::Z))
        .expect("faces to filter");
    assert_eq!(sides.len(), 4);
    for side in sides.iter() {
        let kept = cut
            .debug_face_by_record_key(&side.debug_record_key())
            .expect("the side is still there");
        // The same face, untouched, so its area is integrated the same way in both parts.
        assert_eq!(
            kept.area(&cut).expect("an area"),
            side.area(&plate).expect("an area")
        );
        assert!(
            !record.changed_keys.contains(&side.debug_record_key()),
            "{}",
            side.debug_record_key()
        );
    }
    // The hole's wall came from the tool.
    let wall = cut
        .faces()
        .filter_by(
            &cut,
            &Filter::Surface(golf_modelling_api::SurfaceKind::Cylinder),
        )
        .expect("faces to filter");
    assert_eq!(wall.len(), 1);
    let pin_wall = pin
        .faces()
        .filter_by(
            &pin,
            &Filter::Surface(golf_modelling_api::SurfaceKind::Cylinder),
        )
        .expect("faces to filter")[0]
        .debug_record_key();
    let wall_sources = record
        .sources
        .iter()
        .filter(|s| s.entity == wall[0].debug_record_key())
        .copied()
        .collect::<Vec<_>>();
    assert_eq!(
        wall_sources,
        [RecordSource {
            entity: wall[0].debug_record_key(),
            part: pin.part().key(),
            from: pin_wall,
        }]
    );
}

#[test]
fn an_id_the_part_has_no_entity_for_is_not_found() {
    let part = plate_with_hole();
    let id: EntityId = "Face(999v1)".parse().expect("an id");
    let error = part
        .debug_face_by_record_key(&id)
        .expect_err("no such face");
    assert_eq!(
        (error.kind, error.debug_record_keys),
        (ErrorKind::NotFound, vec![id])
    );
    let edge: EntityId = part.edges()[0].debug_record_key();
    let error = part
        .debug_face_by_record_key(&edge)
        .expect_err("an edge's id");
    assert_eq!(error.kind, ErrorKind::NotFound);
    // The kernel's keys have odd versions: an even one names no face, not the face before it.
    let face = part.faces()[0].debug_record_key();
    let even = EntityId {
        version: face.version + 1,
        ..face
    };
    let error = part
        .debug_face_by_record_key(&even)
        .expect_err("an id with an even version");
    assert_eq!(error.kind, ErrorKind::NotFound);
}

#[test]
fn entities_of_another_part_are_refused() {
    let mut a = Part::cuboid(10., 10., 10., None).expect("a box");
    let mut b = a.fork().expect("independent stream");
    b.move_by(&Location::translation(20., 0., 0.).expect("finite location"))
        .expect("the fixture operation accepts");
    let error = a
        .fillet(&b.edges()[..1], 1.)
        .expect_err("another part's edge");
    assert_eq!(error.kind, ErrorKind::WrongPart);
    assert_eq!(
        error.debug_record_keys,
        vec![b.edges()[0].debug_record_key()]
    );
}

#[test]
fn what_the_kernel_does_not_handle_names_the_entities_given() {
    // A varying-radius fillet refuses the half circles at a slot's ends.
    let mut part = golf_modelling_api::Sketch::slot(8., 2.)
        .and_then(|s| s.extrude(1.))
        .expect("a slot");
    let ends = part
        .edges()
        .filter_by(&part, &Filter::Curve(golf_modelling_api::CurveKind::Circle))
        .expect("edges to filter")
        .highest(&part, &Axis::Z)
        .expect("edges to group");
    assert_eq!(ends.len(), 2);
    let error = part
        .fillet_varying(&ends, 0.5, 0.3)
        .expect_err("a varying fillet of a curved edge");
    assert_eq!(error.kind, ErrorKind::Unsupported, "{error}");
    assert_eq!(error.debug_record_keys, ends.debug_record_keys());
    assert_eq!(error.operation, "fillet_varying");
}

#[test]
fn the_rims_of_a_hole_round_into_tori() {
    let mut part = plate_with_hole();
    let rims = part
        .edges()
        .filter_by(&part, &Filter::Curve(golf_modelling_api::CurveKind::Circle))
        .expect("edges to filter");
    assert_eq!(rims.len(), 2);
    let version = part.part().key();
    let error = part.fillet(&rims, 0.).expect_err("zero radius");
    assert_eq!(
        (error.kind, error.debug_record_keys),
        (ErrorKind::InvalidArgument, rims.debug_record_keys())
    );
    assert_eq!(part.part().key(), version);
    let (key, _) = part.part().faces().next().expect("a face on the plate");
    let domain = part
        .part()
        .face(key)
        .expect("face")
        .domain()
        .expect("domain");
    let mut rounded = part;
    let part = rounded.snapshot();
    rounded.fillet(&rims, 0.5).expect("the rims round");
    assert!(std::sync::Arc::ptr_eq(
        &domain,
        &part
            .part()
            .face(key)
            .expect("face")
            .domain()
            .expect("domain")
    ));
    assert!(rounded.is_valid(), "{:?}", rounded.validate());
    let tori = rounded
        .faces()
        .filter_by(
            &rounded,
            &Filter::Surface(golf_modelling_api::SurfaceKind::Torus),
        )
        .expect("faces to filter");
    assert_eq!(tori.len(), 2);
    // Each torus is made from the rim it rounds.
    let record = rounded.debug_record().expect("a record");
    let mut from = tori
        .debug_record_keys()
        .iter()
        .flat_map(|t| record.sources.iter().filter(move |s| s.entity == *t))
        .map(|s| (s.part, s.from))
        .collect::<Vec<_>>();
    from.sort();
    let mut expected = rims
        .debug_record_keys()
        .into_iter()
        .map(|r| (part.part().key(), r))
        .collect::<Vec<_>>();
    expected.sort();
    assert_eq!(from, expected);
}

#[test]
fn an_open_concave_arc_keeps_untouched_entities_and_records_the_edge_it_rounds() {
    let profile = Sketch::polygon(&[
        Point2::new(2., 0.),
        Point2::new(10., 0.),
        Point2::new(10., 6.),
        Point2::new(6., 6.),
        Point2::new(6., 2.),
        Point2::new(2., 2.),
    ])
    .expect("an L profile")
    .placed_on(&Plane::XZ)
    .expect("finite plane placement");
    let part = profile.revolve(&Axis::Z, 90.).expect("a quarter turn");
    let arc = part
        .edges()
        .filter_with(&part, |e| {
            Ok(e.radius(&part)?
                .is_some_and(|r| (r - 6.).abs() <= BOX_ROUNDING)
                && (e.point_at(&part, 0.5)?.z - 2.).abs() <= BOX_ROUNDING)
        })
        .expect("the concave arc");
    assert_eq!(arc.len(), 1);
    let bottom = part
        .edges()
        .lowest(&part, &Axis::Z)
        .expect("the bottom edges");
    let mut rounded = part;
    let part = rounded.snapshot();
    rounded.fillet(&arc, 0.5).expect("the open arc rounds");
    assert!(rounded.is_valid(), "{:?}", rounded.validate());
    assert_eq!(rounded.num_solids(), 1);
    assert_eq!(
        rounded
            .debug_edge_by_record_key(&arc[0].debug_record_key())
            .expect_err("the arc was replaced")
            .kind,
        ErrorKind::NotFound
    );
    for id in bottom.debug_record_keys() {
        assert_eq!(
            rounded
                .debug_edge_by_record_key(&id)
                .expect("an untouched bottom edge")
                .debug_record_key(),
            id
        );
    }
    let tori = rounded
        .faces()
        .filter_by(
            &rounded,
            &Filter::Surface(golf_modelling_api::SurfaceKind::Torus),
        )
        .expect("faces to filter");
    assert_eq!(tori.len(), 1);
    let record = rounded.debug_record().expect("the fillet's record");
    let sources = record
        .sources
        .iter()
        .filter(|s| s.entity == tori[0].debug_record_key())
        .copied()
        .collect::<Vec<_>>();
    assert_eq!(
        sources,
        [RecordSource {
            entity: tori[0].debug_record_key(),
            part: part.part().key(),
            from: arc[0].debug_record_key(),
        }]
    );
    assert!(record.removed_keys.contains(&arc[0].debug_record_key()));
    assert_eq!(
        rounded
            .mesh(0.05, 17.)
            .expect("the blend meshes")
            .open_edges,
        Vec::<[u32; 2]>::new()
    );
}

#[test]
fn a_chamfer_of_two_equal_distances_and_a_taper_of_no_angle_are_the_plain_ones() {
    let part = Part::cuboid(1., 1., 1., None).expect("a box");
    let other = part
        .fork()
        .expect("the comparison branches before either chamfer");
    let mut equal = part;
    equal
        .chamfer_two_distances(&equal.edges()[..1], 0.1, 0.1, None)
        .expect("equal distances make a chamfer");
    let mut plain = other;
    plain
        .chamfer(&plain.edges()[..1], 0.1)
        .expect("the plain chamfer accepts independently");
    assert_eq!(equal.volume(), plain.volume());
    let square = golf_modelling_api::Sketch::rectangle(1., 1.).expect("a square");
    let flat = square.extrude_tapered(2., 0.).expect("an extrusion");
    assert_eq!(
        flat.volume(),
        square.extrude(2.).expect("an extrusion").volume()
    );
}

#[test]
fn fillets_chamfers_shells_offsets_and_drafts_give_their_closed_form_volumes() {
    // The top of the drafted box, 10 high, is drawn in by tan 5° on each side.
    let top = 10. - 20. * golf_spaces::real::tan(5f64.to_radians());
    let drafted = 10. / 3. * (100. + top * top + 10. * top);
    let part = Part::cuboid(10., 10., 10., None).expect("a box");
    let branches = (0..8)
        .map(|_| {
            part.fork()
                .expect("each operation has an independent input stream")
        })
        .collect::<Vec<_>>();
    for ((what, volume), mut part) in [
        ("fillet", 1000. - 40. + 10. * PI),
        ("chamfer", 980.),
        ("shell", 1000. - 8. * 8. * 9.),
        // The box's offset by 1 with rounded edges, up to its top, less the box.
        ("shell_outward", 500. + 20. * PI + 2. / 3. * PI),
        ("offset", 1000. + 600. + 30. * PI + 4. / 3. * PI),
        // The box from -1 to 11 in x and y and from -1 to 10 in z, less the box.
        ("shell_outward_sharp", 12. * 12. * 11. - 1000.),
        ("offset_sharp", 12. * 12. * 12.),
        ("draft", drafted),
    ]
    .into_iter()
    .zip(branches)
    {
        let vertical = part
            .edges()
            .filter_by(&part, &Filter::Parallel(Axis::Z))
            .expect("the branch has vertical edges");
        let top_face = part
            .faces()
            .highest(&part, &Axis::Z)
            .expect("the branch has a top")[0];
        let sides = part
            .faces()
            .filter_out(&part, &Filter::Parallel(Axis::Z))
            .expect("the branch has side faces");
        match what {
            "fillet" => part.fillet(&vertical, 1.).map(|edit| edit.changes),
            "chamfer" => part.chamfer(&vertical, 1.).map(|edit| edit.changes),
            "shell" => part.shell(1., core::slice::from_ref(&top_face)),
            "shell_outward" => part.shell_outward(1., core::slice::from_ref(&top_face)),
            "offset" => part.offset(1.),
            "shell_outward_sharp" => part.shell_outward_sharp(1., core::slice::from_ref(&top_face)),
            "offset_sharp" => part.offset_sharp(1.),
            "draft" => part.draft(
                &sides,
                &Plane::XY.offset(-5.).expect("finite plane placement"),
                5.,
            ),
            _ => unreachable!("the operation names are listed above"),
        }
        .expect(what);
        assert!(part.is_valid(), "{what}: {:?}", part.validate());
        let found = part.volume().expect("a closed part");
        assert!(
            near(found, volume),
            "{what}: {found} mm³, expected {volume}"
        );
    }
}

#[test]
fn colours_are_kept_on_the_part_and_its_faces() {
    const PART: Colour = Colour {
        red: 0.75,
        green: 0.5,
        blue: 0.25,
        alpha: None,
    };
    const TOP: Colour = Colour {
        red: 0.25,
        green: 0.5,
        blue: 0.25,
        alpha: Some(0.5),
    };
    let mut part = Part::cuboid(1., 2., 3., None).expect("a box");
    part.set_colour(Some(PART))
        .expect("the fixture operation accepts");
    let top = part
        .faces()
        .highest(&part, &Axis::Z)
        .expect("faces to group")
        .into_vec()
        .remove(0);
    let input_key = part.part().key();
    part.set_face_colour(&top, Some(TOP))
        .expect("a face of the part");
    assert_eq!(part.colour(), Some(PART));
    assert!(
        part.debug_face_by_record_key(&top.debug_record_key())
            .is_ok()
    );
    let current_top = part
        .faces()
        .highest(&part, &Axis::Z)
        .expect("the top remains");
    assert_eq!(
        current_top[0].debug_record_key().index,
        top.debug_record_key().index
    );
    assert_eq!(
        current_top[0].debug_record_key().version,
        top.debug_record_key().version
    );
    assert_eq!(current_top[0].colour(&part), Ok(Some(TOP)));
    let bottom = part
        .faces()
        .lowest(&part, &Axis::Z)
        .expect("faces to group");
    assert_eq!(bottom[0].colour(&part), Ok(Some(PART)));
    // The record says the face changed, from the face it was.
    let record = part
        .debug_record()
        .expect("setting a face's colour is recorded");
    assert_eq!(record.made_keys, vec![]);
    assert_eq!(record.removed_keys, vec![]);
    assert_eq!(record.changed_keys, vec![top.debug_record_key()]);
    assert!(record.sources.contains(&RecordSource {
        entity: current_top[0].debug_record_key(),
        part: input_key,
        from: top.debug_record_key(),
    }));
    let mut recoloured = part;
    recoloured
        .set_colour(Some(TOP))
        .expect("the part colour edit accepts");
    let report = recoloured
        .debug_record()
        .expect("the accepted edit has a report");
    assert_eq!(
        (
            report.made_keys,
            report.changed_keys,
            report.removed_keys,
            report.sources
        ),
        (vec![], vec![], vec![], vec![])
    );
}

#[test]
fn a_face_handle_reads_its_colour_after_an_edit_gives_the_face_a_new_key() {
    const RED: Colour = Colour {
        red: 1.,
        green: 0.,
        blue: 0.,
        alpha: None,
    };
    let mut part = Part::cuboid(1., 2., 3., None).expect("a box");
    let top = part
        .faces()
        .highest(&part, &Axis::Z)
        .expect("faces to group")
        .into_vec()
        .remove(0);
    part.set_face_colour(&top, Some(RED))
        .expect("a face of the part");
    part.mirror_by(&golf_modelling_api::Plane::XY)
        .expect("the box mirrors");
    let [now]: [_; 1] = top
        .resolve(&part)
        .expect("the top continues")
        .try_into()
        .expect("one face");
    assert_ne!(now.debug_record_key(), top.debug_record_key());
    assert_eq!(now.colour(&part), Ok(Some(RED)));
    assert_eq!(top.colour(&part), Ok(Some(RED)));
}

#[test]
fn a_mesh_follows_the_faces_within_the_chord() {
    const CHORD: f64 = 0.05;
    let part = plate_with_hole();
    let mesh = part.mesh(CHORD, 17.).expect("a mesh");
    let deviation = mesh.deviation.expect("every face meshed to the chord");
    assert!(deviation <= CHORD + OFF_FACES, "{deviation}");
    assert_eq!(mesh.triangle_face_indices.len(), mesh.triangles.len());
    let faces = part.faces();
    assert_eq!(mesh.unique_faces.len(), faces.len());
    assert!(mesh.unique_faces.iter().all(|face| faces.contains(face)));
    // A closed part's triangles meet side to side.
    assert_eq!(mesh.open_edges, Vec::<[u32; 2]>::new());
    assert!(part.converged().expect("measured"));
}

#[test]
fn primitives_record_the_entities_they_make() {
    for part in [
        Part::cuboid(1., 2., 3., None),
        Part::cylinder(1., 2., None),
        Part::cone(2., 1., 3., None),
        Part::sphere(1., None),
        Part::torus(3., 1., None),
    ] {
        let part = part.expect("a primitive");
        let made = part.debug_record().expect("a record").made_keys;
        let of_kind = |kind| {
            made.iter()
                .filter(|id| id.kind == kind)
                .copied()
                .collect::<BTreeSet<_>>()
        };
        let set = |ids: Vec<EntityId>| ids.into_iter().collect::<BTreeSet<_>>();
        assert_eq!(
            of_kind(EntityKind::Face),
            set(part.faces().debug_record_keys())
        );
        assert_eq!(
            of_kind(EntityKind::Edge),
            set(part.edges().debug_record_keys())
        );
        assert_eq!(
            of_kind(EntityKind::Vertex),
            set(part.vertices().debug_record_keys())
        );
        assert_eq!(of_kind(EntityKind::Shell).len(), 1, "{made:?}");
    }
}

#[test]
fn selections_follow_unchanged_records_through_colouring() {
    const RED: Colour = Colour {
        red: 1.,
        green: 0.,
        blue: 0.,
        alpha: None,
    };
    let part = Part::cuboid(10., 10., 10., None).expect("a box");
    let vertical = part
        .edges()
        .filter_by(&part, &Filter::Parallel(Axis::Z))
        .expect("edges to filter");
    let move_base = part
        .fork()
        .expect("the movement comparison forks before recolouring");
    let mut coloured = part;
    let part = coloured.snapshot();
    coloured
        .set_colour(Some(RED))
        .expect("the colour edit accepts");
    assert_eq!(
        coloured.edges().debug_record_keys(),
        part.edges().debug_record_keys()
    );
    let mut rounded = coloured;
    rounded
        .fillet(&vertical, 1.)
        .expect("unchanged selections survive the part colour edit");
    let top = part
        .edges()
        .highest(&part, &Axis::Z)
        .expect("the original top remains readable");
    let resolved = |edges: &[golf_modelling_api::ModellingEdge]| {
        edges
            .iter()
            .map(|edge| edge.resolve(&rounded).expect("an edge of the part").len())
            .collect::<Vec<_>>()
    };
    assert_eq!(resolved(&top), [1; 4], "the fillets trim the top edges");
    assert_eq!(
        resolved(&vertical),
        [0; 4],
        "the fillets round the edges away"
    );
    let mut moved = move_base;
    moved
        .move_by(&Location::translation(1., 0., 0.).expect("finite location"))
        .expect("the movement is rigid");
    assert_eq!(
        moved
            .fillet(&vertical, 1.)
            .expect_err("the original selections do not name the moved context")
            .kind,
        ErrorKind::WrongPart
    );
}

#[test]
fn a_part_counts_its_solids_and_not_its_voids() {
    let cube = Part::cuboid(10., 10., 10., None).expect("a cube");
    assert_eq!(cube.num_solids(), 1);
    let hollow_base = cube
        .fork()
        .expect("the void trial forks before either Boolean");
    let mut tool_base = cube
        .fork()
        .expect("the placement trial forks before either Boolean");
    let mut hollow = hollow_base;
    hollow
        .cut(&Part::cuboid(4., 4., 4., None).expect("a void"))
        .expect("a cube with a void");
    assert_eq!(hollow.num_solids(), 1);
    let mut apart = cube;
    apart
        .fuse(&{
            tool_base
                .move_by(&Location::translation(20., 0., 0.).expect("finite location"))
                .expect("the fixture operation accepts");
            tool_base
        })
        .expect("two cubes");
    assert_eq!(apart.num_solids(), 2);
}

#[test]
fn a_part_counts_its_faces_edges_and_vertices() {
    let cube = Part::cuboid(10., 10., 10., None).expect("a cube");
    assert_eq!(
        (cube.num_faces(), cube.num_edges(), cube.num_vertices()),
        (6, 12, 8)
    );
}

#[test]
fn a_part_of_one_solid_is_its_only_solid() {
    let cube = Part::cuboid(10., 10., 10., None).expect("a cube");
    let solids = cube.solids().expect("the solids");
    assert_eq!(solids.len(), 1);
    assert_eq!(
        solids[0].faces().debug_record_keys(),
        cube.faces().debug_record_keys()
    );
}

#[test]
fn each_solid_is_a_part_with_the_voids_inside_it_and_the_ids_it_had() {
    let mut part = Part::cuboid(30., 30., 30., None).expect("outer cube");
    part.cut(&Part::cuboid(20., 20., 20., None).expect("void"))
        .expect("hollow cube");
    let mut island = Part::cuboid(6., 6., 6., None).expect("island");
    island
        .cut(&Part::cuboid(2., 2., 2., None).expect("void"))
        .expect("hollow island");
    let other = Part::cuboid(
        10.,
        10.,
        10.,
        Some(&Location::translation(50., 0., 0.).expect("finite location")),
    )
    .expect("separate cube");
    part.fuse_all([&island, &other]).expect("three solids");
    let solids = part.solids().expect("the solids");
    let mut found = solids
        .iter()
        .map(|s| {
            let size = s.bounding_box().expect("a box").size();
            (s.num_solids(), s.num_faces(), size.x.round())
        })
        .collect::<Vec<_>>();
    found.sort_by(|a, b| a.partial_cmp(b).expect("finite sizes"));
    assert_eq!(found, [(1, 6, 10.), (1, 12, 6.), (1, 12, 30.)]);
    let mut ids = solids
        .iter()
        .flat_map(|s| s.faces().debug_record_keys())
        .collect::<Vec<_>>();
    let mut all = part.faces().debug_record_keys();
    ids.sort();
    all.sort();
    assert_eq!(ids, all);
}

#[test]
fn a_mirrored_part_changes_part_identity_versions_keys_and_lies_reflected() {
    let mut part = plate_with_hole();
    part.move_by(&Location::translation(4., 0., 0.).expect("finite location"))
        .expect("the fixture operation accepts");
    part.set_name("plate").expect("the part can be named");
    let mut mirrored = part;
    let part = mirrored.snapshot();
    mirrored.mirror_by(&Plane::YZ).expect("it mirrors");
    assert!(mirrored.is_valid(), "{:?}", mirrored.validate());
    assert_ne!(part.part().key(), mirrored.part().key());
    assert_eq!(
        part.faces()
            .debug_record_keys()
            .iter()
            .map(|id| (id.kind, id.index))
            .collect::<Vec<_>>(),
        mirrored
            .faces()
            .debug_record_keys()
            .iter()
            .map(|id| (id.kind, id.index))
            .collect::<Vec<_>>()
    );
    assert!(
        part.faces()
            .debug_record_keys()
            .iter()
            .zip(mirrored.faces().debug_record_keys())
            .all(|(before, after)| before.version != after.version)
    );
    assert_eq!(
        part.edges()
            .debug_record_keys()
            .iter()
            .map(|id| (id.kind, id.index))
            .collect::<Vec<_>>(),
        mirrored
            .edges()
            .debug_record_keys()
            .iter()
            .map(|id| (id.kind, id.index))
            .collect::<Vec<_>>()
    );
    assert!(
        part.edges()
            .debug_record_keys()
            .iter()
            .zip(mirrored.edges().debug_record_keys())
            .all(|(before, after)| before.version != after.version)
    );
    assert_eq!(
        part.vertices()
            .debug_record_keys()
            .iter()
            .map(|id| (id.kind, id.index))
            .collect::<Vec<_>>(),
        mirrored
            .vertices()
            .debug_record_keys()
            .iter()
            .map(|id| (id.kind, id.index))
            .collect::<Vec<_>>()
    );
    assert!(
        part.vertices()
            .debug_record_keys()
            .iter()
            .zip(mirrored.vertices().debug_record_keys())
            .all(|(before, after)| before.version != after.version)
    );
    assert_eq!(part.faces()[0], mirrored.faces()[0]);
    assert_eq!(part.edges()[0], mirrored.edges()[0]);
    assert_eq!(part.vertices()[0], mirrored.vertices()[0]);
    assert_ne!(
        part.faces()[0].debug_record_key(),
        mirrored.faces()[0].debug_record_key()
    );
    assert_eq!(mirrored.name(), Some("plate"));
    let (a, b) = (
        part.volume().expect("a volume"),
        mirrored.volume().expect("a volume"),
    );
    assert!(near(b, a), "{a} against {b}");
    let (before, after) = (
        part.bounding_box().expect("a box"),
        mirrored.bounding_box().expect("a box"),
    );
    assert!(
        (after.min.x + before.max.x).abs() <= BOX_ROUNDING
            && (after.max.x + before.min.x).abs() <= BOX_ROUNDING,
        "{before:?} {after:?}"
    );
}

/// The part from the lines `lines`, on the plane through `origin` with x axis `x` and normal
/// `z`, moved `start` along the normal, `height` high.
fn prism_on(
    origin: [f64; 3],
    x: [f64; 3],
    z: [f64; 3],
    (start, height): (f64, f64),
    lines: &[[[f64; 2]; 2]],
) -> Part {
    let plane = Plane::new(
        Point3::from_array(origin),
        Point3::from_array(x),
        Point3::from_array(z),
    )
    .expect("a plane")
    .offset(start)
    .expect("finite offset");
    let lines = lines
        .iter()
        .map(|&[[a, b], [c, d]]| SketchCurve::Line {
            start: Point2::new(a, b),
            end: Point2::new(c, d),
        })
        .collect::<Vec<_>>();
    Sketch::from_curves(&lines)
        .map(|s| s.placed_on(&plane).expect("finite plane placement"))
        .and_then(|s| s.extrude(height))
        .expect("a prism")
}

#[test]
fn a_slot_cut_from_a_prism_by_a_tool_a_hair_off_its_sloping_side_meets_a_copy() {
    // Outlines rounded to five places: the tool's end face lies on the prism's sloping side to
    // within a tenth of a microradian, and the prism's end face has the side's edge on it. The
    // edges the two make along the side's edge run along each other, and the common of the slotted
    // prism with a copy joins them, which leaves a loop that runs out along an edge and straight
    // back.
    let prism = prism_on(
        [0.; 3],
        [0., 1., 0.],
        [1., 0., 0.],
        (-30.66686, 30.66686),
        &[
            [[-28.57784, 0.], [-28.57784, 52.03376]],
            [[-52.33832, 46.96182], [-28.57784, 52.03376]],
            [[-39.44152, 5.69204], [-52.33832, 46.96182]],
            [[-28.57784, 0.], [-39.44152, 5.69204]],
        ],
    );
    let tool = prism_on(
        [0.00015, -40.45808, 49.49779],
        [1., 0., 0.],
        [0., -0.20875846, 0.97796723],
        (-33.9861, 33.9861),
        &[
            [[-23.9133, 6.76772], [23.913, 6.76772]],
            [[23.913, 6.76772], [23.913, -6.94552]],
            [[-23.9133, -6.94552], [23.913, -6.94552]],
            [[-23.9133, 6.76772], [-23.9133, -6.94552]],
        ],
    );
    let mut slotted = prism;
    slotted.cut(&tool).expect("the tool cuts");
    let tool = slotted.snapshot();
    let mut common = slotted;
    common.intersect(&tool).expect("the common with a copy");
    assert!(common.validate().is_empty());
    let volume = tool.volume().expect("a volume");
    assert!(near(common.volume().expect("a volume"), volume));
}

#[test]
fn volume_accepts_empty_parts_and_ignores_edges_unused_by_faces() {
    let empty =
        Part::from_part(golf_core::part::Part::new().expect("a new part identity is available"))
            .expect("committed part");
    assert_eq!(
        empty.volume().expect("an empty face set has zero volume"),
        0.
    );
    assert_eq!(
        empty
            .centre()
            .expect_err("an empty part has no centre")
            .kind,
        ErrorKind::InvalidArgument
    );
    let cube = Part::cuboid(1., 1., 1., None).expect("the dimensions are positive");
    let mut operation = cube.into_edit().expect("the cube is current");
    let mut batch = operation.batch().expect("the operation is editable");
    let ends = [Point3::new(2., 0., 0.), Point3::new(3., 0., 0.)].map(|point| {
        batch
            .add_vertex(point, golf_core::part::BASE_TOLERANCE)
            .expect("the tolerance is positive")
    });
    let curve = std::sync::Arc::new(golf_core::geometry::SpaceCurve::free(
        golf_core::geometry::Curve::Line(
            golf_core::geometry::Line::new(1.).expect("the length is positive"),
        ),
        golf_spaces::Rigid::new(golf_spaces::Isometry3::translation(2., 0., 0.))
            .expect("finite placement"),
    ));
    let edge = batch
        .add_placed_edge(
            &curve,
            (golf_core::geometry::Umm(0.), golf_core::geometry::Umm(1.)),
            ends,
            golf_core::part::BASE_TOLERANCE,
        )
        .expect("the endpoints exist");
    let wire = batch
        .add_shell_contents(golf_core::part::ShellInput::Wire(vec![edge]))
        .expect("wire shell");
    batch.add_wireframe(wire, None).expect("wireframe");
    batch.materialize().expect("the wire has valid references");
    let (committed, _) = operation.commit().expect("the wire and cube are complete");
    let part = Part::from_part(committed).expect("committed part");
    assert!(near(
        part.volume()
            .expect("unused edges do not open the face set"),
        1.
    ));
}

#[test]
fn placed_comparisons_leave_the_inputs_editable() {
    let mut a = Part::cuboid(10., 10., 10., None).expect("the first box constructs");
    let mut b = Part::cuboid(10., 10., 10., None).expect("the second box constructs");
    a.set_name("target").expect("name the target");
    let keys = [a.part().key(), b.part().key()];
    let mut owner = a;
    let a = owner.snapshot();
    let identity = Location::translation(0., 0., 0.).expect("finite location");
    let shift = Location::translation(5., 0., 0.).expect("finite location");
    let difference = a
        .difference_at(&identity, &b, &shift)
        .expect("difference only reads its inputs");
    let intersection = a
        .intersection_at(&identity, &b, &shift)
        .expect("intersection only reads its inputs");
    assert_eq!(
        [difference.name(), intersection.name()],
        [Some("target"); 2]
    );
    assert!(near(
        difference.volume().expect("the difference measures"),
        500.
    ));
    assert!(near(
        intersection.volume().expect("the intersection measures"),
        500.
    ));
    assert_eq!([a.part().key(), b.part().key()], keys);
    assert_ne!(difference.part().key().stream(), a.part().key().stream());
    assert_ne!(intersection.part().key().stream(), a.part().key().stream());
    owner
        .move_by(&shift)
        .expect("the first input remains editable");
    b.move_by(&shift)
        .expect("the second input remains editable");
}

#[test]
fn unchanged_selections_keep_equality_and_hash_after_part_colour_edit() {
    use std::hash::Hash;
    use std::hash::Hasher;
    let original = Part::cuboid(1., 1., 1., None).expect("the box constructs");
    let old = original.edges()[0];
    let mut coloured = original;
    coloured.set_colour(None).expect("the colour edit accepts");
    let current = coloured
        .debug_edge_by_record_key(&old.debug_record_key())
        .expect("the unchanged edge remains present");
    let hash = |edge: &golf_modelling_api::ModellingEdge| {
        let mut state = std::collections::hash_map::DefaultHasher::new();
        edge.hash(&mut state);
        state.finish()
    };
    assert_eq!((old == current, hash(&old) == hash(&current)), (true, true));
}

#[test]
fn a_part_accepts_only_a_committed_part() {
    let original = Part::cuboid(1., 1., 1., None).expect("box");
    let mut operation = original.into_edit().expect("start the edit");
    let mut batch = operation.batch().expect("batch");
    batch.set_colour(None).expect("metadata command");
    batch.materialize().expect("candidate");
    let candidate = operation.snapshot().expect("snapshot");
    assert!(Part::from_part(candidate.snapshot().expect("complete candidate")).is_err());
    let (committed, _) = operation.commit().expect("commit");
    let part = Part::from_part(committed).expect("committed part");
    let saved = Part::from_part(candidate.snapshot().expect("complete candidate"))
        .expect("committed snapshot");
    assert_eq!(part.faces()[0], saved.faces()[0]);
}

#[test]
fn a_part_and_its_retained_part_share_face_domains_across_a_face_distance() {
    use std::sync::Arc;
    let cube = Part::cuboid(1., 1., 1., None).expect("box");
    let part = Part::from_part(cube.into_part().with_empty_cache_for_test()).expect("cold box");
    let faces = part.faces();
    let domains = |part: &golf_core::part::Part| {
        part.faces()
            .map(|(key, _)| {
                part.face(key)
                    .expect("the face exists")
                    .domain()
                    .expect("the face has a domain")
            })
            .collect::<Vec<_>>()
    };
    let shared = |a: &[Arc<_>], b: &[Arc<_>]| {
        a.len() == b.len() && a.iter().zip(b).all(|(a, b)| Arc::ptr_eq(a, b))
    };
    let before = domains(part.part());
    assert!(shared(&before, &domains(&part.retained_part())));
    faces[0]
        .distance_to(&part, &faces[1], None)
        .expect("face distance");
    assert!(shared(&before, &domains(part.part())));
    assert!(shared(&before, &domains(&part.retained_part())));
}

#[test]
fn a_placed_difference_has_a_domain_for_each_face() {
    use golf_spaces::Isometry3;
    let a = Part::cuboid(10., 10., 10., None).expect("box");
    let b = Part::cuboid(10., 10., 10., None).expect("box");
    let with_domains = |part: &golf_core::part::Part| {
        part.faces()
            .filter(|(key, _)| part.face(*key).is_ok_and(|face| face.domain().is_ok()))
            .count()
    };
    let direct = golf_ops::query_boolean(
        a.part(),
        Isometry3::IDENTITY,
        b.part(),
        Isometry3::translation(5., 0., 0.),
        golf_ops::BooleanOp::Cut,
        |part, _, _| (with_domains(part), part.faces().count()),
    )
    .expect("kernel difference");
    assert_eq!(direct, (6, 6), "each of the six result faces has a domain");
    let difference = a
        .difference_at(
            &Location::translation(0., 0., 0.).expect("finite location"),
            &b,
            &Location::translation(5., 0., 0.).expect("finite location"),
        )
        .expect("placed difference");
    assert_eq!(
        (
            with_domains(difference.part()),
            difference.part().faces().count()
        ),
        direct
    );
}

#[test]
fn transfer_uses_the_current_mesh_cache_and_a_saved_group_keeps_its_geometry() {
    use golf_core::part::Level;
    use golf_modelling_api::Group;
    use golf_modelling_api::Member;
    use golf_modelling_api::export_transfer;
    use golf_modelling_api::import_transfer;

    let part = Part::cuboid(2., 3., 4., None).expect("box");
    let key = part.part().faces().next().expect("box face").0;
    let group = Group {
        name: String::new(),
        members: vec![Member::Part(std::sync::Arc::new(part.snapshot()))],
    };
    part.area().expect("the box has an area");
    let bounds = part.bounding_box().expect("original bounds");
    let write = || export_transfer(&group, 0.1, 15.).expect("export");
    write();
    assert!(part.part().holds(Level::FaceMesh, key));
    part.part()
        .face(key)
        .expect("box face")
        .domain()
        .expect("the face has a domain");
    let mut moved = part;
    moved
        .move_by(&Location::translation(10., 0., 0.).expect("finite location"))
        .expect("move");
    let retained = import_transfer(&write()).expect("read saved group");
    assert_eq!(
        retained.parts[0].bounding_box().expect("saved bounds"),
        bounds
    );
    assert_eq!(
        moved.bounding_box().expect("moved bounds").min.x,
        bounds.min.x + 10.
    );
}

#[test]
fn a_sheet_beside_a_solid_is_written_and_read_back_as_a_sheet() {
    use golf_modelling_api::Group;
    use golf_modelling_api::Member;
    use golf_modelling_api::export_transfer;
    use golf_modelling_api::import_transfer;

    let mut sheet = golf_ops::cuboid(1., 1., 1.).expect("box").0;
    sheet
        .edit(|op| {
            let (key, body) = op.part()?.bodies().next().expect("the box's body");
            let bounding = body.bounding;
            let mut batch = op.batch()?;
            let body = batch.body(key)?;
            batch.remove_body(body)?;
            let shell = batch.shell(bounding)?;
            batch.add_sheet(shell, None)?;
            batch.materialize()?;
            op.move_by(&golf_spaces::Isometry3::translation(3., 0., 0.))
        })
        .expect("the box's shell becomes a sheet");
    let mut both = golf_ops::cuboid(1., 1., 1.).expect("box").0;
    both.edit(|op| golf_ops::apply_gather(op, &[&sheet]))
        .expect("the sheet is gathered");
    let mut part = Part::from_part(both).expect("a part of a box and a sheet");
    assert_eq!((part.num_solids(), part.num_sheets()), (1, 1));
    part.set_product(&part.bodies(), &part.sheets(), &[])
        .expect("the box and the sheet make up the part");
    let group = Group {
        name: String::new(),
        members: vec![Member::Part(std::sync::Arc::new(part.snapshot()))],
    };
    let bytes = export_transfer(&group, 0.1, 15.).expect("export");
    let read = import_transfer(&bytes).expect("the file reads back");
    let counts = read
        .parts
        .iter()
        .map(|part| (part.num_solids(), part.num_sheets()))
        .collect::<Vec<_>>();
    assert_eq!(counts, [(1, 0), (0, 1)]);
    assert_eq!(
        read.parts[1].bounding_box().expect("the sheet's box").min.x,
        3.
    );
}

#[test]
fn forks_of_a_part_are_edited_apart_and_leave_it_unchanged() {
    const RED: Colour = Colour {
        red: 1.,
        green: 0.,
        blue: 0.,
        alpha: None,
    };
    let held = plate_with_hole();
    let key = held.part().key();
    let volume = held.volume().expect("the plate's volume");
    let (mut first, mut second) = (
        held.fork().expect("the first fork"),
        held.fork().expect("the second fork"),
    );
    first.set_colour(Some(RED)).expect("the first fork's edit");
    second
        .move_by(&Location::translation(5., 0., 0.).expect("finite location"))
        .expect("the second fork's edit, after the first's");
    assert_eq!(first.colour(), Some(RED));
    assert!(near(second.volume().expect("moved volume"), volume));
    assert_eq!(held.colour(), None);
    assert_eq!(held.part().key(), key);
    // A snapshot reads the version but does not edit it.
    assert!(held.snapshot().set_colour(Some(RED)).is_err());
}

#[test]
fn forks_shell_and_fillet_apart_from_their_source_and_each_other() {
    let held = Part::cuboid(10., 10., 10., None).expect("a box");
    let key = held.part().key();
    for _ in 0..2 {
        let mut fork = held.fork().expect("a fork to shell");
        let top = fork
            .faces()
            .highest(&fork, &Axis::Z)
            .expect("faces to group")
            .into_vec()
            .remove(0);
        fork.shell(1., &[top])
            .expect("a shell of each fork, in turn");
        let mut fork = held.fork().expect("a fork to fillet");
        let edges = fork.edges().into_vec();
        fork.fillet(&edges[..1], 1.)
            .expect("a fillet of each fork, in turn");
    }
    assert_eq!(held.part().key(), key);
}

#[test]
fn a_scaled_part_is_its_shape_with_every_length_times_the_factor() {
    let part = Part::cuboid(1., 2., 3., None).expect("a box");
    let scaled = part.scaled(2.).expect("the box scales");
    assert!((scaled.volume().expect("a volume") - 48.).abs() <= 1e-9 * 48.);
    let b = scaled.bounding_box().expect("a box");
    let size = b.max - b.min;
    assert!(
        (size - golf_modelling_api::Vector3::new(2., 4., 6.)).length() <= 1e-12,
        "{size:?}"
    );
    assert_eq!(
        part.scaled(0.).expect_err("no part has no size").kind,
        ErrorKind::InvalidArgument
    );
}

#[test]
fn a_chamfer_of_two_distances_takes_the_first_along_its_reference_face() {
    let mut part = Part::cuboid(10., 10., 10., None).expect("a box");
    let top = part
        .faces()
        .highest(&part, &golf_modelling_api::Axis::Z)
        .expect("the box has a top");
    let edges = top[0].edges(&part).expect("the top's edges");
    part.chamfer_two_distances(&edges, 1., 2., Some(&top[0]))
        .expect("the top bevels");
    // What stays of the top 2: a prismatoid from 8 square up top to 10 square, 9 square between.
    let kept = 2. / 6. * (64. + 100. + 4. * 81.);
    let volume = part.volume().expect("a volume");
    assert!((volume - (800. + kept)).abs() <= 1e-9 * volume, "{volume}");
    let mut part = Part::cuboid(10., 10., 10., None).expect("a box");
    let edges = part.edges();
    assert_eq!(
        part.chamfer_two_distances(&edges[..1], 1., 2., None)
            .expect_err("which face the first is along")
            .kind,
        ErrorKind::InvalidArgument
    );
}

#[test]
fn a_chamfer_by_offsets_takes_the_first_from_its_reference_face() {
    let mut part = Part::cuboid(10., 10., 10., None).expect("a box");
    let top = part
        .faces()
        .highest(&part, &golf_modelling_api::Axis::Z)
        .expect("the box has a top");
    let edges = top[0].edges(&part).expect("the top's edges");
    part.chamfer_offsets(&edges, 2., 1., Some(&top[0]))
        .expect("the top bevels");
    // 2 below the top and 1 in from the sides: the top is cut back 1 and the sides down 2, so
    // what stays of the top 2 is a prismatoid from 8 square up top to 10 square, 9 square between.
    let kept = 2. / 6. * (64. + 100. + 4. * 81.);
    let volume = part.volume().expect("a volume");
    assert!((volume - (800. + kept)).abs() <= 1e-9 * volume, "{volume}");
    let mut part = Part::cuboid(10., 10., 10., None).expect("a box");
    let edges = part.edges();
    assert_eq!(
        part.chamfer_offsets(&edges[..1], 1., 2., None)
            .expect_err("which face the first is from")
            .kind,
        ErrorKind::InvalidArgument
    );
}

#[test]
fn removing_a_holes_face_fills_it() {
    let mut plate = Part::cuboid(20., 20., 10., None).expect("a box");
    plate
        .hole(
            &[golf_modelling_api::Location::translation(0., 0., 5.).expect("finite location")],
            3.,
            None,
        )
        .expect("a hole through it");
    let bore = plate
        .faces()
        .filter_by(
            &plate,
            &golf_modelling_api::Filter::Surface(golf_modelling_api::SurfaceKind::Cylinder),
        )
        .expect("its bore");
    plate.remove_faces(&bore).expect("the hole is filled");
    let volume = plate.volume().expect("a volume");
    assert!((volume - 4000.).abs() <= 1e-9 * 4000., "{volume}");
    assert_eq!(plate.faces().len(), 6);
}

#[test]
fn closed_smooth_primitives_have_one_body_without_seam_vertices() {
    for part in [Part::sphere(2., None), Part::torus(4., 1., None)] {
        let part = part.expect("closed smooth primitive");
        assert_eq!(part.bodies().len(), 1);
        assert!(part.vertices().is_empty());
    }
}

#[test]
fn part_bounds_include_free_points_and_trimmed_curves() -> Result<(), Box<dyn std::error::Error>> {
    use golf_core::geometry::Circle;
    use golf_core::geometry::Curve;
    use golf_core::geometry::SpaceCurve;
    use golf_core::geometry::Umm;
    use golf_core::part::BASE_TOLERANCE;
    use golf_core::part::Operation;
    use golf_core::part::ShellContents;
    let at = Point3::new(12., 0., 0.);
    let mut op = Operation::construction()?;
    let mut batch = op.batch()?;
    let point = batch.add_vertex(at, BASE_TOLERANCE)?;
    let shell = batch.add_shell_contents(ShellContents::Point(point))?;
    batch.add_wireframe(shell, None)?;
    batch.materialize()?;
    let point = Part::from_part(op.commit()?.0)?;
    let bounds = point.bounding_box()?;
    assert_eq!((bounds.min, bounds.max), (at, at));

    let mut part = Part::cuboid(2., 2., 2., None)?.part().fork()?.0;
    part.edit(|op| -> Result<(), golf_core::part::OperationError> {
        let mut batch = op.batch()?;
        let point = batch.add_vertex(at, BASE_TOLERANCE)?;
        let shell = batch.add_shell_contents(ShellContents::Point(point))?;
        batch.add_wireframe(shell, None)?;
        batch.materialize()?;
        Ok(())
    })?;
    let mut part = Part::from_part(part)?;
    // The point is outside the product, the cube, until it is chosen.
    let bounds = part.bounding_box()?;
    assert!(near(bounds.min.x, -1.) && near(bounds.max.x, 1.));
    part.set_product(&part.bodies(), &[], &part.wireframes())?;
    let bounds = part.bounding_box()?;
    assert!(near(bounds.min.x, -1.) && near(bounds.max.x, 12.));

    let mut op = Operation::construction()?;
    let mut batch = op.batch()?;
    let a = batch.add_vertex(Point3::X, BASE_TOLERANCE)?;
    let b = batch.add_vertex(-Point3::X, BASE_TOLERANCE)?;
    let arc = SpaceCurve::free(
        Curve::Circle(Circle::new(1., PI)?),
        golf_spaces::Rigid::IDENTITY,
    );
    let edge = batch.add_placed_edge(&arc, (Umm(0.), Umm(PI)), [a, b], BASE_TOLERANCE)?;
    let shell = batch.add_shell_contents(ShellContents::Wire(vec![edge]))?;
    batch.add_body(shell, vec![], None)?;
    batch.materialize()?;
    let bounds = Part::from_part(op.commit()?.0)?.bounding_box()?;
    assert!(near(bounds.min.x, -1.) && near(bounds.max.x, 1.));
    assert!(near(bounds.min.y, 0.) && near(bounds.max.y, 1.));
    Ok(())
}

#[test]
fn face_colour_tracks_its_body_default_through_a_clear() -> Result<(), Box<dyn std::error::Error>> {
    let red = Colour {
        red: 1.,
        green: 0.,
        blue: 0.,
        alpha: None,
    };
    let blue = Colour {
        red: 0.,
        green: 0.,
        blue: 1.,
        alpha: None,
    };
    let green = Colour {
        red: 0.,
        green: 1.,
        blue: 0.,
        alpha: None,
    };
    let mut part = Part::cuboid(1., 1., 1., None)?.part().fork()?.0;
    for colour in [Some(blue), None] {
        let body = part.bodies().next().expect("box body").0;
        let face = part.faces().next().expect("box face").0;
        part.edit(|op| -> Result<(), golf_core::part::OperationError> {
            let mut batch = op.batch()?;
            batch.set_colour(Some(red))?;
            let body = batch.body(body)?;
            batch.set_body_colour(body, colour)?;
            let face = batch.face(face)?;
            batch.set_face_colour(face, Some(green))?;
            batch.materialize()?;
            Ok(())
        })?;
        let checked = Part::from_part(part.snapshot()?)?;
        let faces = checked.faces();
        assert_eq!(faces[0].colour(&checked)?, Some(green));
        assert_eq!(faces[1].colour(&checked)?, colour.or(Some(red)));
    }
    Ok(())
}

#[test]
fn an_exclusive_or_keeps_each_part_less_the_other() {
    /// How near an integrated volume is to its closed form.
    const VOLUME_ROUNDING: f64 = 1e-9;
    let mut a = Part::cuboid(2., 2., 2., None).expect("a cube");
    let b = Part::cuboid(
        2.,
        2.,
        2.,
        Some(&Location::translation(1., 1., 1.).expect("finite shift")),
    )
    .expect("a cube moved");
    a.exclusive_or(&b).expect("the cubes overlap");
    assert_eq!(a.solids().expect("closed solids").len(), 2);
    // vol(A) + vol(B) - 2 vol(A ∩ B).
    let expected = 8. + 8. - 2. * 1.;
    let volume = a.volume().expect("a volume");
    assert!((volume - expected).abs() <= VOLUME_ROUNDING * expected);
}

#[test]
fn pieces_give_each_part_less_the_other_and_what_they_share_with_their_shared_faces() {
    /// How near an integrated volume is to its closed form.
    const VOLUME_ROUNDING: f64 = 1e-9;
    let a = Part::cuboid(2., 2., 2., None).expect("a cube");
    let b = Part::cuboid(
        2.,
        2.,
        2.,
        Some(&Location::translation(1., 1., 1.).expect("finite shift")),
    )
    .expect("a cube moved");
    let pieces = a.pieces(&b).expect("the cubes overlap");
    let flags = pieces
        .pieces
        .iter()
        .map(|piece| (piece.in_target, piece.in_tool))
        .collect::<Vec<_>>();
    assert_eq!(flags, [(true, false), (true, true), (false, true)]);
    assert_eq!(pieces.part.num_solids(), 3);
    // The union's volume, 8 + 8 - 1.
    let volume = pieces.part.volume().expect("a volume");
    assert!((volume - 15.).abs() <= VOLUME_ROUNDING * 15.);
    assert_eq!(pieces.shared.len(), 6);
    // Each shared face is a side of the shared unit cube.
    for face in pieces.shared.iter().flat_map(|pair| [pair.a, pair.b]) {
        let area = face.area(&pieces.part).expect("a face of the pieces' part");
        assert!((area - 1.).abs() <= VOLUME_ROUNDING);
    }
    // Each input is unchanged.
    assert_eq!(a.num_solids(), 1);
    assert_eq!(b.num_solids(), 1);
}

#[test]
fn a_box_top_extruded_and_an_edge_revolved_add_a_solid_and_a_quarter_disk() {
    /// How near an integrated volume or area is to its closed form.
    const ROUNDING: f64 = 1e-9;
    let corner = Location::translation(5., 5., 5.).expect("finite shift");
    let cube = Part::cuboid(10., 10., 10., Some(&corner)).expect("a cube from the origin");
    let top = top_of(&cube);
    let pieces = cube
        .extrude_entities(&[top], &[], &[], Vector3::Z, 5.)
        .expect("the top sweeps a prism");
    assert_eq!(pieces.part.num_solids(), 2);
    assert_eq!(pieces.shared.len(), 1);
    let volume = pieces.part.volume().expect("a volume");
    assert!((volume - 1500.).abs() <= ROUNDING * 1500.);
    // The top edge along y at x = 0 turned a quarter about z sweeps a quarter disk at x < 0.
    let edge = cube
        .edges()
        .iter()
        .copied()
        .find(|edge| {
            let [a, b] = edge.ends(&cube).expect("an edge's ends");
            let on = |p: &Point3| p.x.abs() <= ROUNDING && (p.z - 10.).abs() <= ROUNDING;
            on(&a) && on(&b) && (a.y - b.y).abs() > 1.
        })
        .expect("the edge");
    let pieces = cube
        .revolve_entities(&[], &[edge], &[], &Axis::Z, 90.)
        .expect("the edge sweeps a quarter disk");
    assert_eq!(pieces.part.num_sheets(), 1);
    let area = pieces.part.area().expect("an area");
    assert!((area - 600.).abs() <= ROUNDING * 600.);
    let disk = pieces.part.sheets()[0];
    let area = disk.area(&pieces.part).expect("the disk's area");
    let expected = 25. * PI;
    assert!((area - expected).abs() <= ROUNDING * expected);
}

#[test]
fn pieces_by_a_sheet_are_the_halves_it_cuts_and_the_sheet_outside() {
    let cube = Part::cuboid(10., 10., 10., None).expect("a cube");
    let square = Sketch::rectangle(20., 20.)
        .and_then(|s| s.face())
        .expect("a square sheet through the cube's middle");
    let pieces = cube.pieces(&square).expect("the sheet cuts the cube");
    assert!(pieces.part.is_valid());
    let flags = pieces
        .pieces
        .iter()
        .map(|piece| (piece.in_target, piece.in_tool))
        .collect::<Vec<_>>();
    assert_eq!(flags, [(true, false); 2]);
    assert_eq!(pieces.part.num_solids(), 2);
    let volume = pieces.part.volume().expect("a volume");
    assert!((volume - 1000.).abs() <= INTEGRATED * 1000.);
    assert_eq!(pieces.shared.len(), 1);
    let [ring] = pieces.sheets[..] else {
        panic!("one sheet outside the cube");
    };
    let area = ring
        .area(&pieces.part)
        .expect("a sheet of the pieces' part");
    assert!((area - 300.).abs() <= INTEGRATED * 300.);
}

#[test]
fn a_cookie_cut_keeps_the_parts_faces_its_boolean_keeps_as_sheets() {
    // Cubes of side 2 sharing a cube of side 1 at a corner.
    let tool = Part::cuboid(
        2.,
        2.,
        2.,
        Some(&Location::translation(1., 1., 1.).expect("finite shift")),
    )
    .expect("a cube moved");
    let cases = [
        // Three whole faces, and three less a unit square.
        (golf_modelling_api::Combine::Cut, 21.),
        (golf_modelling_api::Combine::Fuse, 21.),
        // The three unit squares inside the tool.
        (golf_modelling_api::Combine::Intersect, 3.),
    ];
    for (op, expected) in cases {
        let mut part = Part::cuboid(2., 2., 2., None).expect("a cube");
        let cut = part.cookie_cut(&tool, op).expect("the cubes overlap");
        let sheets = cut.sheets;
        assert_eq!(cut.changes.created.sheets, sheets);
        assert_eq!(cut.changes.removed.bodies.len(), 1);
        assert_eq!(sheets.len(), 1);
        assert_eq!((part.num_solids(), part.num_sheets()), (0, 1));
        assert!(!sheets[0].is_closed(&part).expect("a sheet of the part"));
        let area = part.area().expect("an area");
        assert!((area - expected).abs() <= INTEGRATED * expected, "{op:?}");
    }
}

fn top_of(part: &Part) -> golf_modelling_api::ModellingFace {
    part.faces()
        .highest(part, &Axis::Z)
        .expect("its top")
        .iter()
        .next()
        .copied()
        .expect("one top")
}

#[test]
fn a_box_top_split_by_a_sketch_has_three_faces_whose_areas_add_up() {
    let mut part = Part::cuboid(10., 20., 30., None).expect("a box");
    let top = top_of(&part);
    // The rectangle's long sides cross the top; its short sides are outside it.
    let sketch = Sketch::rectangle(4., 40.)
        .and_then(|s| s.moved(&Location::translation(0., 0., 15.)?))
        .expect("a placed rectangle");
    part.split_face(&top, &sketch).expect("the top splits");
    assert!(part.is_valid());
    assert_eq!(part.faces().len(), 8);
    let mut areas = part
        .faces()
        .highest(&part, &Axis::Z)
        .expect("the top's pieces")
        .iter()
        .map(|f| f.area(&part).expect("an area"))
        .collect::<Vec<_>>();
    areas.sort_by(f64::total_cmp);
    assert_eq!(areas.len(), 3);
    let expected = [60., 60., 80.];
    assert!(
        areas.iter().zip(expected).all(|(&a, e)| near(a, e)),
        "{areas:?}"
    );
}

#[test]
fn a_sketch_off_the_face_does_not_split_it() {
    let mut part = Part::cuboid(10., 20., 30., None).expect("a box");
    let top = top_of(&part);
    let sketch = Sketch::rectangle(4., 40.).expect("a rectangle");
    let error = part
        .split_face(&top, &sketch)
        .expect_err("the sketch is below the top");
    assert_eq!(error.kind, ErrorKind::InvalidArgument);
    assert_eq!(part.faces().len(), 6);
}

#[test]
fn a_box_imprinted_by_an_overlapping_box_names_its_new_edges_and_faces() {
    let mut part = Part::cuboid(10., 20., 30., None).expect("a box");
    let at = Location::translation(5., 5., 5.).expect("a move");
    let other = Part::cuboid(10., 20., 30., Some(&at)).expect("a box");
    let made = part.imprint(&other).expect("the box imprints");
    assert!(part.is_valid());
    assert_eq!(
        [part.num_faces(), part.num_edges(), part.num_vertices()],
        [9, 21, 14]
    );
    assert!(near(part.volume().expect("a volume"), 6000.));
    assert_eq!(made.edges.len(), 6);
    assert_eq!(made.faces.len(), 6);
    // The faces named are the part's: their areas add up to those of the three faces cut.
    let total = made
        .faces
        .iter()
        .map(|f| f.area(&part).expect("an area"))
        .sum::<f64>();
    assert!(near(total, 10. * 20. + 10. * 30. + 20. * 30.), "{total}");
    assert_eq!(other.num_faces(), 6);
}

/// A 40 by 40 square sheet about the z axis at height `z`; a centred box is cut through its
/// middle at 0.
fn sheet_at(z: f64) -> Part {
    let at = Location::translation(0., 0., z).expect("a move");
    Sketch::rectangle(40., 40.)
        .and_then(|s| s.face())
        .and_then(|sheet| sheet.placed_at(&[at]))
        .expect("a sheet")
        .remove(0)
}

#[test]
fn a_box_imprinted_by_a_sheet_through_it_has_its_sides_cut_in_two() {
    let mut part = Part::cuboid(10., 20., 30., None).expect("a box");
    let made = part.imprint(&sheet_at(0.)).expect("the sheet imprints");
    assert!(part.is_valid(), "{:?}", part.validate());
    assert_eq!(
        [part.num_faces(), part.num_edges(), part.num_vertices()],
        [10, 20, 12]
    );
    assert!(near(part.volume().expect("a volume"), 6000.));
    assert_eq!(made.edges.len(), 4);
    assert_eq!(made.faces.len(), 8);
}

#[test]
fn a_sheet_imprinted_by_a_box_has_the_box_s_outline_and_its_area() {
    let mut sheet = sheet_at(0.);
    let other = Part::cuboid(10., 20., 30., None).expect("a box");
    let made = sheet.imprint(&other).expect("the box imprints");
    assert!(sheet.is_valid(), "{:?}", sheet.validate());
    assert_eq!((sheet.num_solids(), sheet.num_sheets()), (0, 1));
    assert_eq!(sheet.num_faces(), 2);
    assert_eq!(made.edges.len(), 4);
    assert!(near(sheet.area().expect("an area"), 1600.));
}

#[test]
fn a_sketch_projected_onto_a_box_splits_the_top_it_meets_first_and_the_box_stays_closed() {
    let mut part = Part::cuboid(10., 20., 30., None).expect("a box");
    // Above the box; the rectangle's long sides project across the top, its short sides miss it.
    let sketch = Sketch::rectangle(4., 40.)
        .and_then(|s| s.moved(&Location::translation(0., 0., 40.)?))
        .expect("a placed rectangle");
    part.project(&sketch).expect("the sketch projects");
    assert!(part.is_valid());
    assert_eq!(part.num_solids(), 1);
    assert_eq!(part.faces().len(), 8);
    let mut areas = part
        .faces()
        .highest(&part, &Axis::Z)
        .expect("the top's pieces")
        .iter()
        .map(|f| f.area(&part).expect("an area"))
        .collect::<Vec<_>>();
    areas.sort_by(f64::total_cmp);
    let expected = [60., 60., 80.];
    assert_eq!(areas.len(), 3);
    assert!(
        areas.iter().zip(expected).all(|(&a, e)| near(a, e)),
        "{areas:?}"
    );
}

#[test]
fn projecting_a_sketch_that_lands_on_no_face_is_refused() {
    let mut part = Part::cuboid(10., 20., 30., None).expect("a box");
    let sketch = Sketch::rectangle(4., 4.)
        .and_then(|s| s.moved(&Location::translation(50., 0., 40.)?))
        .expect("a placed square");
    let error = part
        .project(&sketch)
        .expect_err("the square is beside the box");
    assert_eq!(error.kind, ErrorKind::InvalidArgument);
    assert_eq!(
        error.message,
        "invalid input: the sketch's projection lands on no face"
    );
    assert!(part.is_valid());
    assert_eq!(part.faces().len(), 6);
}

#[test]
fn a_sheet_trimmed_by_a_sketch_keeps_the_side_with_the_point() {
    let solid = Part::cuboid(10., 20., 30., None).expect("a box");
    let top = top_of(&solid);
    let sheet_part =
        golf_modelling_api::ModellingSheet::from_faces(&solid, &[top]).expect("the top as a sheet");
    let sketch = Sketch::rectangle(4., 40.)
        .and_then(|s| s.moved(&Location::translation(0., 0., 40.)?))
        .expect("a placed rectangle");
    for (keep, area) in [
        (Point3::new(0., 0., 15.), 80.),
        (Point3::new(4., 0., 15.), 60.),
    ] {
        let mut part = sheet_part.fork().expect("the part forks");
        let sheet = part.sheets()[0];
        let kept = sheet
            .trim(&mut part, &sketch, keep)
            .expect("the sheet trims")
            .sheets;
        assert!(part.is_valid());
        assert_eq!(kept.len(), 1);
        assert_eq!(part.num_sheets(), 1);
        let found = kept[0].area(&part).expect("an area");
        assert!(near(found, area), "{found}, not {area}");
    }
}

#[test]
fn trimming_a_sheet_by_a_sketch_that_misses_it_is_refused() {
    let solid = Part::cuboid(10., 20., 30., None).expect("a box");
    let mut part =
        golf_modelling_api::ModellingSheet::from_faces(&solid, &[top_of(&solid)]).expect("a sheet");
    let sketch = Sketch::rectangle(4., 4.)
        .and_then(|s| s.moved(&Location::translation(50., 0., 40.)?))
        .expect("a placed square");
    let sheet = part.sheets()[0];
    let error = sheet
        .trim(&mut part, &sketch, Point3::ZERO)
        .expect_err("the square is beside the sheet");
    assert_eq!(error.kind, ErrorKind::InvalidArgument);
    assert_eq!(part.faces().len(), 1);
}

#[test]
fn a_varying_fillet_starts_at_the_edges_start() {
    let mut part = Part::cuboid(10., 10., 10., None).expect("a box");
    let edge = part.edges()[0];
    let [start, end] = edge.ends(&part).expect("the edge's ends");
    part.fillet_varying(&[edge], 1., 3.)
        .expect("the edge rounds");
    let points = part
        .vertices()
        .iter()
        .map(|v| v.point(&part).expect("a vertex's point"))
        .collect::<Vec<_>>();
    // Where the fillet meets each face, its radius back from the edge's vertex.
    let at = |from: Point3, r: f64| {
        points
            .iter()
            .filter(|p| ((**p - from).length() - r).abs() <= BOX_ROUNDING)
            .count()
    };
    assert_eq!((at(start, 1.), at(end, 3.)), (2, 2));
    let error = part
        .fillet_varying(&part.edges()[..1], 1., -1.)
        .expect_err("a negative radius");
    assert_eq!(error.kind, ErrorKind::InvalidArgument);
}

#[test]
fn a_fillet_law_starts_at_the_edges_start() {
    let mut part = Part::cuboid(10., 10., 10., None).expect("a box");
    let edge = part.edges()[0];
    let [start, end] = edge.ends(&part).expect("the edge's ends");
    part.fillet_law(&[edge], &[0., 0., 0., 1., 1., 1.], &[1., 2., 3.])
        .expect("the edge rounds");
    assert_eq!(part.faces().len(), 7);
    let points = part
        .vertices()
        .iter()
        .map(|v| v.point(&part).expect("a vertex's point"))
        .collect::<Vec<_>>();
    // Where the fillet meets each face, its radius back from the edge's vertex.
    let at = |from: Point3, r: f64| {
        points
            .iter()
            .filter(|p| ((**p - from).length() - r).abs() <= BOX_ROUNDING)
            .count()
    };
    assert_eq!((at(start, 1.), at(end, 3.)), (2, 2));
    let error = part
        .fillet_law(&part.edges()[..1], &[0., 1.], &[1.])
        .expect_err("a law of degree 0");
    assert_eq!(error.kind, ErrorKind::InvalidArgument);
}

#[test]
fn a_chamfer_law_takes_the_volume_of_its_setbacks() {
    let mut part = Part::cuboid(10., 10., 10., None).expect("a box");
    let edge = part.edges()[0];
    part.chamfer_law(&[edge], &[0., 0., 1., 1.], &[1., 3.])
        .expect("the edge bevels");
    // Each slice loses half the square of its setback, which goes from 1 to 3 along 10.
    let lost = 10. * (1. + 3. + 9.) / 3. / 2.;
    let volume = part.volume().expect("a solid");
    assert!(
        (volume - (1000. - lost)).abs() <= INTEGRATED * 1000.,
        "the volume is {volume}"
    );
}
