/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! CONTRACT.md, Product: which owners make up a part, and what reads the whole part uses.

use std::collections::BTreeSet;

use golf_modelling_api::Axis;
use golf_modelling_api::Chain;
use golf_modelling_api::EntityId;
use golf_modelling_api::ErrorKind;
use golf_modelling_api::Location;
use golf_modelling_api::ModellingFace;
use golf_modelling_api::Part;
use golf_modelling_api::Point2;
use golf_modelling_api::Point3;
use golf_modelling_api::Sketch;
use golf_modelling_api::Vector3;

/// How far an integrated area or volume may be from its closed form, relative to its size.
const INTEGRATED: f64 = 1e-9;
/// How far a refined bounding box or a distance between planar faces may be from its closed
/// form, in millimetres.
const BOX_ROUNDING: f64 = 1e-9;

fn near(found: f64, expected: f64) -> bool {
    (found - expected).abs() <= INTEGRATED * expected.abs().max(1.)
}

fn near_point(found: Point3, expected: Point3) -> bool {
    (found - expected).abs().max_element() <= BOX_ROUNDING
}

/// A 2 x 3 x 4 bracket about the origin, and a unit cube tool about (12, 0, 0), in one part.
fn bracket_and_tool() -> golf_modelling_api::Result<Part> {
    let bracket = Part::cuboid(2., 3., 4., None)?;
    let tool = Part::cuboid(1., 1., 1., Some(&Location::translation(12., 0., 0.)?))?;
    Part::union(&[&bracket, &tool])
}

fn solids_in_step(text: &str) -> usize {
    text.matches("MANIFOLD_SOLID_BREP(").count()
}

#[test]
fn an_automatic_product_is_the_bodies_then_the_sheets() -> golf_modelling_api::Result<()> {
    let mut part = bracket_and_tool()?;
    assert!(part.product_is_automatic());
    assert_eq!(part.product_bodies()?, part.bodies());
    assert!(near(part.volume()?, 25.));

    let [bracket, tool]: [_; 2] = part.bodies().try_into().expect("two bodies");
    let sheets = tool.into_sheet(&mut part)?.sheets;
    assert_eq!(part.product_bodies()?, [bracket]);
    assert_eq!(part.product_sheets()?, []);
    assert!(near(part.area()?, 52.));

    bracket.into_sheet(&mut part)?;
    assert_eq!(part.product_bodies()?, []);
    assert_eq!(part.product_sheets()?, part.sheets());
    assert_eq!(part.product_sheets()?.len(), 2);
    assert!(part.product_sheets()?.contains(&sheets[0]));
    assert!(near(part.area()?, 58.));
    Ok(())
}

#[test]
fn a_chosen_bracket_alone_is_measured_exported_and_checked_for_overlap()
-> golf_modelling_api::Result<()> {
    let mut part = bracket_and_tool()?;
    let [bracket, tool]: [_; 2] = part.bodies().try_into().expect("two bodies");
    let probe = Part::cuboid(1., 1., 1., Some(&Location::translation(0., 10., 0.)?))?;
    assert_eq!(
        solids_in_step(&golf_modelling_api::export_step(&[&part])?),
        2
    );

    part.set_product(&[bracket], &[], &[])?;
    assert!(!part.product_is_automatic());
    assert_eq!(part.product_bodies()?, [bracket]);
    assert_eq!(part.bodies(), [bracket, tool]);
    let measured = |part: &Part| -> golf_modelling_api::Result<_> {
        Ok((
            part.volume()?,
            part.area()?,
            part.centre()?,
            part.bounding_box()?,
            part.distance_to(&probe)?.distance,
        ))
    };
    let (volume, area, centre, bounds, distance) = measured(&part)?;
    assert!(near(volume, 24.) && near(area, 52.));
    assert!(near_point(centre, Point3::ZERO));
    assert!(near_point(bounds.min, Point3::new(-1., -1.5, -2.)));
    assert!(near_point(bounds.max, Point3::new(1., 1.5, 2.)));
    assert!((distance - 8.).abs() <= BOX_ROUNDING, "{distance}");
    assert_eq!(
        solids_in_step(&golf_modelling_api::export_step(&[&part])?),
        1
    );

    // Moving only the tool next to the probe changes none of the whole part's reads.
    let tool = tool.move_by(&mut part, &Location::translation(-12., 7., 0.)?)?;
    let (moved_volume, moved_area, moved_centre, moved_bounds, moved_distance) = measured(&part)?;
    assert!(near(moved_volume, volume) && near(moved_area, area));
    assert!(near_point(moved_centre, centre));
    assert_eq!(moved_bounds, bounds);
    assert!((moved_distance - distance).abs() <= BOX_ROUNDING);
    assert_eq!(part.product_bodies()?, [bracket]);
    let furthest = part.faces().highest(&part, &Axis::Y)?;
    assert_eq!(furthest.len(), 1);
    assert!(near_point(
        furthest[0].centre(&part)?,
        Point3::new(0., 7.5, 0.)
    ));
    assert_eq!(tool.resolve(&part)?, [tool]);

    // An object that meets only the tool does not overlap the part.
    let at_tool = Part::cuboid(1., 1., 1., Some(&Location::translation(0., 7.5, 0.)?))?;
    assert_eq!(part.overlap(&at_tool, None)?.volume, 0.);
    let at_bracket = Part::cuboid(1., 1., 1., Some(&Location::translation(0., 1.5, 0.)?))?;
    assert!(near(part.overlap(&at_bracket, None)?.volume, 0.5));
    Ok(())
}

