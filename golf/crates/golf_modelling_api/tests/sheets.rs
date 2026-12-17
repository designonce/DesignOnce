/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! CONTRACT.md, Sheets and wireframes: handles, their queries, `into_sheet`,
//! `ModellingSheet::from_faces`, `Part::sew`, `Part::sew_limited`, `Part::sew_solid`, `ModellingSheet::into_solid`,
//! Booleans of sheets in one plane, and `Part::fillet_between`.

use golf_modelling_api::Axis;
use golf_modelling_api::Colour;
use golf_modelling_api::CompareOptions;
use golf_modelling_api::ErrorKind;
use golf_modelling_api::FilletArc;
use golf_modelling_api::FilletSection;
use golf_modelling_api::FilletSide;
use golf_modelling_api::Filter;
use golf_modelling_api::Location;
use golf_modelling_api::ModellingEdge;
use golf_modelling_api::ModellingFace;
use golf_modelling_api::ModellingSheet;
use golf_modelling_api::Part;
use golf_modelling_api::Path;
use golf_modelling_api::Plane;
use golf_modelling_api::Point2;
use golf_modelling_api::Point3;
use golf_modelling_api::Sketch;
use golf_modelling_api::SketchCurve;
use golf_modelling_api::SurfaceKind;
use golf_modelling_api::Tolerance;
use golf_modelling_api::Vector3;

/// How near, relative to its closed form, an integrated area must be.
const INTEGRATED: f64 = 1e-9;
/// How far a refined bounding box may be from its closed form, in millimetres.
const BOX_ROUNDING: f64 = 1e-9;

fn near(found: f64, expected: f64) -> bool {
    (found - expected).abs() <= INTEGRATED * expected.abs().max(1.)
}

fn near_point(found: Point3, expected: Point3) -> bool {
    (found - expected).abs().max_element() <= BOX_ROUNDING
}

#[test]
fn a_body_turned_into_a_sheet_is_listed_and_measured_as_one()
-> Result<(), Box<dyn std::error::Error>> {
    let at = Location::translation(10., 0., 0.)?;
    let mut part = Part::cuboid(2., 3., 4., Some(&at))?;
    let body = part.bodies()[0];
    let converted = body.into_sheet(&mut part)?;
    assert_eq!(converted.changes.removed.bodies, vec![body]);
    let sheets = converted.sheets;
    assert_eq!(part.sheets(), sheets);
    assert_eq!(
        (part.num_solids(), part.num_sheets(), part.bodies().len()),
        (0, 1, 0)
    );
    let sheet = sheets[0];
    assert_eq!(
        part.debug_sheet_by_record_key(&sheet.debug_record_key())?,
        sheet
    );
    assert_eq!(
        part.debug_body_by_record_key(&body.debug_record_key())
            .map_err(|e| e.kind),
        Err(ErrorKind::NotFound)
    );
    assert_eq!(
        (
            sheet.faces(&part)?.len(),
            sheet.edges(&part)?.len(),
            sheet.vertices(&part)?.len()
        ),
        (6, 12, 8)
    );
    assert_eq!(
        sheet.faces(&part)?.debug_record_keys(),
        part.faces().debug_record_keys()
    );
    assert!(near(sheet.area(&part)?, 52.));
    assert!(sheet.is_closed(&part)?);
    assert_eq!(sheet.colour(&part)?, None);
    let bounds = sheet.bounding_box(&part)?;
    assert!(near_point(bounds.min, Point3::new(9., -1.5, -2.)));
    assert!(near_point(bounds.max, Point3::new(11., 1.5, 2.)));

    let placed = sheet.placement(&part)?;
    let up = Location::translation(0., 0., 5.)?;
    let moved = sheet.move_by(&mut part, &up)?;
    assert_eq!(moved.placement(&part)?, (up * placed)?);
    assert_eq!(part.sheets(), [moved]);
    assert_eq!(sheet, moved);
    assert_eq!(
        sheet.faces(&part)?.debug_record_keys(),
        moved.faces(&part)?.debug_record_keys()
    );
    let bounds = moved.bounding_box(&part)?;
    assert!(near_point(bounds.min, Point3::new(9., -1.5, 3.)));
    Ok(())
}

#[test]
fn faces_copied_into_sheets_make_a_new_part_and_leave_theirs()
-> Result<(), Box<dyn std::error::Error>> {
    let part = Part::cuboid(2., 2., 2., None)?;
    let faces = part.faces();
    let open = ModellingSheet::from_faces(&part, &faces[..5])?;
    assert_eq!((open.num_solids(), open.num_sheets()), (0, 1));
    let sheet = open.sheets()[0];
    assert!(!sheet.is_closed(&open)?);
    assert_eq!(
        sheet.faces(&open)?.debug_record_keys(),
        faces[..5]
            .iter()
            .map(|f| f.debug_record_key())
            .collect::<Vec<_>>()
    );
    assert!(near(sheet.area(&open)?, 20.));
    assert_eq!(open.validate(), []);
    assert_eq!((part.num_solids(), part.num_faces()), (1, 6));

    let ends = faces.filter_by(&part, &Filter::Parallel(Axis::Z))?;
    let apart = ModellingSheet::from_faces(&part, &ends)?;
    assert_eq!(apart.num_sheets(), 2);
    for sheet in apart.sheets() {
        assert!(near(sheet.area(&apart)?, 4.));
    }

    let other = Part::cuboid(1., 1., 1., None)?;
    assert_eq!(
        [
            ModellingSheet::from_faces(&part, &[]),
            ModellingSheet::from_faces(&part, &other.faces()[..1]),
        ]
        .map(|refused| refused.map(|_| ()).map_err(|e| e.kind)),
        [Err(ErrorKind::InvalidArgument), Err(ErrorKind::WrongPart)]
    );
    Ok(())
}

