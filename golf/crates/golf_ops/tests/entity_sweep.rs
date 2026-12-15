/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */
#![allow(clippy::disallowed_methods, reason = "tests use the system math")]

//! The sweeps of a part's own faces, edges and vertices in CONTRACT.md.

use core::f64::consts::FRAC_PI_2;
use core::f64::consts::PI;

use golf_core::part::EdgeKey;
use golf_core::part::FaceKey;
use golf_core::part::Issue;
use golf_core::part::Part;
use golf_core::part::VertexKey;
use golf_ops::Entities;
use golf_ops::Motion;
use golf_ops::OpError;
use golf_ops::Pieces;
use golf_ops::sweep_entities;
use golf_spaces::Point3;
use golf_spaces::Vector3;

/// How near a measured volume, area or length must be to its closed form, relative to it.
const MEASURE: f64 = 1e-9;

fn near(measured: f64, exact: f64) -> bool {
    (measured - exact).abs() <= MEASURE * exact
}

/// The cube of side 10 from the origin.
fn cube() -> Part {
    golf_ops::cuboid(10., 10., 10.).expect("a cube").0
}

/// The face of the cube whose plane holds `at`, the middle of one of its faces.
fn face_at(part: &Part, at: Point3) -> FaceKey {
    part.faces()
        .map(|(face, _)| face)
        .find(|&face| {
            let surface = part.face(face).expect("a face").surface_local();
            let local = surface.isometry.inverse_transform_point(at);
            local.z.abs() <= golf_core::part::BASE_TOLERANCE
        })
        .expect("a face there")
}

/// The edge of `part` from `a` to `b`, either way.
fn edge_between(part: &Part, a: Point3, b: Point3) -> EdgeKey {
    part.edges()
        .find(|(_, edge)| {
            let [p, q] = edge.vertex_positions_local();
            let close = |p: Point3, q: Point3| (p - q).length() <= golf_core::part::BASE_TOLERANCE;
            close(p, a) && close(q, b) || close(p, b) && close(q, a)
        })
        .map(|(edge, _)| edge)
        .expect("an edge there")
}

fn vertex_at(part: &Part, at: Point3) -> VertexKey {
    part.vertices()
        .find(|(_, vertex)| (vertex.point_local() - at).length() <= golf_core::part::BASE_TOLERANCE)
        .map(|(vertex, _)| vertex)
        .expect("a vertex there")
}

/// Each piece's volume and centre of mass, with whether it is in the part swept.
fn pieces_measured(pieces: &Pieces) -> Vec<(f64, Point3, bool)> {
    pieces
        .pieces
        .iter()
        .map(|piece| {
            let (alone, _) = pieces
                .part
                .fork_bodies(&[piece.body])
                .expect("the piece is a body of the part");
            let mass = alone.mass_properties().expect("every face has a domain");
            let centre = mass.centre.expect("a solid has a centre");
            (mass.volume, centre, piece.in_target)
        })
        .collect()
}

fn faces(faces: Vec<FaceKey>) -> Entities {
    Entities {
        faces,
        ..Entities::default()
    }
}

#[test]
fn the_top_of_a_cube_moved_up_sweeps_a_prism_on_it() -> Result<(), OpError> {
    let cube = cube();
    let top = face_at(&cube, Point3::new(5., 5., 10.));
    let pieces = sweep_entities(&cube, &faces(vec![top]), Motion::Translate(Vector3::Z * 5.))?;
    assert_eq!(pieces.part.validate(), Vec::<Issue>::new());
    let measured = pieces_measured(&pieces);
    assert_eq!(measured.len(), 2);
    assert!(near(measured[0].0, 1000.) && measured[0].2);
    assert!(near(measured[1].0, 500.) && !measured[1].2);
    assert!((measured[1].1 - Point3::new(5., 5., 12.5)).length() <= MEASURE * 10.);
    assert_eq!(pieces.shared.len(), 1);
    Ok(())
}

#[test]
fn the_top_of_a_cube_moved_on_a_slant_sweeps_a_slanted_prism() -> Result<(), OpError> {
    let cube = cube();
    let top = face_at(&cube, Point3::new(5., 5., 10.));
    let pieces = sweep_entities(
        &cube,
        &faces(vec![top]),
        Motion::Translate(Vector3::new(4., 0., 5.)),
    )?;
    let measured = pieces_measured(&pieces);
    assert_eq!(measured.len(), 2);
    // Base 100, height 5; the centre moves half the slant.
    assert!(near(measured[1].0, 500.));
    assert!((measured[1].1 - Point3::new(7., 5., 12.5)).length() <= MEASURE * 10.);
    assert_eq!(pieces.shared.len(), 1);
    Ok(())
}

#[test]
fn the_top_of_a_cube_moved_down_splits_the_cube() -> Result<(), OpError> {
    let cube = cube();
    let top = face_at(&cube, Point3::new(5., 5., 10.));
    let pieces = sweep_entities(
        &cube,
        &faces(vec![top]),
        Motion::Translate(-Vector3::Z * 4.),
    )?;
    let measured = pieces_measured(&pieces);
    // The cube less the prism, and the prism, which is all inside the cube.
    let volumes = measured.iter().map(|m| m.0).collect::<Vec<_>>();
    assert_eq!(volumes.len(), 2);
    assert!(near(volumes[0], 600.) && near(volumes[1], 400.));
    assert_eq!(pieces.shared.len(), 1);
    Ok(())
}

/// The area of the faces of `pieces`' sheets.
fn sheet_area(pieces: &Pieces) -> f64 {
    let owners = pieces
        .part
        .sheets()
        .map(|(sheet, _)| golf_core::part::Owner::Sheet(sheet))
        .collect::<Vec<_>>();
    let (sheets, _) = pieces
        .part
        .fork_owners(&owners)
        .expect("the part's sheets alone");
    sheets
        .mass_properties()
        .expect("every face has a domain")
        .area
}