#[test]
fn an_extracted_solid_is_its_own_product_with_its_marks_and_no_sketches()
-> golf_modelling_api::Result<()> {
    let mut part = bracket_and_tool()?;
    let [bracket, tool]: [_; 2] = part.bodies().try_into().expect("two bodies");
    part.set_product(&[bracket], &[], &[])?;
    let outline = part.add_sketch(&Sketch::rectangle(3., 3.)?)?;
    let path = part.add_chain(&Chain::polyline(&[
        Point2::new(0., 0.),
        Point2::new(1., 0.),
    ])?)?;
    let tool_top = part
        .faces()
        .iter()
        .copied()
        .find(|face| {
            face.centre(&part)
                .is_ok_and(|centre| near_point(centre, Point3::new(12., 0., 0.5)))
        })
        .expect("the tool's top");
    let line = Chain::polyline(&[Point2::new(11.8, 0.), Point2::new(12.2, 0.)])?
        .moved(&Location::translation(0., 0., 0.5)?)?;
    let [mark]: [_; 1] = part
        .add_mark(&tool_top, &line)?
        .try_into()
        .expect("one mark");

    let [first, second]: [_; 2] = part.solids()?.try_into().expect("two solids");
    let alone = part.with_only_bodies(&[tool])?;
    for (extracted, volume) in [(&first, 24.), (&second, 1.), (&alone, 1.)] {
        assert!(extracted.product_is_automatic());
        assert!(near(extracted.volume()?, volume), "{}", extracted.volume()?);
        assert_eq!(
            solids_in_step(&golf_modelling_api::export_step(&[extracted])?),
            1
        );
        assert_eq!(extracted.sketches()?, []);
        assert_eq!(extracted.chains()?, []);
        assert_eq!(outline.resolve(extracted)?, []);
        assert_eq!(path.resolve(extracted)?, []);
    }
    assert_eq!(first.marks(), []);
    for extracted in [&second, &alone] {
        assert_eq!(extracted.marks().len(), 1);
        assert_eq!(mark.resolve(extracted)?, extracted.marks());
    }
    assert_eq!(outline.resolve(&part)?, [outline]);
    assert_eq!(path.resolve(&part)?, [path]);
    assert_eq!(part.product_bodies()?, [bracket]);
    Ok(())
}

#[test]
fn a_split_member_stays_chosen_as_its_pieces_and_a_new_owner_does_not_join()
-> golf_modelling_api::Result<()> {
    let mut part = bracket_and_tool()?;
    let [bracket, tool]: [_; 2] = part.bodies().try_into().expect("two bodies");
    part.set_product(&[bracket], &[], &[])?;
    part.cut(&Part::cuboid(0.2, 10., 10., None)?)?;
    let pieces = bracket.resolve(&part)?;
    assert_eq!(pieces.len(), 2);
    assert_eq!(part.product_bodies()?, pieces);
    assert!(near(part.volume()?, 21.6));

    let tool = tool.resolve(&part)?;
    let extra = Part::cuboid(1., 1., 1., Some(&Location::translation(0., 20., 0.)?))?;
    part.fuse(&extra)?;
    assert_eq!(part.bodies().len(), 4);
    assert_eq!(part.product_bodies()?, pieces);
    assert!(!part.product_bodies()?.contains(&tool[0]));
    Ok(())
}

