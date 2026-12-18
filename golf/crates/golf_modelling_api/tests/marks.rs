/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! CONTRACT.md, Marks: curves on faces that bound nothing, through each operation.

use golf_modelling_api::Axis;
use golf_modelling_api::Chain;
use golf_modelling_api::EntityId;
use golf_modelling_api::Keep;
use golf_modelling_api::Location;
use golf_modelling_api::ModellingEdge;
use golf_modelling_api::ModellingFace;
use golf_modelling_api::ModellingMark;
use golf_modelling_api::Part;
use golf_modelling_api::Plane;
use golf_modelling_api::Point2;
use golf_modelling_api::Point3;
use golf_modelling_api::Sketch;

/// The size of the box's coordinates, which sizes the rounding of points on it.
const SIZE: f64 = 30.;

fn p(x: f64, y: f64, z: f64) -> Point3 {
    Point3::new(x, y, z)
}

fn top_of(part: &Part) -> ModellingFace {
    let tops = part.faces().highest(part, &Axis::Z).expect("its top");
    assert_eq!(tops.len(), 1);
    tops[0]
}

/// A 10 x 20 x 30 box about the origin, its top at z = 15 marked from (-2, -3) to (3, 4).
fn marked() -> Part {
    let mut part = Part::cuboid(10., 20., 30., None).expect("a box");
    let top = top_of(&part);
    let chain = Chain::polyline(&[Point2::new(-2., -3.), Point2::new(3., 4.)])
        .and_then(|c| c.moved(&Location::translation(0., 0., 15.)?))
        .expect("a placed line");
    let made = part.add_mark(&top, &chain).expect("the line marks the top");
    assert_eq!(made.len(), 1);
    part
}

fn ends(part: &Part) -> Vec<[Point3; 2]> {
    part.marks()
        .iter()
        .map(|mark| mark.ends(part).expect("a mark's ends"))
        .collect()
}

fn same_ends(found: &[[Point3; 2]], expected: &[[Point3; 2]]) -> bool {
    let near = golf_spaces::rounding::of(SIZE);
    let one = |a: &[Point3; 2], b: &[Point3; 2]| {
        let close = |p: Point3, q: Point3| (p - q).length() <= near;
        (close(a[0], b[0]) && close(a[1], b[1])) || (close(a[0], b[1]) && close(a[1], b[0]))
    };
    found.len() == expected.len() && expected.iter().all(|e| found.iter().any(|f| one(f, e)))
}

const MARK: [Point3; 2] = [Point3::new(-2., -3., 15.), Point3::new(3., 4., 15.)];

/// The edge whose middle is nearest `point`.
fn edge_at(part: &Part, point: Point3) -> ModellingEdge {
    *part
        .edges()
        .iter()
        .min_by(|a, b| {
            let d = |e: &&ModellingEdge| (e.centre(part).expect("a centre") - point).length();
            d(a).total_cmp(&d(b))
        })
        .expect("an edge")
}

#[test]
fn a_mark_is_on_its_face_and_bounds_nothing() {
    let part = marked();
    assert!(same_ends(&ends(&part), &[MARK]));
    assert_eq!(
        [
            part.faces().len(),
            part.edges().len(),
            part.vertices().len()
        ],
        [6, 12, 8]
    );
    assert!(part.is_valid());
    let top = top_of(&part);
    assert_eq!(top.marks(&part).expect("its marks").len(), 1);
    assert!(!part.marks()[0].is_closed(&part).expect("closed or not"));
}

#[test]
fn a_fillet_away_from_a_mark_keeps_it() {
    let mut part = marked();
    let edge = edge_at(&part, p(5., 10., 0.));
    part.fillet(&[edge], 1.).expect("the corner rounds");
    assert!(same_ends(&ends(&part), &[MARK]));
    assert!(part.is_valid());
}

/// The mark from (-2, -3) to (3, 4) crosses x = 2 at y = 2.6.
const CLIPPED_AT_2: [Point3; 2] = [Point3::new(-2., -3., 15.), Point3::new(2., 2.6, 15.)];