#[test]
fn a_face_moved_along_its_plane_sweeps_a_sheet_in_it() -> Result<(), OpError> {
    let cube = cube();
    let top = face_at(&cube, Point3::new(5., 5., 10.));
    let pieces = sweep_entities(&cube, &faces(vec![top]), Motion::Translate(Vector3::X * 5.))?;
    assert_eq!(pieces.part.validate(), Vec::<Issue>::new());
    assert_eq!(pieces.part.bodies().count(), 1);
    assert_eq!(pieces.part.sheets().count(), 1);
    // The square and its copy 5 along x cover a rectangle 15 by 10.
    assert!(near(sheet_area(&pieces), 150.));
    Ok(())
}

#[test]
fn a_face_turned_about_its_normal_sweeps_a_sheet_in_its_plane() -> Result<(), OpError> {
    let cube = cube();
    let top = face_at(&cube, Point3::new(5., 5., 10.));
    let pieces = sweep_entities(
        &cube,
        &faces(vec![top]),
        Motion::Turn {
            origin: Point3::ZERO,
            direction: Vector3::Z,
            angle: FRAC_PI_2,
        },
    )?;
    assert_eq!(pieces.part.validate(), Vec::<Issue>::new());
    assert_eq!(pieces.part.sheets().count(), 1);
    // About its corner, the square covers the half disk of radius 10 and, between radii 10 and
    // 10√2, angles from acos(10 / r) to π - acos(10 / r): 50π + 50π - 2 (25π - 50).
    assert!(near(sheet_area(&pieces), 50. * PI + 100.));
    Ok(())
}

#[test]
fn an_edge_moved_along_itself_sweeps_a_longer_line() -> Result<(), OpError> {
    let cube = cube();
    let edge = edge_between(&cube, Point3::new(0., 0., 10.), Point3::new(10., 0., 10.));
    let pieces = sweep_entities(
        &cube,
        &Entities {
            edges: vec![edge],
            ..Entities::default()
        },
        Motion::Translate(Vector3::X * -4.),
    )?;
    assert_eq!(pieces.part.validate(), Vec::<Issue>::new());
    assert_eq!(pieces.part.wireframes().count(), 1);
    let ends = [Point3::new(-4., 0., 10.), Point3::new(10., 0., 10.)];
    let line = pieces
        .part
        .edges()
        .map(|(_, edge)| edge)
        .find(|edge| {
            let [p, q] = edge.vertex_positions_local();
            let at = |p: Point3, q: Point3| (p - q).length() <= golf_core::part::BASE_TOLERANCE;
            at(p, ends[0]) && at(q, ends[1]) || at(p, ends[1]) && at(q, ends[0])
        })
        .expect("the line from the edge's start moved to its end");
    assert!(near(line.length(), 14.));
    Ok(())
}

#[test]
fn an_edge_on_the_axis_stays_itself() -> Result<(), OpError> {
    let cube = cube();
    let edge = edge_between(&cube, Point3::ZERO, Point3::new(0., 0., 10.));
    let pieces = sweep_entities(
        &cube,
        &Entities {
            edges: vec![edge],
            ..Entities::default()
        },
        Motion::Turn {
            origin: Point3::ZERO,
            direction: Vector3::Z,
            angle: FRAC_PI_2,
        },
    )?;
    assert_eq!(pieces.part.validate(), Vec::<Issue>::new());
    assert_eq!(pieces.part.wireframes().count(), 1);
    assert_eq!(pieces.part.sheets().count(), 0);
    Ok(())
}

#[test]
fn an_edge_across_the_axis_in_a_plane_with_it_sweeps_two_cones() -> Result<(), OpError> {
    // The axis along (1, 0, 1) through (5, 0, 0) crosses the edge along x at its middle at 45°:
    // each half, 5 long, sweeps a cone whose rim is 5 sin 45° from the axis, of area
    // α · 5 sin 45° · 5 / 2.
    let cube = cube();
    let edge = edge_between(&cube, Point3::ZERO, Point3::new(10., 0., 0.));
    let angle = FRAC_PI_2;
    let pieces = sweep_entities(
        &cube,
        &Entities {
            edges: vec![edge],
            ..Entities::default()
        },
        Motion::Turn {
            origin: Point3::new(5., 0., 0.),
            direction: Vector3::new(1., 0., 1.),
            angle,
        },
    )?;
    assert_eq!(pieces.part.validate(), Vec::<Issue>::new());
    assert_eq!(pieces.part.sheets().count(), 2);
    assert!(near(sheet_area(&pieces), angle * 25. / 2_f64.sqrt()));
    Ok(())
}

#[test]
fn a_vertex_on_the_axis_stays_a_point() -> Result<(), OpError> {
    let cube = cube();
    let corner = vertex_at(&cube, Point3::new(0., 0., 10.));
    let pieces = sweep_entities(
        &cube,
        &Entities {
            vertices: vec![corner],
            ..Entities::default()
        },
        Motion::Turn {
            origin: Point3::ZERO,
            direction: Vector3::Z,
            angle: FRAC_PI_2,
        },
    )?;
    assert_eq!(pieces.part.validate(), Vec::<Issue>::new());
    assert_eq!(pieces.part.wireframes().count(), 1);
    assert_eq!(pieces.part.edges().count(), 12);
    assert_eq!(pieces.part.vertices().count(), 9);
    Ok(())
}