#[test]
fn an_empty_product_stays_empty_after_edits_and_a_pickle() -> golf_modelling_api::Result<()> {
    let mut part = bracket_and_tool()?;
    part.set_product(&[], &[], &[])?;
    part.fuse(&Part::cuboid(
        1.,
        1.,
        1.,
        Some(&Location::translation(0., 20., 0.)?),
    )?)?;
    let restored = Part::from_pickle_bytes(&part.pickle_bytes()?)?;
    for part in [&part, &restored] {
        assert!(!part.product_is_automatic());
        assert_eq!(part.product_bodies()?, []);
        assert_eq!(part.product_sheets()?, []);
        assert_eq!(part.area()?, 0.);
        assert_eq!(part.volume()?, 0.);
        assert_eq!(
            part.bounding_box().map_err(|e| e.kind),
            Err(ErrorKind::InvalidArgument)
        );
        assert_eq!(
            part.centre().map_err(|e| e.kind),
            Err(ErrorKind::InvalidArgument)
        );
        assert_eq!(
            solids_in_step(&golf_modelling_api::export_step(&[part])?),
            0
        );
        let probe = Part::cuboid(50., 50., 50., None)?;
        assert_eq!(part.overlap(&probe, None)?.volume, 0.);
        assert_eq!(
            part.distance_to(&probe).map_err(|e| e.kind),
            Err(ErrorKind::InvalidArgument)
        );
        assert_eq!(part.bodies().len(), 3);
    }

    let mut restored = restored;
    restored.set_automatic_product()?;
    assert!(restored.product_is_automatic());
    assert_eq!(restored.product_bodies()?, restored.bodies());
    Ok(())
}

#[test]
fn a_scaled_part_keeps_its_chosen_empty_or_automatic_product() -> golf_modelling_api::Result<()> {
    let automatic = bracket_and_tool()?;
    let mut chosen = bracket_and_tool()?;
    let [bracket, _]: [_; 2] = chosen.bodies().try_into().expect("two bodies");
    chosen.set_product(&[bracket], &[], &[])?;
    let mut empty = bracket_and_tool()?;
    empty.set_product(&[], &[], &[])?;
    // Scaling by 2 makes each volume 8 times its own: the bracket 24, the tool 1.
    for (part, is_automatic, product, volume, solids) in [
        (&automatic, true, 2, 200., 2),
        (&chosen, false, 1, 192., 1),
        (&empty, false, 0, 0., 0),
    ] {
        let scaled = part.scaled(2.)?;
        assert_eq!(scaled.product_is_automatic(), is_automatic);
        assert_eq!(scaled.bodies().len(), 2);
        assert_eq!(scaled.product_bodies()?.len(), product);
        assert!(near(scaled.volume()?, volume), "{}", scaled.volume()?);
        assert_eq!(
            solids_in_step(&golf_modelling_api::export_step(&[&scaled])?),
            solids
        );
    }
    Ok(())
}

#[test]
fn a_chosen_product_and_its_retained_tool_survive_a_pickle() -> golf_modelling_api::Result<()> {
    let mut part = bracket_and_tool()?;
    let [bracket, tool]: [_; 2] = part.bodies().try_into().expect("two bodies");
    part.set_product(&[bracket], &[], &[])?;
    let mut restored = Part::from_pickle_bytes(&part.pickle_bytes()?)?;
    assert!(!restored.product_is_automatic());
    assert_eq!(restored.product_bodies()?, bracket.resolve(&restored)?);
    assert!(near(restored.volume()?, 24.));

    let [tool] = <[_; 1]>::try_from(tool.resolve(&restored)?).expect("the tool, restored");
    tool.move_by(&mut restored, &Location::translation(0., 5., 0.)?)?;
    assert_eq!(restored.product_bodies()?.len(), 1);
    assert!(near(restored.volume()?, 24.));
    Ok(())
}