#[test]
fn a_wireframe_gives_its_point_colour_and_box() -> Result<(), Box<dyn std::error::Error>> {
    use golf_core::part::BASE_TOLERANCE;
    use golf_core::part::Operation;
    use golf_core::part::ShellContents;
    const RED: Colour = Colour {
        red: 1.,
        green: 0.,
        blue: 0.,
        alpha: None,
    };
    let at = Point3::new(12., 0., 0.);
    let mut op = Operation::construction()?;
    let mut batch = op.batch()?;
    let point = batch.add_vertex(at, BASE_TOLERANCE)?;
    let shell = batch.add_shell_contents(ShellContents::Point(point))?;
    batch.add_wireframe(shell, Some(RED))?;
    batch.materialize()?;
    let part = Part::from_part(op.commit()?.0)?;
    assert_eq!((part.num_wireframes(), part.sheets().len()), (1, 0));
    let wireframe = part.wireframes()[0];
    assert_eq!(
        part.debug_wireframe_by_record_key(&wireframe.debug_record_key())?,
        wireframe
    );
    assert_eq!(
        (
            wireframe.edges(&part)?.len(),
            wireframe.vertices(&part)?.len()
        ),
        (0, 1)
    );
    assert_eq!(wireframe.vertices(&part)?[0].point(&part)?, at);
    assert_eq!(wireframe.colour(&part)?, Some(RED));
    let bounds = wireframe.bounding_box(&part)?;
    assert_eq!((bounds.min, bounds.max), (at, at));
    assert_eq!(wireframe.placement(&part)?, Location::IDENTITY);
    Ok(())
}

fn arc_wireframe() -> Result<Part, Box<dyn std::error::Error>> {
    use golf_core::geometry::Circle;
    use golf_core::geometry::Curve;
    use golf_core::geometry::SpaceCurve;
    use golf_core::geometry::Umm;
    use golf_core::part::BASE_TOLERANCE;
    use golf_core::part::Operation;
    use golf_core::part::ShellContents;
    let mut op = Operation::construction()?;
    let mut batch = op.batch()?;
    let a = batch.add_vertex(Point3::X, BASE_TOLERANCE)?;
    let b = batch.add_vertex(-Point3::X, BASE_TOLERANCE)?;
    let arc = SpaceCurve::free(
        Curve::Circle(Circle::new(1., core::f64::consts::PI)?),
        golf_spaces::Rigid::IDENTITY,
    );
    let edge = batch.add_placed_edge(
        &arc,
        (Umm(0.), Umm(core::f64::consts::PI)),
        [a, b],
        BASE_TOLERANCE,
    )?;
    let shell = batch.add_shell_contents(ShellContents::Wire(vec![edge]))?;
    batch.add_wireframe(shell, None)?;
    batch.materialize()?;
    Ok(Part::from_part(op.commit()?.0)?)
}

/// Each edge of `part` as whether it is a boundary and whether it is free.
fn boundary_and_free(part: &Part) -> Result<Vec<(bool, bool)>, golf_modelling_api::ModelError> {
    part.edges()
        .iter()
        .map(|e| Ok((e.is_boundary(part)?, e.is_free(part)?)))
        .collect()
}

#[test]
fn a_sheet_s_edges_along_its_opening_are_boundaries_and_a_wire_s_edge_is_free()
-> Result<(), Box<dyn std::error::Error>> {
    let part = Part::cuboid(2., 2., 2., None)?;
    assert_eq!(boundary_and_free(&part)?, vec![(false, false); 12]);

    let faces = part.faces();
    let missing = faces[5];
    let open = ModellingSheet::from_faces(&part, &faces[..5])?;
    let around_opening = missing
        .edges(&part)?
        .iter()
        .map(|e| e.debug_record_key())
        .collect::<Vec<_>>();
    let expected = open
        .edges()
        .iter()
        .map(|e| (around_opening.contains(&e.debug_record_key()), false))
        .collect::<Vec<_>>();
    assert_eq!(expected.iter().filter(|(boundary, _)| *boundary).count(), 4);
    assert_eq!(boundary_and_free(&open)?, expected);

    let wire = arc_wireframe()?;
    assert_eq!(boundary_and_free(&wire)?, vec![(false, true)]);
    Ok(())
}

#[test]
fn a_wireframe_of_an_edge_gives_the_box_round_it_and_moves()
-> Result<(), Box<dyn std::error::Error>> {
    let mut part = arc_wireframe()?;
    let wireframe = part.wireframes()[0];
    assert_eq!(
        (
            wireframe.edges(&part)?.len(),
            wireframe.vertices(&part)?.len()
        ),
        (1, 2)
    );
    let bounds = wireframe.bounding_box(&part)?;
    assert!(
        near_point(bounds.min, Point3::new(-1., 0., 0.)),
        "{bounds:?}"
    );
    assert!(
        near_point(bounds.max, Point3::new(1., 1., 0.)),
        "{bounds:?}"
    );

    let up = Location::translation(0., 0., 5.)?;
    let moved = wireframe.move_by(&mut part, &up)?;
    assert_eq!(moved.placement(&part)?, up);
    assert_eq!(part.wireframes(), [moved]);
    assert_eq!(
        wireframe.edges(&part)?.debug_record_keys(),
        moved.edges(&part)?.debug_record_keys()
    );
    let bounds = moved.bounding_box(&part)?;
    assert!(
        near_point(bounds.min, Point3::new(-1., 0., 5.)),
        "{bounds:?}"
    );
    assert!(
        near_point(bounds.max, Point3::new(1., 1., 5.)),
        "{bounds:?}"
    );
    Ok(())
}

#[test]
fn a_sheet_s_queries_name_themselves_in_its_errors() -> Result<(), Box<dyn std::error::Error>> {
    let mut part = Part::cuboid(2., 2., 2., None)?;
    let body = part.bodies()[0];
    let sheet = body.into_sheet(&mut part)?.sheets[0];
    let other = Part::cuboid(1., 1., 1., None)?;
    let queries = |part: &Part| {
        [
            sheet.faces(part).map(|_| ()),
            sheet.edges(part).map(|_| ()),
            sheet.vertices(part).map(|_| ()),
            sheet.area(part).map(|_| ()),
            sheet.bounding_box(part).map(|_| ()),
            sheet.is_closed(part).map(|_| ()),
            sheet.placement(part).map(|_| ()),
            sheet.colour(part).map(|_| ()),
        ]
        .map(|found| found.map_err(|e| (e.kind, e.operation, e.debug_record_keys)))
    };
    let names = [
        "faces",
        "edges",
        "vertices",
        "area",
        "bounding_box",
        "is_closed",
        "placement",
        "colour",
    ];
    assert_eq!(
        queries(&other),
        names.map(|name| Err((ErrorKind::WrongPart, name, vec![sheet.debug_record_key()])))
    );
    sheet.move_by(&mut part, &Location::translation(1., 0., 0.)?)?;
    sheet.into_solid(&mut part, SEWING)?;
    assert_eq!(
        queries(&part),
        names.map(|name| Err((ErrorKind::NotFound, name, vec![sheet.debug_record_key()])))
    );
    Ok(())
}