#[test]
fn two_faces_sweep_two_solids_that_share_the_face_their_edge_sweeps() -> Result<(), OpError> {
    let cube = cube();
    let top = face_at(&cube, Point3::new(5., 5., 10.));
    let side = face_at(&cube, Point3::new(10., 5., 5.));
    let pieces = sweep_entities(
        &cube,
        &faces(vec![top, side]),
        Motion::Translate(Vector3::new(5., 0., 5.)),
    )?;
    assert_eq!(pieces.part.validate(), Vec::<Issue>::new());
    let measured = pieces_measured(&pieces);
    let volumes = measured.iter().map(|m| (m.0, m.2)).collect::<Vec<_>>();
    assert_eq!(volumes.len(), 3);
    assert!(near(volumes[0].0, 1000.) && volumes[0].1);
    assert!(near(volumes[1].0, 500.) && !volumes[1].1);
    assert!(near(volumes[2].0, 500.) && !volumes[2].1);
    // Each prism lies on the cube, and on the other along the parallelogram the edge between the
    // faces sweeps.
    assert_eq!(pieces.shared.len(), 3);
    Ok(())
}

#[test]
fn two_faces_whose_solids_overlap_are_split_against_each_other() -> Result<(), OpError> {
    let cube = cube();
    let top = face_at(&cube, Point3::new(5., 5., 10.));
    let side = face_at(&cube, Point3::new(10., 5., 5.));
    let pieces = sweep_entities(
        &cube,
        &faces(vec![top, side]),
        Motion::Translate(Vector3::new(-5., 0., 5.)),
    )?;
    assert_eq!(pieces.part.validate(), Vec::<Issue>::new());
    let measured = pieces_measured(&pieces);
    let flags = pieces
        .pieces
        .iter()
        .map(|p| (p.in_target, p.in_tool))
        .collect::<Vec<_>>();
    assert_eq!(
        flags,
        [(true, false), (true, true), (false, true), (false, true)]
    );
    // The side's prism is x from 5 to 10 and z from 10 - x to 20 - x: 375 of it in the cube and
    // 125 in the top's prism.
    for (m, volume) in measured.iter().zip([625., 375., 375., 125.]) {
        assert!(near(m.0, volume), "{} against {volume}", m.0);
    }
    Ok(())
}

#[test]
fn a_side_of_a_cube_on_the_axis_turned_a_quarter_sweeps_a_quarter_cylinder() -> Result<(), OpError>
{
    let cube = cube();
    let side = face_at(&cube, Point3::new(0., 5., 5.));
    let pieces = sweep_entities(
        &cube,
        &faces(vec![side]),
        Motion::Turn {
            origin: Point3::ZERO,
            direction: Vector3::Z,
            angle: FRAC_PI_2,
        },
    )?;
    assert_eq!(pieces.part.validate(), Vec::<Issue>::new());
    let measured = pieces_measured(&pieces);
    assert_eq!(measured.len(), 2);
    assert!(near(measured[1].0, 250. * PI));
    // Turning anticlockwise about z carries the face at x = 0 to y = 0 on the side of negative x.
    let centre = measured[1].1;
    let out = 40. / (3. * PI);
    assert!((centre - Point3::new(-out, out, 5.)).length() <= MEASURE * 10.);
    assert_eq!(pieces.shared.len(), 1);
    Ok(())
}

#[test]
fn an_edge_on_the_axis_turned_a_quarter_sweeps_a_quarter_disk() -> Result<(), OpError> {
    let cube = cube();
    let edge = edge_between(&cube, Point3::new(0., 0., 10.), Point3::new(0., 10., 10.));
    let pieces = sweep_entities(
        &cube,
        &Entities {
            edges: vec![edge],
            ..Entities::default()
        },
        Motion::Turn {
            origin: Point3::ZERO,
            direction: Vector3::Z,
            angle: FRAC_PI_2,
        },
    )?;
    assert_eq!(pieces.part.validate(), Vec::<Issue>::new());
    assert_eq!(pieces.part.sheets().count(), 1);
    let area = pieces.part.mass_properties().expect("measured").area;
    assert!(near(area, 600. + 25. * PI));
    // The quarter disk lies on the side of negative x.
    let quarter = pieces.part.faces().map(|(face, _)| face).find(|&face| {
        let (_, inside) = pieces
            .part
            .face(face)
            .expect("a face")
            .point_inside_local()
            .expect("a point inside");
        inside.x < 0.
    });
    assert!(quarter.is_some());
    Ok(())
}

#[test]
fn an_edge_moved_on_a_slant_sweeps_a_parallelogram() -> Result<(), OpError> {
    let cube = cube();
    let edge = edge_between(&cube, Point3::new(0., 0., 10.), Point3::new(10., 0., 10.));
    let pieces = sweep_entities(
        &cube,
        &Entities {
            edges: vec![edge],
            ..Entities::default()
        },
        Motion::Translate(Vector3::new(3., -4., 0.)),
    )?;
    assert_eq!(pieces.part.validate(), Vec::<Issue>::new());
    // Base 10 along x, height 4 across it.
    let area = pieces.part.mass_properties().expect("measured").area;
    assert!(near(area, 600. + 40.));
    Ok(())
}