#[test]
fn choosing_an_owner_of_another_part_fails_and_changes_nothing() -> golf_modelling_api::Result<()> {
    let mut part = bracket_and_tool()?;
    let other = Part::cuboid(1., 1., 1., None)?;
    let key = part.part().key();
    assert_eq!(
        part.set_product(&other.bodies(), &[], &[])
            .map_err(|e| e.kind),
        Err(ErrorKind::WrongPart)
    );
    assert_eq!(part.part().key(), key);
    assert!(part.product_is_automatic());
    Ok(())
}

/// The bracket, and the tool turned into a sheet of its six faces about (12, 0, 0).
fn bracket_and_sheet() -> golf_modelling_api::Result<Part> {
    let mut part = bracket_and_tool()?;
    let [_, tool]: [_; 2] = part.bodies().try_into().expect("two bodies");
    tool.into_sheet(&mut part)?;
    Ok(part)
}

#[test]
fn a_mixed_product_measures_volume_from_its_solids_and_area_from_every_face()
-> golf_modelling_api::Result<()> {
    let mut part = bracket_and_sheet()?;
    let (bodies, sheets) = (part.bodies(), part.sheets());
    part.set_product(&bodies, &sheets, &[])?;
    assert!(near(part.volume()?, 24.));
    assert!(near_point(part.centre()?, Point3::ZERO));
    assert!(near(part.area()?, 52. + 6.));
    Ok(())
}

#[test]
fn a_product_of_sheets_has_no_volume_overlaps_nothing_and_has_no_diff()
-> golf_modelling_api::Result<()> {
    let mut part = bracket_and_sheet()?;
    let sheets = part.sheets();
    part.set_product(&[], &sheets, &[])?;
    // The retained bracket never stands in for the missing solids.
    assert_eq!(
        part.volume().map_err(|e| e.kind),
        Err(ErrorKind::InvalidArgument)
    );
    assert_eq!(
        part.centre().map_err(|e| e.kind),
        Err(ErrorKind::InvalidArgument)
    );
    assert!(near(part.area()?, 6.));
    let around = Part::cuboid(40., 40., 40., None)?;
    assert_eq!(part.overlap(&around, None)?.volume, 0.);
    assert_eq!(around.overlap(&part, None)?.volume, 0.);
    let options = golf_modelling_api::DiffOptions::default();
    for diff in [part.diff(&around, &options), around.diff(&part, &options)] {
        assert_eq!(
            diff.map(|_| ()).map_err(|e| e.kind),
            Err(ErrorKind::Unsupported)
        );
    }
    Ok(())
}

#[test]
fn an_empty_product_diffs_as_no_solids() -> golf_modelling_api::Result<()> {
    let mut empty = bracket_and_tool()?;
    empty.set_product(&[], &[], &[])?;
    let cube = Part::cuboid(2., 2., 2., None)?;
    let options = golf_modelling_api::DiffOptions::default();
    let volumes = |regions: &[golf_modelling_api::DiffRegion]| -> Vec<f64> {
        regions.iter().map(|region| region.volume).collect()
    };
    let added = empty.diff(&cube, &options)?;
    assert!(added.removed.is_empty() && added.common.is_empty());
    assert!(matches!(volumes(&added.added)[..], [volume] if near(volume, 8.)));
    let removed = cube.diff(&empty, &options)?;
    assert!(removed.added.is_empty() && removed.common.is_empty());
    assert!(matches!(volumes(&removed.removed)[..], [volume] if near(volume, 8.)));
    let none = empty.diff(&empty, &options)?;
    assert!(none.added.is_empty() && none.removed.is_empty() && none.common.is_empty());
    let meshes = golf_modelling_api::DiffOptions {
        method: golf_modelling_api::DiffMethod::Mesh,
        ..options
    };
    let added = empty.diff(&cube, &meshes)?;
    assert!(added.removed.is_empty() && added.common.is_empty());
    assert_eq!(volumes(&added.added), [8.], "{:?}", added.deviation);
    Ok(())
}

fn surface_models_in_step(text: &str) -> usize {
    text.matches("SHELL_BASED_SURFACE_MODEL(").count()
}

fn face_ids<'a>(faces: impl IntoIterator<Item = &'a ModellingFace>) -> BTreeSet<EntityId> {
    faces
        .into_iter()
        .map(ModellingFace::debug_record_key)
        .collect()
}