#[test]
fn handles_read_before_an_unrelated_edit_equal_those_read_after()
-> Result<(), Box<dyn std::error::Error>> {
    use std::collections::HashSet;
    let mut part = Part::cuboid(2., 2., 2., None)?;
    let body = part.bodies()[0];
    part.set_name("named")?;
    let after = part.bodies()[0];
    assert_eq!(after, body);
    assert!(HashSet::from([body]).contains(&after));

    let body = part.bodies()[0];
    let sheet = body.into_sheet(&mut part)?.sheets[0];
    let read_at = part.part().key();
    part.set_name("renamed")?;
    assert_ne!(part.part().key(), read_at);
    let after = part.sheets()[0];
    assert_eq!(after, sheet);
    assert!(HashSet::from([sheet]).contains(&after));

    let mut part = arc_wireframe()?;
    let wireframe = part.wireframes()[0];
    part.set_name("renamed")?;
    let after = part.wireframes()[0];
    assert_eq!(after, wireframe);
    assert!(HashSet::from([wireframe]).contains(&after));
    Ok(())
}

#[test]
fn faces_copied_into_sheets_keep_the_part_s_name() -> Result<(), Box<dyn std::error::Error>> {
    let mut part = Part::cuboid(2., 2., 2., None)?;
    part.set_name("plate")?;
    let copy = ModellingSheet::from_faces(&part, &part.faces()[..2])?;
    assert_eq!(copy.name(), Some("plate"));
    Ok(())
}

#[test]
fn a_closed_sheet_has_a_closed_mesh_and_only_open_sheets_keep_one_from_being_closed()
-> Result<(), Box<dyn std::error::Error>> {
    let mut part = Part::cuboid(2., 2., 2., None)?;
    let body = part.bodies()[0];
    body.into_sheet(&mut part)?;
    part.closed_mesh(0.1, 15.)?;

    let mut cubes = Part::cuboid(2., 2., 2., None)?;
    let mut other = Part::cuboid(2., 2., 2., None)?;
    other.move_by(&Location::translation(10., 0., 0.)?)?;
    cubes.fuse(&other)?;
    let faces = cubes.faces();
    let (near_faces, far_faces) = faces
        .iter()
        .map(|face| Ok((*face, face.bounding_box(&cubes)?.max.x < 5.)))
        .collect::<Result<Vec<_>, golf_modelling_api::ModelError>>()?
        .into_iter()
        .partition::<Vec<_>, _>(|&(_, near)| near);
    assert_eq!((near_faces.len(), far_faces.len()), (6, 6));
    let chosen = near_faces
        .iter()
        .chain(&far_faces[..5])
        .map(|&(face, _)| face)
        .collect::<Vec<_>>();
    let sheets = ModellingSheet::from_faces(&cubes, &chosen)?;
    let closed = sheets
        .sheets()
        .iter()
        .map(|sheet| sheet.is_closed(&sheets))
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(closed, [true, false]);
    let refused = sheets
        .closed_mesh(0.1, 15.)
        .expect_err("the open sheet has free edges");
    assert_eq!(
        (refused.kind, refused.debug_record_keys),
        (
            ErrorKind::Failed,
            vec![sheets.sheets()[1].debug_record_key()]
        )
    );
    Ok(())
}

/// The sewing tolerance of the tests below, in millimetres.
const SEWING: f64 = 1e-3;

/// Each of the first `count` faces of a 2 by 3 by 4 box, in a part of its own.
fn box_faces(count: usize) -> Result<Vec<Part>, Box<dyn std::error::Error>> {
    let cuboid = Part::cuboid(2., 3., 4., None)?;
    Ok(cuboid
        .faces()
        .iter()
        .take(count)
        .map(|face| ModellingSheet::from_faces(&cuboid, &[*face]))
        .collect::<Result<Vec<_>, _>>()?)
}

#[test]
fn the_faces_of_a_box_sew_into_a_sheet_or_a_solid_of_its_volume()
-> Result<(), Box<dyn std::error::Error>> {
    let faces = box_faces(6)?;
    let parts = faces.iter().collect::<Vec<_>>();
    let sheet = Part::sew(&parts, SEWING)?;
    assert_eq!((sheet.num_solids(), sheet.num_sheets()), (0, 1));
    assert!(sheet.sheets()[0].is_closed(&sheet)?);
    let solid = Part::sew_solid(&parts, SEWING)?;
    assert_eq!((solid.num_solids(), solid.num_sheets()), (1, 0));
    assert!(near(solid.volume()?, 24.));
    Ok(())
}

#[test]
fn sewing_an_open_set_into_a_solid_is_opened_with_the_sheet()
-> Result<(), Box<dyn std::error::Error>> {
    let faces = box_faces(5)?;
    let parts = faces.iter().collect::<Vec<_>>();
    let error = Part::sew_solid(&parts, SEWING).expect_err("five faces of a box do not close");
    assert_eq!(error.kind, ErrorKind::Opened);
    let opened = error.opened.expect("an opened result");
    assert_eq!(opened.sheets.len(), 1);
    assert_eq!(opened.part.sheets(), opened.sheets);
    assert_eq!(opened.sheets[0].faces(&opened.part)?.len(), 5);
    Ok(())
}

#[test]
fn a_closed_sheet_becomes_a_solid_and_an_open_one_is_given_back()
-> Result<(), Box<dyn std::error::Error>> {
    let faces = box_faces(6)?;
    let mut closed = Part::sew(&faces.iter().collect::<Vec<_>>(), SEWING)?;
    let body = closed.sheets()[0].into_solid(&mut closed, SEWING)?.body;
    assert_eq!(closed.bodies(), [body]);
    assert_eq!((closed.num_solids(), closed.num_sheets()), (1, 0));

    let mut open = Part::sew(&faces[..5].iter().collect::<Vec<_>>(), SEWING)?;
    let sheet = open.sheets()[0];
    let error = sheet
        .into_solid(&mut open, SEWING)
        .expect_err("an open sheet does not close");
    assert_eq!(
        (error.kind, error.debug_record_keys.clone()),
        (ErrorKind::Opened, vec![sheet.debug_record_key()])
    );
    let opened = error.opened.expect("an opened result");
    assert_eq!(opened.sheets.len(), 1);
    assert_eq!(
        opened.sheets[0].debug_record_key(),
        sheet.debug_record_key()
    );
    assert_eq!(open.sheets(), [sheet]);
    Ok(())
}