#[test]
fn a_fillet_that_trims_a_marked_face_clips_its_mark() {
    let mut part = marked();
    let edge = edge_at(&part, p(5., 0., 15.));
    part.fillet(&[edge], 3.).expect("the top edge rounds");
    assert!(same_ends(&ends(&part), &[CLIPPED_AT_2]));
    assert!(part.is_valid());
}

#[test]
fn a_chamfer_that_trims_a_marked_face_clips_its_mark() {
    let mut part = marked();
    let edge = edge_at(&part, p(5., 0., 15.));
    part.chamfer(&[edge], 3.).expect("the top edge is cut");
    assert!(same_ends(&ends(&part), &[CLIPPED_AT_2]));
    assert!(part.is_valid());
}

#[test]
fn an_offset_moves_every_face_off_its_surface_and_drops_the_mark() {
    let mut part = marked();
    let top = top_of(&part).debug_record_key();
    part.offset(1.).expect("the box grows");
    assert!(part.marks().is_empty());
    let record = part.debug_record().expect("a record");
    assert_eq!(record.dropped_marks.len(), 1);
    assert_eq!(
        (record.dropped_marks[0].0.from, record.dropped_marks[0].1),
        (top, 1)
    );
}

#[test]
fn a_shell_keeps_the_mark_on_its_outer_face() {
    let mut part = marked();
    let bottom = part.faces().lowest(&part, &Axis::Z).expect("its bottom")[0];
    part.shell(1., &[bottom]).expect("the box hollows");
    assert!(same_ends(&ends(&part), &[MARK]));
    assert!(part.is_valid());
}

#[test]
fn a_moved_scaled_or_mirrored_part_takes_its_marks_along() {
    let mut moved = marked();
    moved
        .move_by(&Location::translation(1., 2., 3.).expect("a move"))
        .expect("the part moves");
    assert!(same_ends(
        &ends(&moved),
        &[[p(-1., -1., 18.), p(4., 6., 18.)]]
    ));
    let placed = marked()
        .placed_at(&[Location::translation(0., 0., 10.).expect("a move")])
        .expect("a copy");
    assert!(same_ends(
        &ends(&placed[0]),
        &[[p(-2., -3., 25.), p(3., 4., 25.)]]
    ));
    let scaled = marked().scaled(2.).expect("twice the size");
    assert!(same_ends(
        &ends(&scaled),
        &[[p(-4., -6., 30.), p(6., 8., 30.)]]
    ));
    assert!(scaled.is_valid());
    let mut mirrored = marked();
    mirrored.mirror_by(&Plane::YZ).expect("the part mirrors");
    assert!(same_ends(
        &ends(&mirrored),
        &[[p(2., -3., 15.), p(-3., 4., 15.)]]
    ));
    assert!(mirrored.is_valid());
}

/// The mark crosses x = 0 at y = -0.2.
const CROSSING: Point3 = Point3::new(0., -0.2, 15.);

#[test]
fn a_cut_clips_the_mark_to_what_is_left_of_its_face() {
    let mut part = marked();
    let tool = Part::cuboid(
        20.,
        40.,
        40.,
        Some(&Location::translation(10., 0., 0.).expect("a move")),
    )
    .expect("a box");
    part.cut(&tool).expect("the right half goes");
    assert!(same_ends(&ends(&part), &[[MARK[0], CROSSING]]));
    assert!(part.is_valid());
}

#[test]
fn a_fuse_away_from_the_mark_keeps_it() {
    let mut part = marked();
    let tool = Part::cuboid(
        4.,
        4.,
        4.,
        Some(&Location::translation(0., 0., -15.).expect("a move")),
    )
    .expect("a box");
    part.fuse(&tool).expect("the boxes join");
    assert!(same_ends(&ends(&part), &[MARK]));
    assert!(part.is_valid());
}

#[test]
fn a_split_across_the_mark_leaves_a_mark_on_each_side() {
    let mut part = marked();
    let mark = part.marks()[0];
    part.split(&Plane::YZ, Keep::Both).expect("the box splits");
    assert_eq!(part.num_solids(), 2);
    let mut pieces = mark.resolve(&part).expect("the mark's pieces");
    pieces.sort_by_key(|piece| piece.debug_record_key());
    let mut marks = part.marks();
    marks.sort_by_key(|piece| piece.debug_record_key());
    assert_eq!(pieces, marks);
    assert!(same_ends(
        &ends(&part),
        &[[MARK[0], CROSSING], [CROSSING, MARK[1]]]
    ));
    assert!(part.is_valid());
}