/// The faces the part's mesh, as a renderer draws it, has triangles of.
fn meshed_faces(part: &Part) -> golf_modelling_api::Result<BTreeSet<EntityId>> {
    Ok(part.mesh(0.1, 15.)?.triangle_record_keys().collect())
}

/// A part of one 60 mm² sheet: a 10 + 5 mm open chain swept 4 mm, and the chain.
fn swept_chain() -> golf_modelling_api::Result<Part> {
    let mut part = Part::empty()?;
    let chain = part.add_chain(&Chain::polyline(&[
        Point2::new(0., 0.),
        Point2::new(10., 0.),
        Point2::new(10., 5.),
    ])?)?;
    chain.make(&mut part, "extrude_open", |chain| chain.extrude_open(4.))?;
    Ok(part)
}

/// Checks that the part's product is its one sheet, in its area, mesh and STEP.
fn is_the_sheet(part: &Part) -> golf_modelling_api::Result<()> {
    assert!(part.product_is_automatic());
    assert_eq!(part.product_bodies()?, []);
    assert_eq!(part.product_sheets()?, part.sheets());
    assert_eq!(part.sheets().len(), 1);
    assert!(near(part.area()?, 60.));
    assert_eq!(meshed_faces(part)?, face_ids(part.faces().iter()));
    let step = golf_modelling_api::export_step(&[part])?;
    assert_eq!(
        (solids_in_step(&step), surface_models_in_step(&step)),
        (0, 1)
    );
    Ok(())
}

/// Adds a 2 mm cube clear of the sheet, checks that it alone is the product, removes it and
/// checks that the sheet is again.
fn a_solid_comes_and_goes(part: &mut Part) -> golf_modelling_api::Result<()> {
    let cube = Part::cuboid(2., 2., 2., Some(&Location::translation(30., 0., 0.)?))?;
    let [body]: [_; 1] = part
        .add_made("add", &[], &cube)?
        .bodies
        .try_into()
        .expect("one body");
    assert_eq!(part.product_bodies()?, [body]);
    assert_eq!(part.product_sheets()?, []);
    assert!(near(part.area()?, 24.));
    assert_eq!(
        meshed_faces(part)?,
        face_ids(part.with_only_bodies(&[body])?.faces().iter())
    );
    let step = golf_modelling_api::export_step(&[part])?;
    assert_eq!(
        (solids_in_step(&step), surface_models_in_step(&step)),
        (1, 0)
    );

    body.remove(part)?;
    assert_eq!(body.resolve(part)?, []);
    assert_eq!(part.bodies(), []);
    is_the_sheet(part)
}

#[test]
fn a_swept_chain_is_the_product_until_a_solid_joins_and_again_once_it_goes()
-> golf_modelling_api::Result<()> {
    let mut part = swept_chain()?;
    is_the_sheet(&part)?;
    a_solid_comes_and_goes(&mut part)?;

    part.add_sketch(&Sketch::rectangle(3., 3.)?)?;
    is_the_sheet(&part)?;
    is_the_sheet(&Part::from_pickle_bytes(&part.pickle_bytes()?)?)
}

#[test]
fn an_imported_sheet_is_the_product_until_a_solid_joins_and_again_once_it_goes()
-> golf_modelling_api::Result<()> {
    let step = golf_modelling_api::export_step(&[&swept_chain()?])?;
    let read = golf_modelling_api::import_step(step.as_bytes(), &Default::default())?;
    let mut part = read.fork_part(0)?;
    is_the_sheet(&part)?;
    a_solid_comes_and_goes(&mut part)
}

#[test]
fn a_wireframe_alone_is_the_product_and_a_sketch_does_not_change_it()
-> golf_modelling_api::Result<()> {
    let cube = Part::cuboid(2., 2., 2., None)?;
    let vertex = cube
        .vertices()
        .into_vec()
        .into_iter()
        .next()
        .expect("a corner");
    let corner = vertex.point(&cube)?;
    let mut part = cube
        .extrude_entities(&[], &[], &[vertex], Vector3::Z, 5.)?
        .part;
    let [body]: [_; 1] = part.bodies().try_into().expect("the cube");
    body.remove(&mut part)?;

    let check = |part: &Part| -> golf_modelling_api::Result<()> {
        assert_eq!(part.product_bodies()?, []);
        assert_eq!(part.product_sheets()?, []);
        assert_eq!(part.product_wireframes()?, part.wireframes());
        assert_eq!(part.wireframes().len(), 1);
        assert_eq!(part.edges().len(), 1);
        let bounds = part.bounding_box()?;
        assert!(near_point(bounds.min, corner));
        assert!(near_point(bounds.max, corner + Vector3::new(0., 0., 5.)));
        let step = golf_modelling_api::export_step(&[part])?;
        assert_eq!(
            (
                solids_in_step(&step),
                surface_models_in_step(&step),
                step.matches("EDGE_BASED_WIREFRAME_MODEL(").count()
            ),
            (0, 0, 1)
        );
        Ok(())
    };
    check(&part)?;
    part.add_sketch(&Sketch::circle(3.)?)?;
    check(&part)?;
    check(&Part::from_pickle_bytes(&part.pickle_bytes()?)?)
}