#[test]
fn a_vertex_moved_sweeps_a_line_and_turned_sweeps_an_arc() -> Result<(), OpError> {
    let cube = cube();
    let corner = vertex_at(&cube, Point3::new(10., 0., 10.));
    let entities = Entities {
        vertices: vec![corner],
        ..Entities::default()
    };
    let moved = sweep_entities(
        &cube,
        &entities,
        Motion::Translate(Vector3::new(0., 3., 4.)),
    )?;
    let turned = sweep_entities(
        &cube,
        &entities,
        Motion::Turn {
            origin: Point3::ZERO,
            direction: Vector3::Z,
            angle: -FRAC_PI_2,
        },
    )?;
    for (pieces, length, end) in [
        (&moved, 5., Point3::new(10., 3., 14.)),
        (&turned, 5. * PI, Point3::new(0., -10., 10.)),
    ] {
        assert_eq!(pieces.part.validate(), Vec::<Issue>::new());
        assert_eq!(pieces.part.wireframes().count(), 1);
        assert_eq!(pieces.part.edges().count(), 13);
        let swept = pieces
            .part
            .edges()
            .map(|(_, edge)| edge)
            .find(|edge| {
                edge.vertex_positions_local()
                    .iter()
                    .any(|p| (*p - end).length() <= golf_core::part::BASE_TOLERANCE)
            })
            .unwrap_or_else(|| {
                panic!(
                    "no edge ends at {end:?}: {:?}",
                    pieces
                        .part
                        .edges()
                        .map(|(_, e)| e.vertex_positions_local())
                        .collect::<Vec<_>>()
                )
            });
        assert!(near(swept.length(), length));
    }
    Ok(())
}

#[test]
fn the_edges_and_vertices_of_a_face_swept_add_nothing() -> Result<(), OpError> {
    let cube = cube();
    let top = face_at(&cube, Point3::new(5., 5., 10.));
    let edge = edge_between(&cube, Point3::new(0., 0., 10.), Point3::new(10., 0., 10.));
    let corner = vertex_at(&cube, Point3::new(10., 10., 10.));
    let pieces = sweep_entities(
        &cube,
        &Entities {
            faces: vec![top, top],
            edges: vec![edge],
            vertices: vec![corner],
        },
        Motion::Translate(Vector3::Z * 5.),
    )?;
    assert_eq!(pieces.part.sheets().count(), 0);
    assert_eq!(pieces.part.wireframes().count(), 0);
    assert_eq!(pieces.part.bodies().count(), 2);
    Ok(())
}

#[test]
fn the_face_of_a_sheet_moved_becomes_a_solid_in_its_place() -> Result<(), OpError> {
    let cube = cube();
    let top = face_at(&cube, Point3::new(5., 5., 10.));
    let (mut sheet, _) = cube.fork()?;
    let mut operation = golf_core::part::Operation::new(sheet)?;
    golf_ops::apply_sheets_from_faces(&mut operation, &[top])?;
    (sheet, _) = operation.commit()?;
    let face = sheet.faces().next().expect("one face").0;
    let pieces = sweep_entities(
        &sheet,
        &faces(vec![face]),
        Motion::Translate(Vector3::Z * 3.),
    )?;
    assert_eq!(pieces.part.validate(), Vec::<Issue>::new());
    assert_eq!(pieces.part.sheets().count(), 0);
    let measured = pieces_measured(&pieces);
    assert_eq!(measured.len(), 1);
    assert!(near(measured[0].0, 300.) && !measured[0].2);
    Ok(())
}

#[test]
fn a_face_of_a_sheet_swept_leaves_its_other_faces() -> Result<(), OpError> {
    let cube = cube();
    let top = face_at(&cube, Point3::new(5., 5., 10.));
    let side = face_at(&cube, Point3::new(10., 5., 5.));
    let (mut sheet, _) = cube.fork()?;
    let mut operation = golf_core::part::Operation::new(sheet)?;
    golf_ops::apply_sheets_from_faces(&mut operation, &[top, side])?;
    (sheet, _) = operation.commit()?;
    let top = face_at(&sheet, Point3::new(5., 5., 10.));
    let pieces = sweep_entities(
        &sheet,
        &faces(vec![top]),
        Motion::Translate(Vector3::Z * 3.),
    )?;
    assert_eq!(pieces.part.validate(), Vec::<Issue>::new());
    assert_eq!(pieces.part.sheets().count(), 1);
    assert_eq!(pieces.part.bodies().count(), 1);
    assert!(near(sheet_area(&pieces), 100.));
    Ok(())
}

#[test]
fn an_edge_off_the_axis_in_a_plane_with_it_sweeps_a_cone_frustum() -> Result<(), OpError> {
    let cube = cube();
    let edge = edge_between(&cube, Point3::ZERO, Point3::new(10., 0., 0.));
    let pieces = sweep_entities(
        &cube,
        &Entities {
            edges: vec![edge],
            ..Entities::default()
        },
        Motion::Turn {
            origin: Point3::new(0., 0., -20.),
            direction: Vector3::new(1., 0., 1.),
            angle: FRAC_PI_2,
        },
    )?;
    assert_eq!(pieces.part.validate(), Vec::<Issue>::new());
    // The ends are 10√2 and 5√2 from the axis, 10 apart: a quarter of π (r1 + r2) 10.
    let root = 2_f64.sqrt();
    assert!(near(sheet_area(&pieces), 37.5 * root * PI));
    Ok(())
}

#[test]
fn a_side_on_the_axis_turned_all_the_way_round_sweeps_a_cylinder() -> Result<(), OpError> {
    let cube = cube();
    let side = face_at(&cube, Point3::new(0., 5., 5.));
    let pieces = sweep_entities(
        &cube,
        &faces(vec![side]),
        Motion::Turn {
            origin: Point3::ZERO,
            direction: Vector3::Z,
            angle: 2. * PI,
        },
    )?;
    assert_eq!(pieces.part.validate(), Vec::<Issue>::new());
    let measured = pieces_measured(&pieces);
    let volumes = measured.iter().map(|m| (m.0, m.2)).collect::<Vec<_>>();
    assert_eq!(volumes.len(), 3);
    assert!(near(volumes[0].0, 1000. - 250. * PI) && volumes[0].1);
    assert!(near(volumes[1].0, 250. * PI) && volumes[1].1);
    assert!(near(volumes[2].0, 750. * PI) && !volumes[2].1);
    Ok(())
}