#[test]
fn an_edge_made_from_a_mark_names_the_mark_as_its_source() {
    let mut part = Part::cuboid(10., 20., 30., None).expect("a box");
    let top = top_of(&part);
    // From the left side to the plane x = 0: the split makes it bound a region of the top.
    let chain = Chain::polyline(&[Point2::new(-5., 0.), Point2::new(0., 0.)])
        .and_then(|c| c.moved(&Location::translation(0., 0., 15.)?))
        .expect("a placed line");
    let made = part.add_mark(&top, &chain).expect("the line marks the top");
    let id = made[0].debug_record_key();
    assert_eq!(id.to_string(), "Mark(1v1)");
    assert_eq!(id.to_string().parse::<EntityId>(), Ok(id));
    part.split(&Plane::YZ, Keep::Both).expect("the box splits");
    assert!(part.marks().is_empty());
    let edge = edge_at(&part, p(-2.5, 0., 15.));
    let record = part.debug_record().expect("the split's record");
    assert!(
        record
            .sources
            .iter()
            .any(|s| s.entity == edge.debug_record_key() && s.from == id)
    );
}

#[test]
fn a_circle_marks_a_face_as_a_closed_mark() {
    let mut part = Part::cuboid(10., 20., 30., None).expect("a box");
    let top = top_of(&part);
    let circle = Sketch::circle(2.)
        .and_then(|s| s.moved(&Location::translation(0., 0., 15.)?))
        .expect("a placed circle");
    let made = part
        .add_mark_sketch(&top, &circle)
        .expect("the circle marks the top");
    assert_eq!(made.len(), 1);
    assert!(made[0].is_closed(&part).expect("closed or not"));
    assert_eq!(part.faces().len(), 6);
    assert!(part.is_valid());
}

/// A 10 x 20 sheet on the XY plane about (`at_x`, 0), marked from 2 left and 3 down of its middle
/// to 3 right and 4 up.
fn marked_sheet(at_x: f64) -> Part {
    let mut sheet = Sketch::rectangle(10., 20.)
        .and_then(|s| s.translated(at_x, 0.))
        .and_then(|s| s.face())
        .expect("a sheet");
    let face = sheet.faces()[0];
    let chain = Chain::polyline(&[Point2::new(at_x - 2., -3.), Point2::new(at_x + 3., 4.)])
        .expect("a line");
    sheet
        .add_mark(&face, &chain)
        .expect("the line marks the sheet");
    sheet
}

#[test]
fn a_thickened_sheet_keeps_the_mark_on_its_face() {
    let mut part = marked_sheet(0.);
    part.thicken(2.).expect("the sheet thickens");
    assert_eq!(part.num_solids(), 1);
    assert!(same_ends(&ends(&part), &[[p(-2., -3., 0.), p(3., 4., 0.)]]));
    assert!(part.is_valid());
}

#[test]
fn sewn_sheets_keep_their_marks() {
    let (a, b) = (marked_sheet(0.), marked_sheet(10.));
    let sewn = Part::sew(&[&a, &b], 1e-6).expect("the sheets sew");
    assert_eq!(sewn.num_sheets(), 1);
    assert!(same_ends(
        &ends(&sewn),
        &[
            [p(-2., -3., 0.), p(3., 4., 0.)],
            [p(8., -3., 0.), p(13., 4., 0.)]
        ]
    ));
    assert!(sewn.is_valid());
}

#[test]
fn a_marked_tool_gives_its_marks_to_the_faces_it_leaves() {
    // The marked box moved up by 20 fuses onto a plain box below it: the tool's top, untouched,
    // keeps its mark.
    let tool = {
        let mut part = marked();
        part.move_by(&Location::translation(0., 0., 20.).expect("a move"))
            .expect("the tool moves");
        part
    };
    let mut part = Part::cuboid(10., 20., 30., None).expect("a box");
    part.fuse(&tool).expect("the boxes join");
    assert!(same_ends(
        &ends(&part),
        &[[p(-2., -3., 35.), p(3., 4., 35.)]]
    ));
    assert!(part.is_valid());
}