#[test]
fn an_empty_product_leaves_out_sheets_and_solids_added_later() -> golf_modelling_api::Result<()> {
    let mut part = swept_chain()?;
    part.set_product(&[], &[], &[])?;
    let cube = Part::cuboid(2., 2., 2., Some(&Location::translation(30., 0., 0.)?))?;
    part.add_made("add", &[], &cube)?;
    let sheet = Part::cuboid(1., 1., 1., Some(&Location::translation(-30., 0., 0.)?))?;
    let [made]: [_; 1] = sheet.bodies().try_into().expect("a cube");
    let mut sheet = sheet;
    made.into_sheet(&mut sheet)?;
    part.add_made("add", &[], &sheet)?;
    let restored = Part::from_pickle_bytes(&part.pickle_bytes()?)?;
    for part in [&part, &restored] {
        assert!(!part.product_is_automatic());
        assert_eq!(part.product_bodies()?, []);
        assert_eq!(part.product_sheets()?, []);
        assert_eq!(part.product_wireframes()?, []);
        assert_eq!(part.area()?, 0.);
        assert_eq!((part.bodies().len(), part.sheets().len()), (1, 2));
        let step = golf_modelling_api::export_step(&[part])?;
        assert_eq!(
            (solids_in_step(&step), surface_models_in_step(&step)),
            (0, 0)
        );
    }
    Ok(())
}

#[test]
fn a_cookie_cut_and_a_sweep_of_sheet_faces_keep_an_explicit_product()
-> golf_modelling_api::Result<()> {
    use golf_modelling_api::Combine;
    use golf_modelling_api::ModellingSheet;

    // Two cubes and a bar through both.
    let cubes = || {
        Part::union(&[
            &Part::cuboid(2., 2., 2., None)?,
            &Part::cuboid(2., 2., 2., Some(&Location::translation(5., 0., 0.)?))?,
        ])
    };
    let bar = Part::cuboid(20., 1., 1., None)?;

    // A chosen body cut into sheets leads to no body, so the product holds nothing.
    let mut chosen = cubes()?;
    let [first, _]: [_; 2] = chosen.bodies().try_into().expect("two cubes");
    chosen.set_product(&[first], &[], &[])?;
    chosen.cookie_cut(&bar, Combine::Cut)?;
    // An explicit empty product stays empty.
    let mut empty = cubes()?;
    empty.set_product(&[], &[], &[])?;
    empty.cookie_cut(&bar, Combine::Cut)?;
    for part in [&chosen, &empty] {
        assert!(!part.product_is_automatic());
        assert_eq!(
            (part.product_bodies()?, part.product_sheets()?),
            (vec![], vec![])
        );
        assert_eq!(part.sheets().len(), 2);
    }
    // The automatic product is every sheet.
    let mut automatic = cubes()?;
    automatic.cookie_cut(&bar, Combine::Cut)?;
    assert_eq!(automatic.product_sheets()?, automatic.sheets());

    // Five faces of a cube as a chosen sheet; one face swept leaves the others as the sheet's.
    let cube = Part::cuboid(2., 2., 2., None)?;
    let mut open = ModellingSheet::from_faces(&cube, &cube.faces()[..5])?;
    let [sheet]: [_; 1] = open.sheets().try_into().expect("one sheet");
    open.set_product(&[], &[sheet], &[])?;
    let face = open.faces().into_vec()[0];
    let swept = open
        .extrude_entities(&[face], &[], &[], Vector3::Z, 5.)?
        .part;
    assert!(!swept.product_is_automatic());
    let kept = sheet.resolve(&swept)?;
    assert_eq!((swept.product_sheets()?, kept.is_empty()), (kept, false));
    Ok(())
}