/// A sheet of the disk of radius 9 about (1, 2) in the plane z = 0.
fn disk() -> Part {
    let circle = golf_core::geometry::Circle::full(9.).expect("a positive radius");
    let pcurve = golf_core::geometry::Pcurve::new(
        golf_core::geometry::Curve::Circle(circle),
        golf_spaces::Rigid::new(golf_spaces::Isometry2::from_translation(
            golf_spaces::Vector2::new(1., 2.),
        ))
        .expect("a shift"),
    );
    let region = golf_sketch::Region {
        outer: golf_sketch::Wire {
            curves: vec![golf_sketch::WireCurve {
                pcurve,
                reversed: false,
            }],
            closed: true,
        },
        holes: vec![],
    };
    golf_ops::face_from_region(&region, &golf_core::geometry::Isometry::<3>::IDENTITY)
        .expect("a disk")
        .0
}

#[test]
fn a_disk_moved_along_its_plane_sweeps_a_slot() -> Result<(), OpError> {
    let disk = disk();
    let face = disk.faces().next().expect("one face").0;
    let pieces = sweep_entities(
        &disk,
        &faces(vec![face]),
        Motion::Translate(Vector3::X * 12.9),
    )?;
    assert_eq!(pieces.part.validate(), Vec::<Issue>::new());
    assert!(near(sheet_area(&pieces), 81. * PI + 18. * 12.9));
    Ok(())
}

#[test]
fn a_disk_turned_round_a_point_inside_it_covers_the_disk_that_point_reaches() -> Result<(), OpError>
{
    let disk = disk();
    let face = disk.faces().next().expect("one face").0;
    let pieces = sweep_entities(
        &disk,
        &faces(vec![face]),
        Motion::Turn {
            origin: Point3::new(-5., 0., 0.),
            direction: Vector3::Z,
            angle: 2. * PI,
        },
    )?;
    assert_eq!(pieces.part.validate(), Vec::<Issue>::new());
    // The far side of the disk is 9 + √40 from the centre of the turn.
    let reach = 9. + 40_f64.sqrt();
    assert!(near(sheet_area(&pieces), PI * reach * reach));
    Ok(())
}

#[test]
fn an_edge_skew_to_the_axis_sweeps_part_of_a_hyperboloid() -> Result<(), OpError> {
    let cube = cube();
    let edge = edge_between(&cube, Point3::new(0., 0., 10.), Point3::new(10., 0., 10.));
    let pieces = sweep_entities(
        &cube,
        &Entities {
            edges: vec![edge],
            ..Entities::default()
        },
        Motion::Turn {
            origin: Point3::new(0., -5., 0.),
            direction: Vector3::new(1., 0., 1.),
            angle: FRAC_PI_2,
        },
    )?;
    assert_eq!(pieces.part.validate(), Vec::<Issue>::new());
    assert_eq!(pieces.part.sheets().count(), 1);
    // The edge is 5 from the axis at its end (10, 0, 10), at 45° to it: a point s along it from
    // there moves at √(25 cos²45° + s² sin²45°) per radian across it, so the area is
    // (π/2) / √2 ∫₀¹⁰ √(25 + s²) ds.
    let integral = 5. * 125_f64.sqrt() + 12.5 * 2_f64.asinh();
    assert!(near(
        sheet_area(&pieces),
        FRAC_PI_2 / 2_f64.sqrt() * integral
    ));
    Ok(())
}

/// The volume of the solids of `pieces` inside the faces' solids.
fn swept_volume(pieces: &Pieces) -> f64 {
    pieces_measured(pieces)
        .iter()
        .zip(&pieces.pieces)
        .filter(|(_, piece)| piece.in_tool)
        .map(|(m, _)| m.0)
        .sum()
}

#[test]
fn a_face_turned_about_a_skew_axis_beside_it_sweeps_its_moment_times_the_angle()
-> Result<(), OpError> {
    // About the axis along (1, 0, 1) through (0, -5, 0), a point of the top at y moves off its
    // plane at (y + 5) / √2 per radian, never along it, so the top sweeps the angle times
    // ∫ (y + 5) / √2 over it, 1000 / √2. The larger turn takes two steps.
    for angle in [PI / 12., 0.75 * PI] {
        let cube = cube();
        let top = face_at(&cube, Point3::new(5., 5., 10.));
        let pieces = sweep_entities(
            &cube,
            &faces(vec![top]),
            Motion::Turn {
                origin: Point3::new(0., -5., 0.),
                direction: Vector3::new(1., 0., 1.),
                angle,
            },
        )?;
        assert_eq!(pieces.part.validate(), Vec::<Issue>::new());
        let volume = swept_volume(&pieces);
        let exact = angle * 1000. / 2_f64.sqrt();
        assert!(near(volume, exact), "{volume} against {exact} for {angle}");
    }
    Ok(())
}

#[test]
fn a_face_turned_about_a_skew_axis_through_its_corner_sweeps_its_moment_times_the_angle()
-> Result<(), OpError> {
    // About the axis along (1, 0, 1) through the corner (0, 0, 10), a point of the top at y moves
    // off its plane at y / √2 per radian, so the top sweeps the angle times 500 / √2. Its sides
    // from that corner meet the axis there.
    let angle = PI / 12.;
    let cube = cube();
    let top = face_at(&cube, Point3::new(5., 5., 10.));
    let pieces = sweep_entities(
        &cube,
        &faces(vec![top]),
        Motion::Turn {
            origin: Point3::new(0., 0., 10.),
            direction: Vector3::new(1., 0., 1.),
            angle,
        },
    )?;
    assert_eq!(pieces.part.validate(), Vec::<Issue>::new());
    let volume = swept_volume(&pieces);
    let exact = angle * 500. / 2_f64.sqrt();
    assert!(near(volume, exact), "{volume} against {exact}");
    Ok(())
}