#[test]
fn a_box_face_thickened_either_way_is_a_slab_and_offset_keeps_it_a_sheet()
-> Result<(), Box<dyn std::error::Error>> {
    // The first face of the 2 by 3 by 4 box is 3 by 4 or 2 by 4 or 2 by 3; its area gives the slab.
    let faces = box_faces(1)?;
    let area = faces[0].area()?;
    for distance in [0.5, -0.5] {
        let mut part = faces[0].fork()?;
        part.thicken(distance)?;
        assert_eq!((part.num_solids(), part.num_sheets()), (1, 0));
        assert_eq!(part.faces().len(), 6);
        assert!(near(part.volume()?, area * 0.5));
    }
    let mut part = faces[0].fork()?;
    part.offset(0.5)?;
    assert_eq!((part.num_solids(), part.num_sheets()), (0, 1));
    assert!(near(part.area()?, area));
    Ok(())
}

#[test]
fn thickening_refuses_a_part_of_solids() -> Result<(), Box<dyn std::error::Error>> {
    let mut solid = Part::cuboid(2., 3., 4., None)?;
    let error = solid.thicken(0.5).expect_err("a solid is not a sheet");
    assert_eq!(error.kind, ErrorKind::InvalidArgument);
    Ok(())
}

#[test]
fn two_faces_of_a_box_thicken_round_the_crease_outward_and_trimmed_inward()
-> Result<(), Box<dyn std::error::Error>> {
    let faces = box_faces(2)?;
    let area = faces[0].area()? + faces[1].area()?;
    let sewn = Part::sew(&faces.iter().collect::<Vec<_>>(), SEWING)?;
    let mut crease = 0.;
    for edge in sewn.edges().iter() {
        if edge.uses(&sewn)? == 2 {
            crease += edge.length(&sewn)?;
        }
    }
    assert!(crease > 0., "the two faces meet along an edge");
    for distance in [0.5, -0.5] {
        let mut part = sewn.fork()?;
        part.thicken(distance)?;
        assert_eq!((part.num_solids(), part.num_sheets()), (1, 0));
        let t: f64 = 0.5;
        // Outward the crease is rounded by a quarter cylinder; inward the moved faces overlap
        // along the crease by a square of side t.
        let expected = if distance > 0. {
            area * t + std::f64::consts::FRAC_PI_4 * t * t * crease
        } else {
            area * t - t * t * crease
        };
        assert!(near(part.volume()?, expected));
    }
    Ok(())
}

#[test]
fn sewing_limited_to_one_face_s_vertices_and_edges_joins_only_along_that_face()
-> Result<(), Box<dyn std::error::Error>> {
    let faces = box_faces(6)?;
    let parts = faces.iter().collect::<Vec<_>>();
    let vertices = faces[0].vertices().iter().copied().collect::<Vec<_>>();
    let edges = faces[0].edges().iter().copied().collect::<Vec<_>>();
    let sewn = Part::sew_limited(&parts, SEWING, &vertices, &edges)?;
    assert_eq!((sewn.num_solids(), sewn.num_sheets()), (0, 2));
    // The first face joins the four sides along its edges; the opposite face joins nothing.
    let joined = sewn
        .edges()
        .iter()
        .map(|edge| edge.uses(&sewn))
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(joined.iter().filter(|&&uses| uses == 2).count(), 4);
    assert_eq!(sewn.vertices().len(), 4 + 5 * 4 - 4 * 2);
    let every_vertex = parts
        .iter()
        .flat_map(|part| part.vertices().iter().copied().collect::<Vec<_>>())
        .collect::<Vec<_>>();
    let every_edge = parts
        .iter()
        .flat_map(|part| part.edges().iter().copied().collect::<Vec<_>>())
        .collect::<Vec<_>>();
    let all = Part::sew_limited(&parts, SEWING, &every_vertex, &every_edge)?;
    assert!(all.sheets()[0].is_closed(&all)?);
    Ok(())
}

#[test]
fn sewing_limited_refuses_a_vertex_of_another_part() -> Result<(), Box<dyn std::error::Error>> {
    let faces = box_faces(2)?;
    let other = Part::cuboid(1., 1., 1., None)?;
    let vertex = other
        .vertices()
        .iter()
        .copied()
        .next()
        .expect("a cube has vertices");
    let error = Part::sew_limited(&faces.iter().collect::<Vec<_>>(), SEWING, &[vertex], &[])
        .expect_err("the vertex is of no part sewn");
    assert_eq!(
        (error.kind, error.debug_record_keys),
        (ErrorKind::WrongPart, vec![vertex.debug_record_key()])
    );
    Ok(())
}

#[test]
fn sewing_refuses_a_tolerance_that_is_not_positive() -> Result<(), Box<dyn std::error::Error>> {
    let faces = box_faces(6)?;
    let parts = faces.iter().collect::<Vec<_>>();
    let mut closed = Part::sew(&parts, SEWING)?;
    for refused in [0., -0., -SEWING, f64::NAN, f64::INFINITY] {
        let errors = [
            Part::sew(&parts, refused).expect_err("the tolerance is refused"),
            Part::sew_solid(&parts, refused).expect_err("the tolerance is refused"),
            closed.sheets()[0]
                .into_solid(&mut closed, refused)
                .expect_err("the tolerance is refused"),
        ];
        for error in errors {
            assert_eq!(error.kind, ErrorKind::InvalidArgument, "{refused}: {error}");
        }
    }
    assert_eq!(closed.num_sheets(), 1);
    Ok(())
}

/// Without a tolerance golf picks one, and the faces of a box, which meet exactly, sew as they do
/// to a given one.
#[test]
fn sewing_to_the_default_tolerance_closes_a_box() -> Result<(), Box<dyn std::error::Error>> {
    let faces = box_faces(6)?;
    let parts = faces.iter().collect::<Vec<_>>();
    let solid = Part::sew_solid(&parts, Tolerance::Default)?;
    assert_eq!((solid.num_solids(), solid.num_sheets()), (1, 0));
    assert!(near(solid.volume()?, 24.));
    let mut closed = Part::sew(&parts, Tolerance::Default)?;
    let body = closed.sheets()[0]
        .into_solid(&mut closed, Tolerance::Default)?
        .body;
    assert_eq!(closed.bodies(), [body]);
    Ok(())
}