#[test]
fn imprint_returns_the_marks_it_made() {
    let mut part = Part::cuboid(10., 20., 30., None).expect("a box");
    // A sheet at z = 0 from x = 0 to 10: its edge at x = 0 is inside the box, so its cuts on the
    // front and back end inside those faces.
    let sheet = Sketch::rectangle(10., 40.)
        .and_then(|s| s.translated(5., 0.))
        .and_then(|s| s.face())
        .expect("a sheet");
    let imprinted = part.imprint(&sheet).expect("the sheet imprints");
    assert_eq!(imprinted.marks.len(), 2);
    assert!(same_ends(
        &ends(&part),
        &[
            [p(0., -10., 0.), p(5., -10., 0.)],
            [p(0., 10., 0.), p(5., 10., 0.)]
        ]
    ));
    assert!(part.is_valid());
}

/// A line on the top of the 10 x 20 x 30 box, from `a` to `b` in its x and y.
fn top_line(a: [f64; 2], b: [f64; 2]) -> Chain {
    Chain::polyline(&[Point2::new(a[0], a[1]), Point2::new(b[0], b[1])])
        .and_then(|c| c.moved(&Location::translation(0., 0., 15.)?))
        .expect("a placed line")
}

#[test]
fn a_mark_handle_keeps_its_mark_when_another_mark_of_the_face_is_cut() {
    let mut part = Part::cuboid(10., 20., 30., None).expect("a box");
    let first = part
        .add_mark(&top_of(&part), &top_line([-4., -5.], [-4., 5.]))
        .expect("the first mark")[0];
    let second = part
        .add_mark(&top_of(&part), &top_line([2., -5.], [2., 5.]))
        .expect("the second mark")[0];
    let before = second.ends(&part).expect("the second mark's ends");
    // A third mark crosses the first, which is cut in two, so the second moves from second place to
    // third among the face's marks.
    part.add_mark(&top_of(&part), &top_line([-5., 0.], [-3., 0.]))
        .expect("the crossing mark");
    assert_eq!(
        first.resolve(&part).expect("the first mark's pieces").len(),
        2
    );
    assert_eq!(
        second.resolve(&part).expect("the second mark"),
        vec![second]
    );
    assert_eq!(second.ends(&part).expect("the second mark's ends"), before);
    let marks = top_of(&part).marks(&part).expect("the top's marks");
    assert_eq!(marks.iter().position(|mark| *mark == second), Some(2));
    let restored =
        Part::from_pickle_bytes(&part.pickle_bytes().expect("pickled")).expect("unpickled");
    let saved = ModellingMark::from_saved_in(&second.saved().expect("saved handle"), &restored)
        .expect("restored handle");
    assert_eq!(
        saved.ends(&restored).expect("the restored mark's ends"),
        before
    );
}

#[test]
fn the_marks_an_imprint_makes_follow_a_later_edit() {
    let mut part = Part::cuboid(10., 20., 30., None).expect("a box");
    let sheet = Sketch::rectangle(10., 40.)
        .and_then(|s| s.translated(5., 0.))
        .and_then(|s| s.face())
        .expect("a sheet");
    let imprinted = part.imprint(&sheet).expect("the sheet imprints");
    part.move_by(&Location::translation(0., 0., 1.).expect("a move"))
        .expect("the part moves");
    let moved = imprinted
        .marks
        .iter()
        .map(|mark| {
            let [now] = <[ModellingMark; 1]>::try_from(mark.resolve(&part).expect("resolves"))
                .expect("one mark");
            now.ends(&part).expect("its ends")
        })
        .collect::<Vec<_>>();
    assert!(same_ends(
        &moved,
        &[
            [p(0., -10., 1.), p(5., -10., 1.)],
            [p(0., 10., 1.), p(5., 10., 1.)]
        ]
    ));
}

/// How high the bodies of the helical marks' tests are, from z = 0.
const BODY_HEIGHT: f64 = 4.;