#[test]
fn a_face_cut_in_half_by_the_turn_sweeps_the_area_its_section_covers() -> Result<(), OpError> {
    // About the axis along x through (0, 5, 20), a point of the top at y moves off its plane at
    // y - 5 per radian, so the top is cut along y = 5. Across x the top is a segment 10 from the
    // centre of the turn; the point of it at r from that centre on either side of y = 5 covers the
    // angles [±β, ±β + α] with cos β = 10 / r, which overlap where 2β < α. Over r from 10 to √125
    // the area covered is 25α less the overlap 100 (tan(α / 2) - α / 2).
    for angle in [PI / 12., PI / 4.] {
        let cube = cube();
        let top = face_at(&cube, Point3::new(5., 5., 10.));
        let pieces = sweep_entities(
            &cube,
            &faces(vec![top]),
            Motion::Turn {
                origin: Point3::new(0., 5., 20.),
                direction: Vector3::X,
                angle,
            },
        )?;
        assert_eq!(pieces.part.validate(), Vec::<Issue>::new());
        let volume = swept_volume(&pieces);
        let exact = 10. * (75. * angle - 100. * (angle / 2.).tan());
        assert!(near(volume, exact), "{volume} against {exact} for {angle}");
    }
    Ok(())
}

#[test]
fn a_face_across_an_axis_in_its_plane_turns_each_side() -> Result<(), OpError> {
    // About the line y = 5 of the top, each side, 5 wide and 10 long, turns a quarter of the
    // cylinder of radius 5 about it: 10 · 25π / 4 each.
    let cube = cube();
    let top = face_at(&cube, Point3::new(5., 5., 10.));
    let pieces = sweep_entities(
        &cube,
        &faces(vec![top]),
        Motion::Turn {
            origin: Point3::new(0., 5., 10.),
            direction: Vector3::X,
            angle: FRAC_PI_2,
        },
    )?;
    assert_eq!(pieces.part.validate(), Vec::<Issue>::new());
    assert!(near(swept_volume(&pieces), 125. * PI));
    Ok(())
}

#[test]
fn a_circle_turned_half_a_turn_about_its_diameter_sweeps_its_sphere_once() -> Result<(), OpError> {
    let disk = disk();
    let edge = disk.edges().next().expect("one edge").0;
    let turn = |angle: f64| {
        sweep_entities(
            &disk,
            &Entities {
                edges: vec![edge],
                ..Entities::default()
            },
            Motion::Turn {
                origin: Point3::new(1., 2., 0.),
                direction: Vector3::X,
                angle,
            },
        )
    };
    // The disk's sheet stays, beside the two halves of the sphere its halves sweep.
    let pieces = turn(PI)?;
    assert_eq!(pieces.part.validate(), Vec::<Issue>::new());
    assert_eq!(pieces.part.sheets().count(), 3);
    assert!(near(sheet_area(&pieces), 4. * PI * 81. + PI * 81.));
    assert!(matches!(turn(1.5 * PI), Err(OpError::Unsupported(_))));
    Ok(())
}

#[test]
fn a_circle_turned_far_about_an_axis_across_it_off_its_centre_sweeps_both_sides()
-> Result<(), OpError> {
    // About the line y = 6 of the disk's plane, 4 from its centre, a point of its circle at angle
    // θ is 4 + 9 sin θ from the axis, so turning α sweeps α · 9 ∫ |4 + 9 sin θ| dθ, which is
    // 9α (16β + 4√65) for sin β = 4 / 9. The pieces either side of the axis sweep different
    // surfaces, which meet only on it, so three quarters of a turn is swept too.
    let disk = disk();
    let edge = disk.edges().next().expect("one edge").0;
    let angle = 1.5 * PI;
    let pieces = sweep_entities(
        &disk,
        &Entities {
            edges: vec![edge],
            ..Entities::default()
        },
        Motion::Turn {
            origin: Point3::new(1., 6., 0.),
            direction: Vector3::X,
            angle,
        },
    )?;
    assert_eq!(pieces.part.validate(), Vec::<Issue>::new());
    let beta = (4_f64 / 9.).asin();
    let exact = 9. * angle * (16. * beta + 4. * 65_f64.sqrt()) + PI * 81.;
    let area = sheet_area(&pieces);
    assert!(near(area, exact), "{area} against {exact}");
    Ok(())
}

#[test]
fn a_face_turned_about_a_skew_axis_beside_its_plane_splits_the_part_where_it_enters()
-> Result<(), OpError> {
    // About the axis along (1, 0, 1) through (0, -5, 0), the front's half z > x moves out of the
    // cube, sweeping the angle times its moment about the line z = x, 250√2 / 3, and the other
    // half into it. The two halves' sides meet on the cube's edges near (0, 0, 0) and (10, 0, 10).
    let angle = PI / 12.;
    let cube = cube();
    let front = face_at(&cube, Point3::new(5., 0., 5.));
    let pieces = sweep_entities(
        &cube,
        &faces(vec![front]),
        Motion::Turn {
            origin: Point3::new(0., -5., 0.),
            direction: Vector3::new(1., 0., 1.),
            angle,
        },
    )?;
    assert_eq!(pieces.part.validate(), Vec::<Issue>::new());
    let measured = pieces_measured(&pieces);
    let volume = |in_target: bool| {
        measured
            .iter()
            .filter(|m| m.2 == in_target)
            .map(|m| m.0)
            .sum::<f64>()
    };
    let outside = angle * 250. * 2_f64.sqrt() / 3.;
    assert!(near(volume(true), 1000.), "{}", volume(true));
    assert!(
        near(volume(false), outside),
        "{} against {outside}",
        volume(false)
    );
    Ok(())
}