/// Two 2 by 2 squares overlapping by a 1 by 1 square, combined as sheets, and refused where one is
/// raised out of the other's plane.
#[test]
fn sheets_in_one_plane_fuse_cut_and_intersect() -> Result<(), Box<dyn std::error::Error>> {
    type Combine =
        fn(&mut Part, &Part) -> golf_modelling_api::Result<golf_modelling_api::BooleanEdit>;
    let square = || Sketch::rectangle(2., 2.)?.face();
    let other = Sketch::rectangle(2., 2.)?.translated(1., 1.)?.face()?;
    let ops: [(Combine, f64); 3] = [
        (Part::fuse_sheets, 7.),
        (Part::cut_sheets, 3.),
        (Part::intersect_sheets, 1.),
    ];
    for (op, area) in ops {
        let mut part = square()?;
        op(&mut part, &other)?;
        assert_eq!((part.num_solids(), part.num_sheets()), (0, 1));
        assert!(near(part.area()?, area), "{}", part.area()?);
    }
    let raised = other
        .placed_at(&[Location::translation(0., 0., 1.)?])?
        .remove(0);
    let refused = square()?
        .fuse_sheets(&raised)
        .expect_err("the sheets are in two planes");
    assert_eq!(refused.kind, ErrorKind::Unsupported);
    Ok(())
}

/// A 4 by 2 plate cut by a square over its middle, leaving two pieces, and by a hole inside it.
#[test]
fn a_cut_sheet_leads_its_sheet_and_face_to_what_is_left() -> Result<(), Box<dyn std::error::Error>>
{
    let plate = || Sketch::rectangle(4., 2.)?.face();
    let hole = Sketch::rectangle(1., 1.)?.face()?;
    let across = Sketch::rectangle(1., 4.)?.face()?;
    for (tool, pieces, area) in [(&hole, 1, 7.), (&across, 2, 6.)] {
        let mut part = plate()?;
        let [sheet]: [_; 1] = part.sheets().try_into().expect("one sheet");
        let [face]: [_; 1] = part.faces().into_vec().try_into().expect("one face");
        part.set_product(&[], &[sheet], &[])?;
        part.cut_sheets(tool)?;
        assert_eq!(sheet.resolve(&part)?, part.sheets());
        assert_eq!(part.sheets().len(), pieces);
        assert_eq!(face.resolve(&part)?, part.faces().into_vec());
        assert_eq!(part.product_sheets()?, part.sheets());
        assert!(near(part.area()?, area), "{}", part.area()?);
        if pieces == 1 {
            assert!(near(face.area(&part)?, area));
        }
    }

    // The tool's edges are new; the plate's edges have no known successor. A flatten and a pickle
    // keep that, and leave the plate's face, which the cut continues, resolving.
    let mut part = plate()?;
    let edge = part.edges().into_vec()[0];
    let [face]: [_; 1] = part.faces().into_vec().try_into().expect("one face");
    let saved = edge.saved()?;
    part.cut_sheets(&hole)?;
    let untracked = |edge: &ModellingEdge, part: &Part| {
        assert_eq!(
            edge.resolve(part).map_err(|e| e.kind),
            Err(ErrorKind::Untracked)
        );
        assert_eq!(
            edge.length(part).map_err(|e| e.kind),
            Err(ErrorKind::Untracked)
        );
    };
    untracked(&edge, &part);
    let matches = part.compare_entities(
        &plate()?,
        CompareOptions {
            transform: Some(Location::IDENTITY),
            ..CompareOptions::default()
        },
    )?;
    assert_eq!(
        matches.forward_edges(&[edge]).map_err(|e| e.kind),
        Err(ErrorKind::Untracked)
    );
    part.flatten_tracking();
    untracked(&edge, &part);
    assert_eq!(face.resolve(&part)?, part.faces().into_vec());
    let loaded = Part::from_pickle_bytes(&part.pickle_bytes()?)?;
    untracked(&ModellingEdge::from_saved_in(&saved, &loaded)?, &loaded);
    // Read without a part, it is used only through resolve.
    let unbound = ModellingEdge::from_saved(&saved)?;
    assert_eq!(
        unbound.resolve(&loaded).map_err(|e| e.kind),
        Err(ErrorKind::Untracked)
    );
    assert_eq!(
        unbound.length(&loaded).map_err(|e| e.kind),
        Err(ErrorKind::WrongPart)
    );
    assert_eq!(face.resolve(&loaded)?, loaded.faces().into_vec());
    Ok(())
}

/// The face of `part` whose outward normal is `normal`.
fn facing(part: &Part, normal: Vector3) -> Result<ModellingFace, Box<dyn std::error::Error>> {
    let found = part
        .faces()
        .iter()
        .filter(|f| {
            f.normal(part)
                .is_ok_and(|n| (n - normal).length() <= BOX_ROUNDING)
        })
        .copied()
        .collect::<Vec<_>>();
    match found.as_slice() {
        [face] => Ok(*face),
        _ => Err(format!("{} faces facing {normal:?}", found.len()).into()),
    }
}