#[test]
fn edits_that_size_themselves_reach_every_owner_whatever_the_product()
-> golf_modelling_api::Result<()> {
    use golf_modelling_api::Align;

    // A plate about the origin and a block far along x, with an empty product.
    let mut part = Part::union(&[
        &Part::cuboid(10., 10., 2., None)?,
        &Part::cuboid(2., 2., 2., Some(&Location::translation(50., 0., 0.)?))?,
    ])?;
    part.set_product(&[], &[], &[])?;
    assert_eq!(
        part.bounding_box().map_err(|e| e.kind),
        Err(ErrorKind::InvalidArgument)
    );
    let whole = |part: &Part| part.with_only_bodies(&part.bodies())?.bounding_box();

    // Align moves the box of every owner: the plate's side at x -5 goes to 0, the block to 54..56.
    part.align([Some(Align::Min), None, None])?;
    let bounds = whole(&part)?;
    assert!(near_point(bounds.min, Point3::new(0., -5., -1.)));
    assert!(near_point(bounds.max, Point3::new(56., 5., 1.)));

    // A square projected from high above the block splits its top.
    let faces = part.num_faces();
    let square = Sketch::rectangle(0.4, 0.4)?.moved(&Location::translation(55.5, 0.5, 40.)?)?;
    part.project(&square)?;
    assert_eq!(part.num_faces(), faces + 1);

    // A hole of no given depth goes through the block, though the product is empty.
    part.hole(&[Location::translation(54.5, -0.5, 1.)?], 0.3, None)?;
    part.set_automatic_product()?;
    let volume = 200. + 8. - std::f64::consts::PI * 0.09 * 2.;
    assert!(near(part.volume()?, volume), "{}", part.volume()?);
    Ok(())
}

#[test]
fn a_trim_reaches_a_sheet_outside_the_product() -> golf_modelling_api::Result<()> {
    // The tops of a 10 x 20 x 30 box at z 15 and of a cube at z 40.5 far off along x, as sheets;
    // the product is the cube's top. The sketch is 0.5 below that, 25 above the box's top.
    let solids = Part::union(&[
        &Part::cuboid(10., 20., 30., None)?,
        &Part::cuboid(1., 1., 1., Some(&Location::translation(100., 0., 40.)?))?,
    ])?;
    let tops = solids
        .faces()
        .into_vec()
        .into_iter()
        .filter(|f| f.normal(&solids).is_ok_and(|n| near_point(n, Point3::Z)))
        .collect::<Vec<_>>();
    let mut part = golf_modelling_api::ModellingSheet::from_faces(&solids, &tops)?;
    let [wide, small] = part.sheets()[..] else {
        panic!("a sheet of each top");
    };
    part.set_product(&[], &[small], &[])?;
    let sketch = Sketch::rectangle(4., 40.)?.moved(&Location::translation(0., 0., 40.)?)?;
    let kept = wide
        .trim(&mut part, &sketch, Point3::new(0., 0., 15.))?
        .sheets;
    assert_eq!(kept.len(), 1);
    assert!(near(kept[0].area(&part)?, 80.));
    assert_eq!(part.product_sheets()?, vec![small]);
    Ok(())
}