#[test]
fn a_face_turned_about_a_skew_axis_through_it_sweeps_its_moment_less_its_overlap()
-> Result<(), OpError> {
    // About the axis along (1, 0, 1) through (5, 5, 10), a point of the top at (5 + x, 5 + y)
    // moves off its plane at y / √2 per radian, so the half y > 0 sweeps out of the cube and the
    // half y < 0 into it: the angle α times 250 / √2 in all, but for where the top passes twice.
    // A point's circle meets the top's plane again after turning 2 atan(√2 |y| / |x|), so the
    // points with √2 |y| = s |x|, s < tan(α / 2), are passed twice over α - 2 atan s of the turn:
    // half of ∫ |y| / √2 over that, 125 (tan(α / 2) - α / 2) / (3√2).
    let angle = PI / 12.;
    let cube = cube();
    let top = face_at(&cube, Point3::new(5., 5., 10.));
    let pieces = sweep_entities(
        &cube,
        &faces(vec![top]),
        Motion::Turn {
            origin: Point3::new(5., 5., 10.),
            direction: Vector3::new(1., 0., 1.),
            angle,
        },
    )?;
    assert_eq!(pieces.part.validate(), Vec::<Issue>::new());
    let volume = swept_volume(&pieces);
    let exact = (250. * angle - 125. * ((angle / 2.).tan() - angle / 2.) / 3.) / 2_f64.sqrt();
    assert!(near(volume, exact), "{volume} against {exact}");
    Ok(())
}

#[test]
fn a_face_turned_far_about_a_skew_axis_sweeps_where_its_halves_pass_once() -> Result<(), OpError> {
    // About the axis along (1, 0, 1) through (5, 5, 0), a point of the top at (x, 5 + y) moves
    // off its plane at y / √2 per radian, and its circle meets the plane again after turning
    // 2 atan(√2 |y| / (15 - x)), at most 2 atan(√2) < 3π / 4. Over the turn α = 3π / 4 every point
    // is passed twice for α less that angle, so the top sweeps 125α / √2 and
    // ∫ |y| / √2 atan(√2 |y| / (15 - x)): with u = 15 - x and c = √2 · 5, that is
    // (G(15) - G(5) - 500√2) / (2√2) for G(u) = (50u + u³ / 3) atan(c / u) + c (u² / 2 + 50 ln(u² + 50)) / 3.
    // The patches its sides y = 0 and y = 10 sweep lie on one hyperboloid, ruled the two ways.
    let angle = 0.75 * PI;
    let cube = cube();
    let top = face_at(&cube, Point3::new(5., 5., 10.));
    let pieces = sweep_entities(
        &cube,
        &faces(vec![top]),
        Motion::Turn {
            origin: Point3::new(5., 5., 0.),
            direction: Vector3::new(1., 0., 1.),
            angle,
        },
    )?;
    assert_eq!(pieces.part.validate(), Vec::<Issue>::new());
    let c = 5. * 2_f64.sqrt();
    let g = |u: f64| {
        (50. * u + u.powi(3) / 3.) * (c / u).atan()
            + c * (u * u / 2. + 50. * (u * u + 50.).ln()) / 3.
    };
    let twice = (g(15.) - g(5.) - 500. * 2_f64.sqrt()) / (2. * 2_f64.sqrt());
    let exact = 125. * angle / 2_f64.sqrt() + twice;
    let volume = swept_volume(&pieces);
    assert!(near(volume, exact), "{volume} against {exact}");
    Ok(())
}

/// A sheet in the plane z = 0 bounded by the line from the origin to (10, 0) and the parabola
/// y = 2x - x² / 5 over it, a quadratic Bézier curve through (5, 10), whose top is (5, 5). Its area
/// is 100 / 3 and its moment about the x axis, ∫ y² / 2 dx, 200 / 3.
fn parabola_sheet() -> Part {
    let (line, along) = golf_core::geometry::Line::between(
        &golf_spaces::Point2::ZERO,
        &golf_spaces::Point2::new(10., 0.),
    )
    .expect("a line");
    let bezier = golf_core::nurbs::Spline::new(
        golf_core::nurbs::KnotVector::bezier(2).expect("quadratic knots"),
        vec![
            golf_spaces::Point2::new(10., 0.),
            golf_spaces::Point2::new(5., 10.),
            golf_spaces::Point2::ZERO,
        ],
        None,
    )
    .expect("a parabola");
    let (bezier, back) =
        golf_core::geometry::NurbsCurve::standardised(bezier).expect("a parabola by length");
    let pcurve = |curve, isometry| golf_sketch::WireCurve {
        pcurve: golf_core::geometry::Pcurve::new(
            curve,
            golf_spaces::Rigid::new(isometry).expect("a rigid placement"),
        ),
        reversed: false,
    };
    let region = golf_sketch::Region {
        outer: golf_sketch::Wire {
            curves: vec![
                pcurve(golf_core::geometry::Curve::Line(line), along),
                pcurve(golf_core::geometry::Curve::Nurbs(bezier), back),
            ],
            closed: true,
        },
        holes: vec![],
    };
    golf_ops::face_from_region(&region, &golf_core::geometry::Isometry::<3>::IDENTITY)
        .expect("a parabolic segment")
        .0
}

/// The parabola's edge of [`parabola_sheet`].
fn parabola_edge(sheet: &Part) -> EdgeKey {
    sheet
        .edges()
        .map(|(edge, _)| edge)
        .find(|&edge| {
            let record = sheet.edge_record(edge).expect("an edge of the sheet");
            record.curve_local().as_free().is_some_and(|(curve, _)| {
                matches!(curve.as_ref(), golf_core::geometry::Curve::Nurbs(_))
            })
        })
        .expect("the parabola's edge")
}