#[test]
fn a_fillet_between_two_faces_is_a_new_part_of_one_sheet_where_the_faces_are_placed()
-> Result<(), Box<dyn std::error::Error>> {
    let at = Location::translation(10., 0., 0.)?;
    let part = Part::cuboid(2., 3., 4., Some(&at))?;
    let (top, side) = (facing(&part, Vector3::Z)?, facing(&part, Vector3::X)?);
    let fillet = Part::fillet_between(
        &part,
        &top,
        &part,
        &side,
        0.5,
        [FilletSide::Back; 2],
        FilletSection::Circle,
        FilletArc::Short,
    )?;
    assert_eq!(
        (
            fillet.num_solids(),
            fillet.num_sheets(),
            fillet.faces().len()
        ),
        (0, 1, 1)
    );
    let face = fillet.faces()[0];
    assert_eq!(face.kind(&fillet)?, SurfaceKind::Cylinder);
    assert_eq!(face.radius(&fillet)?, Some(0.5));
    // The ball's centre is 0.5 inside the top, z = 2, and the side, x = 11.
    let centre = Point3::new(10.5, 0., 1.5);
    let nearest = face.closest_point(&fillet, centre)?;
    assert!(near_point(
        nearest,
        centre + Vector3::new(1., 0., 1.).normalize() * 0.5
    ));
    // Agrees with the top's normal where they touch.
    let normal = face.normal_at(&fillet, Point3::new(10.5, 0., 2.))?;
    assert!((normal - Vector3::Z).length() <= BOX_ROUNDING, "{normal:?}");
    let other = Part::cuboid(2., 3., 4., None)?;
    let side = facing(&other, Vector3::Z)?;
    assert_eq!(top.debug_record_key(), side.debug_record_key());
    assert_ne!(top, side);
    let refused = Part::fillet_between(
        &part,
        &top,
        &other,
        &side,
        -1.,
        [FilletSide::Back; 2],
        FilletSection::Circle,
        FilletArc::Short,
    )
    .expect_err("a negative radius is refused");
    assert_eq!(&*refused.operand_indices, &[Some(0), Some(1)]);
    assert_eq!(
        refused.entities,
        [
            Some(golf_modelling_api::EntityHandle::Face(top)),
            Some(golf_modelling_api::EntityHandle::Face(side))
        ]
    );
    assert_eq!(
        (refused.kind, refused.debug_record_keys),
        (
            ErrorKind::InvalidArgument,
            vec![top.debug_record_key(), side.debug_record_key()]
        )
    );
    Ok(())
}

/// A wedge of 60 degrees of a circle of radius 0.5 about (1, 0, 0), in the plane y = 0, swept a
/// quarter turn about z: its outer face is a torus of radii 1 and 0.5, trimmed by curves the sweep
/// makes.
fn swept_wedge() -> Result<(Part, ModellingFace), Box<dyn std::error::Error>> {
    let (s, c) = golf_spaces::real::sin_cos(30f64.to_radians());
    let (s, c) = (0.5 * s, 0.5 * c);
    let wedge = Sketch::from_curves(&[
        SketchCurve::Line {
            start: Point2::ZERO,
            end: Point2::new(c, -s),
        },
        SketchCurve::Arc {
            centre: Point2::ZERO,
            start: Point2::new(c, -s),
            angle: 60.,
        },
        SketchCurve::Line {
            start: Point2::new(c, s),
            end: Point2::ZERO,
        },
    ])?
    .placed_on(&Plane::new(Point3::X, Vector3::X, Vector3::Y)?)?;
    let path = Path::arc(Point3::ZERO, Vector3::Z, Point3::X, 90.)?;
    let solid = wedge.sweep(&path)?;
    let walls = solid
        .faces()
        .iter()
        .filter(|f| f.kind(&solid).is_ok_and(|k| k == SurfaceKind::Torus))
        .copied()
        .collect::<Vec<_>>();
    match walls.as_slice() {
        [wall] => Ok((solid, *wall)),
        _ => Err(format!("{} torus faces", walls.len()).into()),
    }
}

/// Inside the 2 by 3 by 4 box centred at (10, 0, 0), the ball of radius 0.5 under its top, z = 2,
/// and against its side, x = 11, is centred at (10.5, 1.5) in x and z and touches them at
/// (10.5, 2) and (11, 1.5). The shorter arc of its circle is a quarter turn; the longer, three.
/// Mirrored about the line between the contacts, the circle is about the box's edge, (11, 2), and
/// its normal at the top's contact is the top's normal reflected about that line, -x.
#[test]
fn a_mirrored_or_longer_arc_between_two_faces_is_a_cylinder_about_its_closed_form_axis()
-> Result<(), Box<dyn std::error::Error>> {
    let at = Location::translation(10., 0., 0.)?;
    let part = Part::cuboid(2., 3., 4., Some(&at))?;
    let (top, side) = (facing(&part, Vector3::Z)?, facing(&part, Vector3::X)?);
    let (r, length) = (0.5, 3.);
    let (ball, edge) = (Point3::new(10.5, 0., 1.5), Point3::new(11., 0., 2.));
    let quarter = std::f64::consts::FRAC_PI_2;
    let cases = [
        (FilletArc::Short, ball, quarter, Vector3::Z),
        (FilletArc::Mirror, edge, quarter, -Vector3::X),
        (FilletArc::Complement, ball, 3. * quarter, Vector3::Z),
        (FilletArc::MirrorComplement, edge, 3. * quarter, -Vector3::X),
    ];
    for (arc, centre, turn, normal) in cases {
        let fillet = Part::fillet_between(
            &part,
            &top,
            &part,
            &side,
            r,
            [FilletSide::Back; 2],
            FilletSection::Circle,
            arc,
        )?;
        assert_eq!((fillet.num_sheets(), fillet.faces().len()), (1, 1));
        assert_eq!(fillet.validate(), Vec::new());
        let face = fillet.faces()[0];
        assert_eq!(face.kind(&fillet)?, SurfaceKind::Cylinder);
        assert_eq!(face.radius(&fillet)?, Some(r));
        let axis = face.axis(&fillet)?.ok_or("a cylinder has an axis")?;
        let off = (axis.origin() - centre).cross(Vector3::Y);
        assert!(off.length() <= BOX_ROUNDING, "{arc:?}: {:?}", axis.origin());
        assert!(
            near(fillet.area()?, r * turn * length),
            "{arc:?}: {}",
            fillet.area()?
        );
        let found = face.normal_at(&fillet, Point3::new(10.5, 0., 2.))?;
        assert!(
            (found - normal).length() <= BOX_ROUNDING,
            "{arc:?}: {found:?}"
        );
        for x in [-1.5, 1.5] {
            for corner in [Point3::new(10.5, x, 2.), Point3::new(11., x, 1.5)] {
                let vertices = fillet
                    .vertices()
                    .iter()
                    .map(|v| v.point(&fillet))
                    .collect::<golf_modelling_api::Result<Vec<_>>>()?;
                assert!(
                    vertices.iter().any(|&v| near_point(v, corner)),
                    "{arc:?}: no vertex at {corner:?} in {vertices:?}"
                );
            }
        }
    }
    let refused = Part::fillet_between(
        &part,
        &top,
        &part,
        &side,
        r,
        [FilletSide::Back; 2],
        FilletSection::Flat,
        FilletArc::Mirror,
    )
    .expect_err("a flat section has no mirrored arc");
    assert_eq!(refused.kind, ErrorKind::InvalidArgument);
    Ok(())
}