#[test]
fn the_product_mesh_and_a_body_s_mesh_leave_a_sheet_outside_the_product_unmeshed()
-> golf_modelling_api::Result<()> {
    let part = Part::from_part(bracket_and_sheet()?.into_part().with_empty_cache_for_test())?;
    let ([bracket], [sheet]) = (&part.bodies()[..], &part.sheets()[..]) else {
        panic!("the bracket and the sheet");
    };
    let (key, _) = part.part().sheets().next().expect("the part has a sheet");
    let members = part
        .part()
        .owner_members(key.into())
        .expect("the sheet is the part's");
    // Whether each face, then each edge, of the sheet holds a base and a refined kept mesh or plan.
    let held = |part: &Part| {
        let faces = members.faces.iter().map(|&f| {
            let kept = part.part().face_meshes(f).expect("the face is the sheet's");
            let kept = kept.kept().expect("the part is current");
            [kept.base.is_some(), kept.refined.is_some()]
        });
        let edges = members.edges.iter().map(|&e| {
            let kept = part.part().edge_plans(e).expect("the edge is the sheet's");
            let kept = kept.kept().expect("the part is current");
            [kept.base.is_some(), kept.refined.is_some()]
        });
        faces.chain(edges).collect::<Vec<_>>()
    };
    let cold = |part: &Part| held(part).iter().all(|&held| held == [false, false]);
    assert!(cold(&part));
    let product = part.mesh(0.1, 15.)?;
    assert!(cold(&part), "the product mesh leaves the sheet unmeshed");
    assert_eq!(bracket.mesh(&part, 0.1, 15.)?, product);
    assert!(cold(&part), "the bracket's mesh leaves the sheet unmeshed");

    let own = sheet.mesh(&part, 0.1, 15.)?;
    assert_eq!(
        own.triangle_record_keys().collect::<BTreeSet<_>>(),
        face_ids(sheet.faces(&part)?.iter())
    );
    assert_eq!(own.issues, []);
    // 0.1 mm and 15° are not the part's base tolerance, so the refined slot keeps the mesh.
    assert!(
        held(&part).iter().all(|&held| held == [false, true]),
        "the sheet's mesh is kept"
    );
    Ok(())
}

#[test]
fn a_closed_mesh_names_only_the_open_sheets_of_the_product() -> golf_modelling_api::Result<()> {
    use golf_modelling_api::ModellingSheet;

    let two = Part::union(&[
        &Part::cuboid(2., 2., 2., None)?,
        &Part::cuboid(2., 2., 2., Some(&Location::translation(10., 0., 0.)?))?,
    ])?;
    // Each box's faces but its top, whose unit normal has z 1.
    let sides = two
        .faces()
        .into_vec()
        .into_iter()
        .map(|face| Ok((face, face.normal(&two)?.z < 0.5)))
        .collect::<golf_modelling_api::Result<Vec<_>>>()?
        .into_iter()
        .filter_map(|(face, side)| side.then_some(face))
        .collect::<Vec<_>>();
    assert_eq!(sides.len(), 10);
    let mut open = ModellingSheet::from_faces(&two, &sides)?;
    let [first, second]: [_; 2] = open.sheets().try_into().expect("a sheet of each box");
    assert_eq!(
        (first.is_closed(&open)?, second.is_closed(&open)?),
        (false, false)
    );
    let free_edges = |error: golf_modelling_api::ModelError| {
        assert_eq!(
            (error.kind, error.operation, error.message.as_str()),
            (
                ErrorKind::Failed,
                "closed_mesh",
                "the mesh is not a closed surface: sheets have free edges"
            )
        );
        assert_eq!(error.entities.len(), error.debug_record_keys.len());
        assert_eq!(&*error.operand_indices, vec![Some(0); error.entities.len()]);
        for (key, handle) in error.debug_record_keys.iter().zip(&error.entities) {
            assert_eq!(
                handle.expect("open sheet has a handle").debug_record_key(),
                *key
            );
        }
        error.debug_record_keys
    };

    let named = free_edges(
        open.closed_mesh(0.1, 15.)
            .expect_err("both sheets are open"),
    );
    assert_eq!(
        named,
        vec![first.debug_record_key(), second.debug_record_key()]
    );
    open.set_product(&[], &[first], &[])?;
    let named = free_edges(
        open.closed_mesh(0.1, 15.)
            .expect_err("the first sheet is open"),
    );
    assert_eq!(named, vec![first.debug_record_key()]);
    let named = free_edges(
        second
            .closed_mesh(&open, 0.1, 15.)
            .expect_err("the second sheet is open"),
    );
    assert_eq!(named, vec![second.debug_record_key()]);

    // Through its first handle, a moved sheet is named by its id now.
    let moved = second.move_by(&mut open, &Location::translation(0., 5., 0.)?)?;
    assert_ne!(
        moved.debug_record_key(),
        second.debug_record_key(),
        "the move gives the sheet a new id"
    );
    let named = free_edges(
        second
            .closed_mesh(&open, 0.1, 15.)
            .expect_err("the moved sheet is open"),
    );
    assert_eq!(named, vec![moved.debug_record_key()]);
    assert_eq!(
        open.debug_sheet_by_record_key(&moved.debug_record_key())?,
        moved
    );
    Ok(())
}