/// The parabola's length: with s = 2 - 2x / 5, 5 ∫₀² √(1 + s²) ds.
fn parabola_length() -> f64 {
    2.5 * (2. * 5_f64.sqrt() + 2_f64.asinh())
}

fn edges(edges: Vec<EdgeKey>) -> Entities {
    Entities {
        edges,
        ..Entities::default()
    }
}

/// The volume of all the solids of `pieces`.
fn total_volume(pieces: &Pieces) -> f64 {
    pieces_measured(pieces).iter().map(|m| m.0).sum()
}

#[test]
fn a_parabola_edge_moved_off_its_plane_sweeps_its_length_times_the_distance() -> Result<(), OpError>
{
    let sheet = parabola_sheet();
    let edge = parabola_edge(&sheet);
    let pieces = sweep_entities(
        &sheet,
        &edges(vec![edge]),
        Motion::Translate(Vector3::Z * 3.),
    )?;
    assert_eq!(pieces.part.validate(), Vec::<Issue>::new());
    assert_eq!(pieces.part.sheets().count(), 2);
    assert_eq!(pieces.sheets.len(), 1);
    let original = sheet.sheets().next().expect("the parabola's sheet").0;
    assert_ne!(pieces.sheets[0], original);
    pieces.part.sheet(pieces.sheets[0])?;
    assert!(near(
        sheet_area(&pieces),
        100. / 3. + 3. * parabola_length()
    ));
    Ok(())
}

#[test]
fn a_parabola_edge_moved_along_its_plane_sweeps_the_area_between_it_and_its_copy()
-> Result<(), OpError> {
    let sheet = parabola_sheet();
    let edge = parabola_edge(&sheet);
    let pieces = sweep_entities(
        &sheet,
        &edges(vec![edge]),
        Motion::Translate(Vector3::Y * 3.),
    )?;
    assert_eq!(pieces.part.validate(), Vec::<Issue>::new());
    // The parabola's x only grows along it, so moved along y it covers 3 by 10, beside the sheet.
    assert_eq!(pieces.part.sheets().count(), 2);
    assert!(near(sheet_area(&pieces), 100. / 3. + 30.));
    Ok(())
}

#[test]
fn a_parabola_face_moved_along_its_plane_past_its_top_covers_4_more_at_each_height()
-> Result<(), OpError> {
    let sheet = parabola_sheet();
    let face = sheet.faces().next().expect("one face").0;
    let pieces = sweep_entities(
        &sheet,
        &faces(vec![face]),
        Motion::Translate(Vector3::X * 4.),
    )?;
    assert_eq!(pieces.part.validate(), Vec::<Issue>::new());
    // At each height up to its top at y = 5 the face covers 4 more along x than it is wide; the
    // parabola's top, where it runs along x, divides what it sweeps.
    assert!(near(sheet_area(&pieces), 100. / 3. + 20.));
    Ok(())
}

#[test]
fn a_parabola_face_turned_about_its_base_sweeps_its_moment_times_the_angle() -> Result<(), OpError>
{
    let sheet = parabola_sheet();
    let face = sheet.faces().next().expect("one face").0;
    let pieces = sweep_entities(
        &sheet,
        &faces(vec![face]),
        Motion::Turn {
            origin: Point3::ZERO,
            direction: Vector3::X,
            angle: FRAC_PI_2,
        },
    )?;
    assert_eq!(pieces.part.validate(), Vec::<Issue>::new());
    assert!(near(total_volume(&pieces), FRAC_PI_2 * 200. / 3.));
    Ok(())
}

#[test]
fn a_parabola_face_turned_about_a_skew_axis_sweeps_its_moment_times_the_angle()
-> Result<(), OpError> {
    // About the axis along (1, 0, 1) through (0, -5, 0), a point of the face at y moves off its
    // plane at (y + 5) / √2 per radian, so the face sweeps the angle times (200 / 3 + 500 / 3) / √2.
    let angle = PI / 12.;
    let sheet = parabola_sheet();
    let face = sheet.faces().next().expect("one face").0;
    let pieces = sweep_entities(
        &sheet,
        &faces(vec![face]),
        Motion::Turn {
            origin: Point3::new(0., -5., 0.),
            direction: Vector3::new(1., 0., 1.),
            angle,
        },
    )?;
    assert_eq!(pieces.part.validate(), Vec::<Issue>::new());
    let volume = total_volume(&pieces);
    let exact = angle * 700. / 3. / 2_f64.sqrt();
    assert!(near(volume, exact), "{volume} against {exact}");
    Ok(())
}

#[test]
fn a_parabola_edge_turned_about_an_axis_across_it_sweeps_a_sheet_each_side() -> Result<(), OpError>
{
    let sheet = parabola_sheet();
    let edge = parabola_edge(&sheet);
    let pieces = sweep_entities(
        &sheet,
        &edges(vec![edge]),
        Motion::Turn {
            origin: Point3::new(5., 0., 0.),
            direction: Vector3::Y,
            angle: FRAC_PI_2,
        },
    )?;
    assert_eq!(pieces.part.validate(), Vec::<Issue>::new());
    // The axis x = 5 crosses the parabola at its top, which cuts it in two halves the same shape.
    // Each sweeps the angle times ∫ (5 - x) ds over x from 0 to 5: with s = 2 - 2x / 5,
    // (25 / 4) ∫₀² s √(1 + s²) ds = (25 / 12) (5√5 - 1).
    assert_eq!(pieces.part.sheets().count(), 3);
    let swept = 2. * FRAC_PI_2 * 25. / 12. * (5. * 5_f64.sqrt() - 1.);
    assert!(near(sheet_area(&pieces), 100. / 3. + swept));
    Ok(())
}