/// How far a fillet face may be from where its ball touches the faces: the most golf_ops' contract
/// lets a pipe's tolerance be, 2.775 times the default tolerance of 1e-7, rounded up.
const CONTACT_REACH: f64 = 3e-7;

/// The ball of radius 0.3, below every radius of curvature of the swept torus face, on either side
/// of it and on a floor at `z = -0.3`: an ordinary fillet, its contact with the wall on the
/// wall's equator, `0.3` from the ball's centre.
#[test]
fn a_fillet_between_a_swept_torus_face_and_a_floor_maps_the_faces_trim_curves()
-> Result<(), Box<dyn std::error::Error>> {
    let (solid, wall) = swept_wedge()?;
    let radius = 0.3;
    let floor = Part::cuboid(
        100.,
        100.,
        1.,
        Some(&Location::translation(0., 0., -radius - 0.5)?),
    )?;
    let top = facing(&floor, Vector3::Z)?;
    for (side, centre) in [(FilletSide::Front, 1.8), (FilletSide::Back, 1.2)] {
        for section in [FilletSection::Circle, FilletSection::Flat] {
            let fillet = Part::fillet_between(
                &solid,
                &wall,
                &floor,
                &top,
                radius,
                [side, FilletSide::Front],
                section,
                FilletArc::Short,
            )?;
            assert_eq!((fillet.num_sheets(), fillet.faces().len()), (1, 1));
            assert_eq!(fillet.validate(), Vec::new());
            // The ball centred at (`centre`, 0, 0) touches the wall at (1.5, 0, 0) and the floor
            // below its centre.
            let face = fillet.faces()[0];
            for contact in [Point3::new(1.5, 0., 0.), Point3::new(centre, 0., -radius)] {
                let nearest = face.closest_point(&fillet, contact)?;
                assert!(
                    (nearest - contact).length() <= CONTACT_REACH,
                    "{side:?} {section:?}: {nearest:?}"
                );
            }
        }
    }
    Ok(())
}

/// The records of a core part a test builds, with its vertices and straight edges each made once.
struct Records<'o> {
    batch: golf_core::part::Batch<'o>,
    vertices: Vec<(Point3, golf_core::part::BatchRef<golf_core::part::Vertex>)>,
    edges: Vec<([usize; 2], golf_core::part::BatchRef<golf_core::part::Edge>)>,
}

impl Records<'_> {
    fn vertex(&mut self, p: Point3) -> Result<usize, golf_core::part::OperationError> {
        if let Some(i) = self.vertices.iter().position(|&(q, _)| q == p) {
            return Ok(i);
        }
        let v = self.batch.add_vertex(p, golf_core::part::BASE_TOLERANCE)?;
        self.vertices.push((p, v));
        Ok(self.vertices.len() - 1)
    }

    /// A face on `surface`, or on the plane through its first three corners, bounded by straight
    /// edges round `corners`.
    fn face(
        &mut self,
        surface: Option<golf_core::geometry::Surface>,
        corners: &[Point3],
    ) -> Result<golf_core::part::BatchRef<golf_core::part::Face>, Box<dyn std::error::Error>> {
        let indices = corners
            .iter()
            .map(|&p| self.vertex(p))
            .collect::<Result<Vec<_>, _>>()?;
        let mut coedges = Vec::new();
        for k in 0..indices.len() {
            let (a, b) = (indices[k], indices[(k + 1) % indices.len()]);
            let found = self.edges.iter().find_map(|&(ends, e)| match ends {
                ends if ends == [b, a] => Some((e, true)),
                ends if ends == [a, b] => Some((e, false)),
                _ => None,
            });
            let (edge, reversed) = match found {
                Some(found) => found,
                None => {
                    let (start, end) = (self.vertices[a].0, self.vertices[b].0);
                    let (line, isometry) = golf_core::geometry::Line::between(&start, &end)?;
                    let curve = golf_core::geometry::SpaceCurve::free(
                        golf_core::geometry::Curve::Line(line),
                        golf_spaces::Rigid::new(isometry)?,
                    );
                    let e = self.batch.add_placed_edge(
                        &curve,
                        (
                            golf_core::geometry::Umm(0.),
                            golf_core::geometry::Umm((end - start).length()),
                        ),
                        [self.vertices[a].1, self.vertices[b].1],
                        golf_core::part::BASE_TOLERANCE,
                    )?;
                    self.edges.push(([a, b], e));
                    (e, false)
                }
            };
            coedges.push(golf_core::part::Coedge::new(edge, reversed));
        }
        let surface = match surface {
            Some(surface) => {
                golf_core::geometry::Placed::new(surface, golf_spaces::Rigid::IDENTITY)
            }
            None => {
                let [a, b, c] = [0, 1, 2].map(|i| corners[i]);
                let (plane, isometry) =
                    golf_core::geometry::Plane::about(a, (b - a).cross(c - a), b - a)?;
                golf_core::geometry::Placed::new(
                    golf_core::geometry::Surface::Plane(plane),
                    golf_spaces::Rigid::new(isometry)?,
                )
            }
        };
        Ok(self.batch.add_placed_face(
            &std::sync::Arc::new(surface),
            true,
            vec![coedges],
            golf_core::part::BASE_TOLERANCE,
        )?)
    }

    /// The faces made into a body, or a sheet where `sheet`.
    fn own(
        &mut self,
        faces: Vec<golf_core::part::BatchRef<golf_core::part::Face>>,
        sheet: bool,
    ) -> Result<(), golf_core::part::OperationError> {
        let shell = self.batch.add_shell(faces)?;
        match sheet {
            true => self.batch.add_sheet(shell, None).map(|_| ()),
            false => self.batch.add_body(shell, Vec::new(), None).map(|_| ()),
        }
    }
}