/// The radii at z = 0 and at [`BODY_HEIGHT`] of a cylinder, and of cones of a 1 in 16 and a 1 in
/// 4 taper on the diameter.
const SIDES: [[f64; 2]; 3] = [[3., 3.], [3., 2.875], [3., 2.5]];

/// The radius at height `z` of the side with `radii` at its bottom and top.
fn radius_at(radii: [f64; 2], z: f64) -> f64 {
    radii[0] + (radii[1] - radii[0]) * z / BODY_HEIGHT
}

/// A sheet swept along `turns` turns of a helix rising 1 a turn from z = `z` on the side with
/// `radii`, across that side from 0.1 inside it to 0.1 outside.
fn helical_sheet(radii: [f64; 2], turns: f64, z: f64) -> Part {
    let start = radius_at(radii, z);
    let at = Location::translation(0., 0., z).expect("a translation");
    let path = golf_modelling_api::Path::helix_tapered_placed(
        start,
        radius_at(radii, z + turns),
        1.,
        turns,
        &at,
    )
    .expect("a helix");
    Chain::polyline(&[Point2::new(start - 0.1, 0.), Point2::new(start + 0.1, 0.)])
        .and_then(|c| c.placed_on(&Plane::XZ))
        .and_then(|c| c.moved(&at))
        .and_then(|c| c.sweep_open_with(&path, golf_modelling_api::FrameMode::Frenet))
        .expect("a helical sheet")
}

/// A cylinder or cone with `radii` at z = 0 and [`BODY_HEIGHT`], turned `angle` degrees about z,
/// which moves where its side's parameters start.
fn turned_body(radii: [f64; 2], angle: f64) -> Part {
    let mut part = Location::translation(0., 0., BODY_HEIGHT / 2.)
        .and_then(|at| match radii[0] == radii[1] {
            true => Part::cylinder(radii[0], BODY_HEIGHT, Some(&at)),
            false => Part::cone(radii[0], radii[1], BODY_HEIGHT, Some(&at)),
        })
        .expect("a cylinder or cone");
    Location::rotation(0., 0., angle)
        .and_then(|turn| part.move_by(&turn))
        .expect("a turn about z");
    part
}

/// Imprints each sheet on `part` in turn, and checks that the marks rise `rise` in all, that the
/// part is valid and that its volume does not change.
fn assert_marks_rise(mut part: Part, sheets: &[Part], rise: f64, case: &str) {
    let volume = part.volume().expect("a volume");
    for sheet in sheets {
        part.imprint(sheet)
            .unwrap_or_else(|e| panic!("{case}: the sheet imprints: {e}"));
    }
    assert!(part.is_valid(), "{case}");
    let after = part.volume().expect("a volume");
    assert!(
        (after - volume).abs() <= golf_spaces::rounding::of(volume),
        "{case}: volume {volume} became {after}"
    );
    let marked = ends(&part)
        .iter()
        .map(|[a, b]| (a.z - b.z).abs())
        .sum::<f64>();
    assert!(
        (marked - rise).abs() <= golf_spaces::rounding::of(SIZE),
        "{case}: the marks rise {marked}, not {rise}"
    );
}

#[test]
fn a_helical_sheet_marks_a_cylinder_or_cone_wherever_its_side_s_parameters_start() {
    // Each helix ends, or crosses its middle turn, where the side's parameters start or end.
    for radii in SIDES {
        for (turns, angle) in [(1.25, 0.), (1.25, 90.), (1.25, -90.), (1.5, 0.), (2., 0.)] {
            assert_marks_rise(
                turned_body(radii, angle),
                &[helical_sheet(radii, turns, 0.25)],
                turns,
                &format!("{turns} turns on radii {radii:?} turned {angle} degrees"),
            );
        }
    }
}

#[test]
fn a_helical_mark_carries_on_from_one_that_ends_where_it_starts() {
    for radii in SIDES {
        assert_marks_rise(
            turned_body(radii, 0.),
            &[
                helical_sheet(radii, 1., 0.25),
                helical_sheet(radii, 1., 1.25),
            ],
            2.,
            &format!("two turns, one after the other, on radii {radii:?}"),
        );
    }
}