/// The modelling part of the core part whose records `add` adds.
fn built(
    add: impl FnOnce(&mut Records<'_>) -> Result<(), Box<dyn std::error::Error>>,
) -> Result<Part, Box<dyn std::error::Error>> {
    let mut operation = golf_core::part::Operation::construction()?;
    {
        let mut records = Records {
            batch: operation.batch()?,
            vertices: Vec::new(),
            edges: Vec::new(),
        };
        add(&mut records)?;
        records.batch.materialize()?;
    }
    Ok(Part::from_part(operation.commit()?.0)?)
}

/// The positions of the mesh's issues, which must all be sides, sorted.
fn sides(mesh: &golf_modelling_api::Mesh) -> Vec<Point3> {
    assert!(
        mesh.issues
            .iter()
            .all(|i| i.kind == golf_modelling_api::MeshIssueKind::Side),
        "{:?}",
        mesh.issues
    );
    let mut found = mesh
        .issues
        .iter()
        .map(|i| i.position.expect("a side has a position"))
        .collect::<Vec<_>>();
    found.sort_by_key(|p| p.to_array().map(f64::to_bits));
    found
}

#[test]
fn an_open_body_s_mesh_lists_its_boundary_sides() -> Result<(), Box<dyn std::error::Error>> {
    let at = |x: f64, y: f64| Point3::new(x, y, 0.);
    let corners = [at(0., 0.), at(1., 0.), at(1., 1.), at(0., 1.)];
    let part = built(|r| {
        let face = r.face(None, &corners)?;
        Ok(r.own(vec![face], false)?)
    })?;
    let mut expected = (0..4)
        .map(|k| (corners[k] + corners[(k + 1) % 4]) / 2.)
        .collect::<Vec<_>>();
    expected.sort_by_key(|p| p.to_array().map(f64::to_bits));
    assert_eq!(sides(&part.mesh(0.01, 15.)?), expected);
    Ok(())
}

#[test]
fn a_part_s_mesh_lists_the_hole_in_a_sheet_and_not_its_free_edges()
-> Result<(), Box<dyn std::error::Error>> {
    // A closed unit cube, and at x = 5 a sheet of two unit squares side by side: a mesh face whose
    // patch is its square round an inner triangle that the patch lacks, and a plane face.
    let at = |x: f64, y: f64| Point3::new(5. + x, y, 0.);
    let inner = [at(0.3, 0.3), at(0.7, 0.3), at(0.5, 0.7)];
    let part = built(|r| {
        let corner = |i: usize| Point3::new((i & 1) as f64, ((i >> 1) & 1) as f64, (i >> 2) as f64);
        let cube = [
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 4, 6, 2],
            [1, 3, 7, 5],
        ]
        .iter()
        .map(|face| r.face(None, &face.map(corner)))
        .collect::<Result<Vec<_>, _>>()?;
        r.own(cube, false)?;
        let square = [at(0., 0.), at(1., 0.), at(1., 1.), at(0., 1.)];
        let patch = golf_facets::FacetBody::new(
            square.iter().chain(&inner).copied().collect(),
            vec![
                [0, 1, 5],
                [0, 5, 4],
                [1, 2, 6],
                [1, 6, 5],
                [2, 3, 6],
                [3, 4, 6],
                [3, 0, 4],
            ],
        )?;
        let mesh = golf_core::geometry::Surface::Mesh(std::sync::Arc::new(
            golf_core::geometry::MeshPatch::new(patch),
        ));
        let sheet = vec![
            r.face(Some(mesh), &square)?,
            r.face(None, &[at(1., 0.), at(2., 0.), at(2., 1.), at(1., 1.)])?,
        ];
        Ok(r.own(sheet, true)?)
    })?;
    // The product is the cube alone until the sheet is chosen with it.
    assert_eq!(sides(&part.mesh(0.01, 15.)?), []);
    let mut part = part;
    part.set_product(&part.bodies(), &part.sheets(), &[])?;
    let mut expected = (0..3)
        .map(|k| (inner[k] + inner[(k + 1) % 3]) / 2.)
        .collect::<Vec<_>>();
    expected.sort_by_key(|p| p.to_array().map(f64::to_bits));
    assert_eq!(sides(&part.mesh(0.01, 15.)?), expected);
    Ok(())
}

#[test]
fn faces_copied_from_a_chosen_product_make_a_part_of_their_own_product()
-> Result<(), Box<dyn std::error::Error>> {
    let step_box = |part: &Part| -> Result<_, Box<dyn std::error::Error>> {
        let text = golf_modelling_api::export_step(&[part])?;
        let read = golf_modelling_api::import_step(text.as_bytes(), &Default::default())?;
        let [read]: [_; 1] = read.parts.try_into().expect("one part");
        let (found, expected) = (read.bounding_box()?, part.bounding_box()?);
        Ok(near_point(found.min, expected.min) && near_point(found.max, expected.max))
    };

    // Five faces of a cube as one sheet, chosen as the product; two of its faces copied.
    let cube = Part::cuboid(2., 2., 2., None)?;
    let mut open = ModellingSheet::from_faces(&cube, &cube.faces()[..5])?;
    let [sheet]: [_; 1] = open.sheets().try_into().expect("one sheet");
    open.set_product(&[], &[sheet], &[])?;
    let two = ModellingSheet::from_faces(&open, &sheet.faces(&open)?[..2])?;
    assert_eq!(sheet.resolve(&two)?, two.sheets());
    assert!(two.product_is_automatic());
    assert!(near(two.area()?, 8.));
    assert!(step_box(&two)?);
    assert_eq!(
        (
            open.product_is_automatic(),
            open.product_sheets()?,
            open.num_faces()
        ),
        (false, vec![sheet], 5)
    );

    // Two cubes, the first chosen as the product; its faces copied make one closed sheet, which
    // does not continue the body.
    let mut cubes = Part::union(&[
        &Part::cuboid(2., 2., 2., None)?,
        &Part::cuboid(2., 2., 2., Some(&Location::translation(10., 0., 0.)?))?,
    ])?;
    let [first, _]: [_; 2] = cubes.bodies().try_into().expect("two cubes");
    cubes.set_product(&[first], &[], &[])?;
    let ids = cubes
        .with_only_bodies(&[first])?
        .faces()
        .debug_record_keys();
    let faces = cubes
        .faces()
        .into_vec()
        .into_iter()
        .filter(|face| ids.contains(&face.debug_record_key()))
        .collect::<Vec<_>>();
    let shell = ModellingSheet::from_faces(&cubes, &faces)?;
    assert_eq!(first.resolve(&shell)?, Vec::new());
    assert_eq!((shell.num_solids(), shell.num_sheets()), (0, 1));
    assert!(near(shell.area()?, 24.));
    assert!(step_box(&shell)?);
    assert_eq!(
        (
            cubes.product_is_automatic(),
            cubes.product_bodies()?,
            cubes.num_solids()
        ),
        (false, vec![first], 2)
    );
    Ok(())
}
