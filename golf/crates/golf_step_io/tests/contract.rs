/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The contract in CONTRACT.md.

use golf_core::part::Assembly;
use golf_core::part::Issue;
use golf_core::part::ShellKind;
use golf_step_io::Problem;
use golf_step_io::ReadOptions;
use golf_step_io::ReadWarning;
use golf_step_io::WriteOptions;
use golf_step_io::read;
use golf_step_io::write;

fn placed(mut part: golf_core::part::Part, at: &golf_spaces::Isometry3) -> golf_core::part::Part {
    part.edit(|operation| operation.move_by(at))
        .expect("the fixture movement is rigid");
    part
}

/// Small files that read without warnings.
const FILES: [golf_test_data::TestData; 3] = [
    golf_test_data::CONE,
    golf_test_data::CRYSTAL_BALL,
    golf_test_data::TORUS_POCKET,
];

/// Each of [`FILES`]' parts, with its numbers of vertices, edges and faces.
const COUNTS: [&[(&str, usize, usize, usize)]; 3] = [
    &[("cone", 2, 2, 2)],
    &[("Part 1", 11, 15, 7)],
    &[("Part 1", 40, 68, 31)],
];

/// Each part's numbers of vertices, edges and faces, by part order.
fn counts(assembly: &Assembly) -> Vec<(String, usize, usize, usize)> {
    assembly
        .parts()
        .map(|(_, p)| {
            let b = &p;
            (
                p.name().unwrap_or("").to_owned(),
                b.vertices().count(),
                b.edges().count(),
                b.faces().count(),
            )
        })
        .collect()
}

#[test]
fn a_file_reads_into_valid_parts_whose_faces_all_have_domains() {
    for (file, expected) in FILES.into_iter().zip(COUNTS) {
        let read = read(&file.bytes(), &ReadOptions::default()).expect("the file reads");
        assert_eq!(read.warnings, vec![], "{}", file.label);
        let expected = expected
            .iter()
            .map(|&(name, v, e, f)| (name.to_string(), v, e, f))
            .collect::<Vec<_>>();
        assert_eq!(counts(&read.assembly), expected, "{}", file.label);
        for (_, entry) in read.assembly.parts() {
            let part = &entry;
            assert_eq!(part.validate(), Vec::<Issue>::new(), "{}", file.label);
            // No pcurve is fitted while reading.
            assert!(
                part.faces()
                    .flat_map(|(_, f)| f.loops().iter().flatten())
                    .all(|c| c.pcurve.is_none()),
                "{}",
                file.label
            );
            for (f, _) in part.faces() {
                let view = part.face(f).expect("the face exists");
                assert!(view.domain().is_ok(), "{}: {f:?}", file.label);
            }
        }
    }
}

#[test]
fn a_written_file_reads_back_to_the_same_records() {
    for file in FILES {
        let first = read(&file.bytes(), &ReadOptions::default()).expect("the file reads");
        let text = write(&first.assembly, &WriteOptions::default()).expect("the assembly writes");
        let second =
            read(text.as_bytes(), &ReadOptions::default()).expect("the written file reads");
        assert_eq!(second.warnings, vec![], "{}", file.label);
        assert_eq!(
            counts(&second.assembly),
            counts(&first.assembly),
            "{}",
            file.label
        );
        assert_eq!(
            second.assembly.body_instances().len(),
            first.assembly.body_instances().len(),
            "{}",
            file.label
        );
    }
}

#[test]
fn the_same_assembly_always_writes_the_same_text() {
    // Each written from a read of its own, so that nothing kept from one read is reused.
    let written = || {
        let read = read(
            &golf_test_data::TORUS_POCKET.bytes(),
            &ReadOptions::default(),
        )
        .expect("the file reads");
        write(&read.assembly, &WriteOptions::default()).expect("the assembly writes")
    };
    assert_eq!(written(), written());
}

/// The unit cube's corners and faces, each anticlockwise seen from outside.
fn cube_quads() -> (Vec<golf_spaces::Point3>, [[usize; 4]; 6]) {
    let points = (0..8)
        .map(|i| {
            golf_spaces::Point3::new(
                f64::from(i & 1),
                f64::from((i >> 1) & 1),
                f64::from((i >> 2) & 1),
            )
        })
        .collect();
    let quads = [
        [0, 2, 3, 1],
        [4, 5, 7, 6],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 4, 6, 2],
        [1, 3, 7, 5],
    ];
    (points, quads)
}

fn definition(
    assembly: &mut Assembly,
    part: impl Into<std::sync::Arc<golf_core::part::Part>>,
    name: &str,
    colour: Option<golf_core::part::Colour>,
) -> golf_core::part::PartKey {
    let part = part.into();
    let mut part = part.fork().expect("fixture fork").0;
    part.edit(|op| {
        let mut batch = op.batch()?;
        batch.set_name(name.into())?;
        if colour.is_some() {
            batch.set_colour(colour)?;
        }
        batch.materialize()
    })
    .expect("named fixture definition");
    assembly
        .store_part(part.into())
        .expect("complete definition")
}

fn place(
    assembly: &mut Assembly,
    parent: golf_core::part::NodeKey,
    key: golf_core::part::PartKey,
    at: golf_spaces::Isometry3,
) {
    let part = assembly.part(key).expect("stored part").clone();
    for owner in part.owners() {
        assembly
            .place_body(
                parent,
                golf_core::part::PlacedBody {
                    part: key,
                    owner,
                    name: part.name().unwrap_or("").into(),
                    colour: None,
                    placement: golf_spaces::typed::Isometry::from_raw(at)
                        .expect("finite fixture placement"),
                },
            )
            .expect("placed body");
    }
}

fn one_part(part: impl Into<std::sync::Arc<golf_core::part::Part>>) -> Assembly {
    let mut assembly = Assembly::new();
    let root = assembly.root_key();
    let key = definition(&mut assembly, part, "mesh", None);
    place(&mut assembly, root, key, golf_spaces::Isometry3::IDENTITY);
    assembly
}

/// `part` with a sheet of one square face at height 5, a wireframe of one line and one of a point.
fn with_sheet_and_wireframes(mut part: golf_core::part::Part) -> golf_core::part::Part {
    use std::sync::Arc;

    use golf_core::geometry::Curve;
    use golf_core::geometry::SpaceCurve;
    use golf_core::geometry::Umm;
    use golf_spaces::Point3;

    const BASE: f64 = golf_core::part::BASE_TOLERANCE;
    fn line(
        batch: &mut golf_core::part::Batch<'_>,
        [a, b]: [Point3; 2],
        ends: [golf_core::part::BatchRef<golf_core::part::Vertex>; 2],
    ) -> Result<golf_core::part::BatchRef<golf_core::part::Edge>, golf_core::part::OperationError>
    {
        let (line, at) = golf_core::geometry::Line::between(&a, &b).expect("the ends differ");
        batch.add_placed_edge(
            &SpaceCurve::free(
                Curve::Line(line),
                golf_spaces::Rigid::new(at).expect("finite placement"),
            ),
            (Umm(0.), Umm((b - a).length())),
            ends,
            BASE,
        )
    }
    part.edit(|operation| {
        let mut batch = operation.batch()?;
        let corners = [(0., 0.), (4., 0.), (4., 4.), (0., 4.)].map(|(x, y)| Point3::new(x, y, 5.));
        let vertices = corners
            .iter()
            .map(|&p| batch.add_vertex(p, BASE))
            .collect::<Result<Vec<_>, _>>()?;
        let coedges = (0..4)
            .map(|k| {
                let next = (k + 1) % 4;
                let edge = line(
                    &mut batch,
                    [corners[k], corners[next]],
                    [vertices[k], vertices[next]],
                )?;
                Ok(golf_core::part::Coedge::new(edge, false))
            })
            .collect::<Result<Vec<_>, golf_core::part::OperationError>>()?;
        let plane = Arc::new(golf_core::geometry::Placed::new(
            golf_core::geometry::Surface::Plane(golf_core::geometry::Plane),
            golf_spaces::Rigid::new(golf_spaces::Isometry3::translation(0., 0., 5.))
                .expect("finite placement"),
        ));
        let face = batch.add_placed_face(&plane, true, vec![coedges], BASE)?;
        let shell = batch.add_shell(vec![face])?;
        batch.add_sheet(shell, None)?;
        let ends = [Point3::new(0., 0., 7.), Point3::new(3., 0., 7.)];
        let keys = [
            batch.add_vertex(ends[0], BASE)?,
            batch.add_vertex(ends[1], BASE)?,
        ];
        let edge = line(&mut batch, ends, keys)?;
        let wire = batch.add_shell_contents(golf_core::part::ShellInput::Wire(vec![edge]))?;
        batch.add_wireframe(wire, None)?;
        let lone = batch.add_vertex(Point3::new(0., 0., 9.), BASE)?;
        let point = batch.add_shell_contents(golf_core::part::ShellInput::Point(lone))?;
        batch.add_wireframe(point, None)?;
        batch.materialize()
    })
    .expect("the sheet and wireframes are added");
    part
}

#[test]
fn a_sheet_and_wireframes_write_as_items_of_their_own_beside_a_solid() {
    let (cube, _) = golf_ops::cuboid(1., 1., 1.).expect("the box is valid");
    let part = with_sheet_and_wireframes(cube);
    let text = write(&one_part(part), &WriteOptions::default()).expect("the part writes");
    let count = |entity: &str| text.matches(&format!("={entity}(")).count();
    assert_eq!(count("MANIFOLD_SOLID_BREP"), 1);
    assert_eq!(count("SHELL_BASED_SURFACE_MODEL"), 1);
    assert_eq!(count("OPEN_SHELL"), 1);
    assert_eq!(count("EDGE_BASED_WIREFRAME_MODEL"), 1);
    assert_eq!(count("SHELL_BASED_WIREFRAME_MODEL"), 1);
    assert_eq!(count("VERTEX_SHELL"), 1);
    // The reader reads solids and surface models; wireframes are not read back.
    let back = read(text.as_bytes(), &ReadOptions::default()).expect("the file reads");
    let kinds = back
        .assembly
        .parts()
        .map(|(_, part)| {
            (
                part.bodies().count(),
                part.sheets().count(),
                part.wireframes().count(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(kinds, [(1, 0, 0), (0, 1, 0)]);
    assert_eq!(back.assembly.body_instances().len(), 2);
}

#[test]
fn an_open_shell_reads_as_a_sheet_for_each_set_of_faces_that_join() {
    let (cube, _) = golf_ops::cuboid(1., 1., 1.).expect("the box is valid");
    let mut part = with_sheet_and_wireframes(cube);
    // One sheet of the box's top and bottom, which share no edge.
    part.edit(|op| {
        let (key, body) = op.part()?.bodies().next().expect("the box's body");
        let bounding = body.bounding;
        let faces = op.part()?.shell(bounding)?.face_keys().collect::<Vec<_>>();
        let edges = |face| -> Result<_, golf_core::part::OperationError> {
            Ok(op
                .part()?
                .face_record(face)?
                .loops()
                .iter()
                .flatten()
                .map(|coedge| coedge.edge_key())
                .collect::<std::collections::BTreeSet<_>>())
        };
        let first = edges(faces[0])?;
        let mut apart = None;
        for &face in &faces[1..] {
            if edges(face)?.is_disjoint(&first) {
                apart = Some(face);
            }
        }
        let ends = [faces[0], apart.expect("the face opposite the first")];
        let mut batch = op.batch()?;
        let body = batch.body(key)?;
        batch.remove_body(body)?;
        let shell = batch.shell(bounding)?;
        batch.remove_shell(shell)?;
        let mut kept = Vec::new();
        for face in faces {
            let reference = batch.face(face)?;
            if ends.contains(&face) {
                kept.push(reference);
            } else {
                batch.remove_face(reference)?;
            }
        }
        let shell = batch.add_shell(kept)?;
        batch.add_sheet(shell, None)?;
        batch.materialize()?;
        op.remove_unused()
    })
    .expect("the box's ends become one sheet");
    let text = write(&one_part(part), &WriteOptions::default()).expect("the part writes");
    let back = read(text.as_bytes(), &ReadOptions::default()).expect("the file reads");
    // The part's wire and point are written, and the reader warns that it does not read them.
    let kinds = unread(&back.warnings)
        .into_iter()
        .map(|(name, count, _)| (name, count))
        .collect::<Vec<_>>();
    assert_eq!(
        kinds,
        [
            ("EDGE_BASED_WIREFRAME_MODEL".to_owned(), 1),
            ("SHELL_BASED_WIREFRAME_MODEL".to_owned(), 1),
        ]
    );
    assert_eq!(back.warnings.len(), kinds.len());
    let sheets = back
        .assembly
        .parts()
        .map(|(_, part)| {
            assert_eq!(part.validate(), vec![]);
            part.sheets()
                .map(|(_, sheet)| {
                    part.shell(sheet.shell)
                        .expect("the sheet's shell")
                        .face_keys()
                        .count()
                })
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    assert_eq!(sheets, [vec![1], vec![1, 1]]);
}

#[test]
fn writing_a_part_meshes_none_of_its_faces() {
    let (mut drilled, _) = golf_ops::cuboid(10., 10., 10.).expect("the box is valid");
    let (pin, _) = golf_ops::cylinder(2., 20.).expect("the cylinder is valid");
    let pin = placed(pin, &golf_spaces::Isometry3::translation(5., 5., -5.));
    golf_ops::boolean(&mut drilled, &pin, golf_ops::BooleanOp::Cut).expect("the box cuts");
    let assembly = one_part(drilled);
    write(&assembly, &WriteOptions::default()).expect("the part writes");
    let (_, entry) = assembly.parts().next().expect("the assembly has its part");
    let part = &entry;
    assert!(part.faces().all(|(f, _)| {
        !part.holds(golf_core::part::Level::FaceMesh, f)
            && !part.holds(golf_core::part::Level::EdgePoints, f)
    }));
}

#[test]
fn a_part_of_mesh_faces_writes_as_a_faceted_solid_and_reads_back() {
    let (points, quads) = cube_quads();
    let triangles = quads
        .iter()
        .flat_map(|q| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]].map(|t| t.map(|i| i as u32)))
        .collect();
    let facets = golf_facets::FacetBody::new(points, triangles).expect("the indices are in range");
    let part = golf_core::part::from_facets(&facets, 0.5).expect("the cube converts");
    let text = write(&one_part(part), &WriteOptions::default()).expect("the part writes");
    assert!(text.contains("FACETED_BREP("));
    // The single solid uses the world placement and writes each corner once.
    assert_eq!(text.matches("=CARTESIAN_POINT(").count(), 9);
    let read = read(text.as_bytes(), &ReadOptions::default()).expect("the file reads");
    assert_eq!(read.warnings, vec![]);
    let (_, entry) = read.assembly.parts().next().expect("the file has its part");
    assert_eq!(entry.validate(), Vec::<Issue>::new());
    assert_eq!((entry.faces().count(), entry.edges().count()), (6, 12));
    let volume = entry
        .mass_properties()
        .expect("every face has a domain")
        .volume;
    assert!((volume - 1.).abs() <= 1e-12);
}

#[test]
fn a_faceted_solid_of_quadrilaterals_reads_into_mesh_faces() {
    let (points, quads) = cube_quads();
    let mut lines = vec![
        "ISO-10303-21;".to_string(),
        "HEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;".into(),
        "DATA;".into(),
    ];
    for (i, p) in points.iter().enumerate() {
        lines.push(format!(
            "#{}=CARTESIAN_POINT('',({:.1},{:.1},{:.1}));",
            i + 1,
            p.x,
            p.y,
            p.z
        ));
    }
    let mut faces = Vec::new();
    for (k, q) in quads.iter().enumerate() {
        let id = 100 + 3 * k;
        let corners = q
            .iter()
            .map(|i| format!("#{}", i + 1))
            .collect::<Vec<_>>()
            .join(",");
        lines.push(format!("#{id}=POLY_LOOP('',({corners}));"));
        lines.push(format!("#{}=FACE_OUTER_BOUND('',#{id},.T.);", id + 1));
        lines.push(format!("#{}=FACE('',(#{}));", id + 2, id + 1));
        faces.push(format!("#{}", id + 2));
    }
    lines.push(format!("#200=CLOSED_SHELL('',({}));", faces.join(",")));
    lines.push("#201=FACETED_BREP('',#200);".into());
    lines.push("#202=AXIS2_PLACEMENT_3D('',#1,$,$);".into());
    lines.push("#203=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));".into());
    lines.push("#204=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNIT_ASSIGNED_CONTEXT((#203))REPRESENTATION_CONTEXT('',''));".into());
    lines.push("#205=FACETED_BREP_SHAPE_REPRESENTATION('',(#202,#201),#204);".into());
    lines.push("ENDSEC;".into());
    lines.push("END-ISO-10303-21;".into());
    let text = lines.join("\n");
    let read = read(text.as_bytes(), &ReadOptions::default()).expect("the file reads");
    let (_, entry) = read.assembly.parts().next().expect("the file has its part");
    assert_eq!(entry.validate(), Vec::<Issue>::new());
    assert_eq!((entry.faces().count(), entry.edges().count()), (6, 12));
    let volume = entry
        .mass_properties()
        .expect("every face has a domain")
        .volume;
    assert!((volume - 1.).abs() <= 1e-12);
}

/// The cube's twelve triangles, in two faces of three sides each meeting at opposite corners.
fn two_faced_cube() -> std::sync::Arc<golf_core::part::Part> {
    let (points, quads) = cube_quads();
    let triangles = quads
        .iter()
        .flat_map(|q| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]].map(|t| t.map(|i| i as u32)))
        .collect();
    // The bottom, front and left in one face; the top, back and right in the other.
    let groups = [0, 1, 0, 1, 0, 1].iter().flat_map(|&g| [g, g]).collect();
    let facets = golf_facets::FacetBody::new(points, triangles)
        .and_then(|f| f.with_groups(groups))
        .expect("the indices are in range");
    golf_core::part::from_facets(&facets, 0.5)
        .expect("the cube converts")
        .into()
}

#[test]
fn a_mesh_parts_colour_and_faces_survive_a_round_trip() {
    let colour = golf_core::part::Colour {
        red: 0.25,
        green: 0.5,
        blue: 0.75,
        alpha: Some(1.),
    };
    let mut assembly = Assembly::new();
    let root = assembly.root_key();
    let key = definition(&mut assembly, two_faced_cube(), "mesh", Some(colour));
    place(&mut assembly, root, key, golf_spaces::Isometry3::IDENTITY);
    let text = write(&assembly, &WriteOptions::default()).expect("the part writes");
    let read = read(text.as_bytes(), &ReadOptions::default()).expect("the file reads");
    let (_, entry) = read.assembly.parts().next().expect("the file has its part");
    // The entry's colour styles the solid, which is its part's colour when read.
    assert_eq!(entry.colour(), Some(colour));
    assert_eq!(entry.validate(), Vec::<Issue>::new());
    let triangles = entry
        .faces()
        .map(|(_, f)| match f.surface_local().geometry.as_ref() {
            golf_core::geometry::Surface::Mesh(patch) => patch.facets().triangles().len(),
            _ => 0,
        })
        .collect::<Vec<_>>();
    assert_eq!(triangles, vec![6, 6]);
}

#[test]
fn a_closed_mesh_face_with_no_loops_writes_and_reads_back() {
    let (points, quads) = cube_quads();
    let triangles = quads
        .iter()
        .flat_map(|q| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]].map(|t| t.map(|i| i as u32)))
        .collect();
    let facets = golf_facets::FacetBody::new(points, triangles).expect("the indices are in range");
    let part = golf_core::part::from_facets(&facets, 2.).expect("the cube converts");
    assert_eq!(part.faces().count(), 1);
    let text = write(&one_part(part), &WriteOptions::default()).expect("the part writes");
    let read = read(text.as_bytes(), &ReadOptions::default()).expect("the file reads");
    let (_, entry) = read.assembly.parts().next().expect("the file has its part");
    assert_eq!(entry.faces().count(), 1);
    let volume = entry
        .mass_properties()
        .expect("the face has a domain")
        .volume;
    assert!((volume - 1.).abs() <= 1e-12);
}

#[test]
fn a_faceted_solid_bounded_by_edge_loops_reads_as_planes() {
    let (part, _) = golf_ops::cuboid(1., 2., 3.).expect("the box is valid");
    let text = write(&one_part(part), &WriteOptions::default()).expect("the box writes");
    // The same solid called faceted, its faces still bounded by edge loops.
    let faceted = text
        .replace("MANIFOLD_SOLID_BREP(", "FACETED_BREP(")
        .replace(
            "ADVANCED_BREP_SHAPE_REPRESENTATION(",
            "FACETED_BREP_SHAPE_REPRESENTATION(",
        );
    assert!(faceted.contains("FACETED_BREP(") && faceted.contains("EDGE_LOOP("));
    let read = read(faceted.as_bytes(), &ReadOptions::default()).expect("the file reads");
    let (_, entry) = read.assembly.parts().next().expect("the file has its part");
    assert_eq!(entry.validate(), Vec::<Issue>::new());
    assert_eq!(entry.faces().count(), 6);
    assert!(entry.faces().all(|(_, f)| matches!(
        f.surface_local().geometry.as_ref(),
        golf_core::geometry::Surface::Plane(_)
    )));
    let volume = entry
        .mass_properties()
        .expect("every face has a domain")
        .volume;
    assert!((volume - 6.).abs() <= 1e-12);
}

#[test]
fn part_and_face_colours_with_and_without_alpha_survive_a_round_trip_of_shared_nested_instances() {
    let colour = |red: f32, alpha: Option<f32>| golf_core::part::Colour {
        red,
        green: 0.5,
        blue: 0.25,
        alpha,
    };
    let (mut part, _) = golf_ops::cuboid(1., 2., 3.).expect("the box is valid");
    // A box's top is the last of its faces in key order.
    let top = part.faces().last().expect("the box has a top").0;
    {
        let mut operation = golf_core::part::Operation::new(part).expect("the part is current");
        let mut edit = operation.batch().expect("the operation is editable");
        edit.set_colour(Some(colour(0.75, None)))
            .expect("the operation is editable");
        let top = edit.face(top).expect("the face belongs to the part");
        edit.set_face_colour(top, Some(colour(0.25, Some(0.5))))
            .expect("the top exists");
        edit.materialize()
            .expect("the batch preserves the part structure");
        part = operation.commit().expect("the edit accepts").0;
    }
    let mut assembly = Assembly::new();
    let key = definition(&mut assembly, part, "box", None);
    let group = assembly
        .add_node(
            assembly.root_key(),
            "group".into(),
            golf_spaces::typed::Isometry::identity(),
            Some(colour(1., Some(1.))),
        )
        .expect("group");
    for x in [0., 5.] {
        place(
            &mut assembly,
            group,
            key,
            golf_spaces::Isometry3::translation(x, 0., 0.),
        );
    }
    let (text, report) = golf_step_io::write_reported(&assembly, &WriteOptions::default())
        .expect("the assembly writes");
    assert_eq!(report.unwritten_colours, 1);
    let read = read(text.as_bytes(), &ReadOptions::default()).expect("the file reads");
    assert_eq!(read.warnings, vec![]);
    // One shared part, used twice under one group.
    assert_eq!(read.assembly.parts().count(), 1);
    let instances = read.assembly.body_instances();
    assert_eq!(instances.len(), 2);
    assert!(instances.iter().all(|i| i.path.len() == 3));
    let moves = instances
        .iter()
        .map(|i| i.placement.raw().translation.x)
        .collect::<Vec<_>>();
    assert_eq!(moves, vec![0., 5.]);
    let (_, entry) = read.assembly.parts().next().expect("the file has its part");
    assert_eq!(entry.colour(), Some(colour(0.75, None)));
    let own = entry
        .faces()
        .filter_map(|(key, _)| entry.own_face_colour(key))
        .collect::<Vec<_>>();
    assert_eq!(own, vec![colour(0.25, Some(0.5))]);
}

/// A 10 mm box about the origin with a 4 mm void about the origin.
fn box_with_void() -> std::sync::Arc<golf_core::part::Part> {
    let centred = |size: f64| {
        let (part, _) = golf_ops::cuboid(size, size, size).expect("the box is valid");
        placed(
            part,
            &golf_spaces::Isometry3::translation(-size / 2., -size / 2., -size / 2.),
        )
    };
    let mut part = centred(10.);
    golf_ops::boolean(&mut part, &centred(4.), golf_ops::BooleanOp::Cut).expect("the box cuts");
    part.into()
}

#[test]
fn a_void_is_written_facing_away_from_it_turned_by_its_oriented_shell_as_occt_writes_it() {
    let part = box_with_void();
    assert_eq!(part.shells().count(), 2);
    let text = write(&one_part(part), &WriteOptions::default()).expect("the part writes");
    let data = golf_step::StepData::parse(text.as_bytes()).expect("the text parses");
    let record =
        |id: golf_step::Id| data.entity(id).expect("the instance is there").records[0].clone();
    let point = |id| {
        let reals = record(id).reals(1).expect("a point has coordinates");
        golf_spaces::Vector3::new(reals[0], reals[1], reals[2])
    };
    let oriented = data.all("ORIENTED_CLOSED_SHELL");
    assert_eq!(oriented.len(), 1);
    let oriented = &oriented[0].records[0];
    assert_eq!(oriented.boolean(3), Ok(false));
    let shell = record(oriented.reference(2).expect("the shell it turns"));
    let away = shell
        .references(1)
        .expect("the shell's faces")
        .into_iter()
        .map(|f| {
            let face = record(f);
            let plane = record(face.reference(2).expect("the face's plane"));
            let axes = record(plane.reference(1).expect("the plane's axes"));
            let at = point(axes.reference(1).expect("the plane's origin"));
            let normal = point(axes.reference(2).expect("the plane's normal"));
            let sense = face.boolean(3).expect("the face's sense");
            (if sense { normal } else { -normal }).dot(at - golf_spaces::Point3::splat(5.)) > 0.
        })
        .collect::<Vec<_>>();
    assert_eq!(away, vec![true; 6]);
    let read = read(text.as_bytes(), &ReadOptions::default()).expect("the file reads");
    assert_eq!(read.warnings, vec![]);
    let (_, entry) = read.assembly.parts().next().expect("the file has its part");
    assert_eq!(entry.validate(), Vec::<Issue>::new());
    assert_eq!(kinds(entry), [ShellKind::Outer, ShellKind::Void]);
    let volume = entry
        .mass_properties()
        .expect("every face has a domain")
        .volume;
    assert!((volume - 936.).abs() <= 1e-9 * 936.);
}

#[test]
fn an_outward_void_is_reoriented_and_reported() {
    let mut text = write(&one_part(box_with_void()), &WriteOptions::default()).expect("box writes");
    let start = text.find("ORIENTED_CLOSED_SHELL").expect("void");
    let flag = start + text[start..].find(".F.").expect("shell sense");
    text.replace_range(flag..flag + 3, ".T.");
    let result = read(text.as_bytes(), &ReadOptions::default()).expect("box reads");
    assert_eq!(result.report.voids_reversed, 1);
    assert!(matches!(
        result.warnings.as_slice(),
        [ReadWarning {
            problem: Problem::ReversedVoid,
            ..
        }]
    ));
    let (_, part) = result.assembly.parts().next().expect("box");
    assert!(part.validate().is_empty());
    assert_eq!(kinds(part), [ShellKind::Outer, ShellKind::Void]);
    assert!((part.mass_properties().expect("box measures").volume - 936.).abs() < 1e-6);
}

/// The kinds of the part's shells, in key order.
fn kinds(part: &golf_core::part::Part) -> Vec<ShellKind> {
    part.shells()
        .map(|(key, _)| part.shell_kind(key).expect("shell").expect("owned shell"))
        .collect()
}

#[test]
fn a_void_is_written_in_the_solid_that_holds_it_though_another_s_box_is_smaller() {
    // A rod 40 long, tilted 0.1 rad, with a cavity at its middle, through a square frame apart
    // from it: the frame's box is the smaller, and holds the cavity's box.
    let tilt = core::f64::consts::FRAC_PI_2 - 0.1;
    let along = golf_spaces::Vector3::new(
        golf_spaces::real::sin(tilt),
        0.,
        golf_spaces::real::cos(tilt),
    );
    let mut rod = placed(
        placed(
            golf_ops::cylinder(1., 40.).expect("the rod is valid").0,
            &golf_spaces::Isometry3::rotation(golf_spaces::Vector3::Y * tilt),
        ),
        &golf_spaces::Isometry3::translation(-20. * along.x, 0., -20. * along.z),
    );
    let cavity = golf_ops::sphere(0.3).expect("the ball is valid").0;
    golf_ops::boolean(&mut rod, &cavity, golf_ops::BooleanOp::Cut).expect("the ball cuts");
    let box_at = |size: [f64; 3], at: [f64; 3]| {
        placed(
            golf_ops::cuboid(size[0], size[1], size[2])
                .expect("the box is valid")
                .0,
            &golf_spaces::Isometry3::translation(at[0], at[1], at[2]),
        )
    };
    let mut part = box_at([2., 8., 8.], [-1., -4., -4.]);
    golf_ops::boolean(
        &mut part,
        &box_at([4., 5., 5.], [-2., -2.5, -2.5]),
        golf_ops::BooleanOp::Cut,
    )
    .expect("the hole cuts the frame");
    golf_ops::boolean(&mut part, &rod, golf_ops::BooleanOp::Fuse).expect("the rod fuses");
    assert_eq!(
        kinds(&part),
        [ShellKind::Outer, ShellKind::Outer, ShellKind::Void]
    );
    let text = write(&one_part(part), &WriteOptions::default()).expect("the part writes");
    let read = read(text.as_bytes(), &ReadOptions::default()).expect("the file reads");
    assert_eq!(read.warnings, vec![]);
    // The solid with the void is the rod's: it has the cylinder.
    let solids = read
        .assembly
        .parts()
        .map(|(_, p)| {
            let cylinder = p.faces().any(|(_, f)| {
                matches!(
                    f.surface_local().geometry.as_ref(),
                    golf_core::geometry::Surface::Cylinder(_)
                )
            });
            (kinds(p), cylinder)
        })
        .collect::<Vec<_>>();
    assert_eq!(solids.len(), 2);
    for (kinds, cylinder) in solids {
        match cylinder {
            true => assert_eq!(kinds, [ShellKind::Outer, ShellKind::Void]),
            false => assert_eq!(kinds, [ShellKind::Outer]),
        }
    }
}

#[test]
fn a_surface_model_s_closed_shells_are_voids_or_not_by_how_they_nest() {
    let text =
        write(&one_part(box_with_void()), &WriteOptions::default()).expect("the part writes");
    // The solid written as a surface model of its two closed shells.
    let start = text
        .find("BREP_WITH_VOIDS('',")
        .expect("the solid has a void");
    let end = start + text[start..].find(';').expect("the record ends");
    let inside = &text[start + "BREP_WITH_VOIDS('',".len()..end - 1];
    let (outer, voids) = inside
        .split_once(",(")
        .expect("the outer shell and the voids");
    let model = format!(
        "SHELL_BASED_SURFACE_MODEL('',({outer},{}))",
        voids.trim_end_matches(')')
    );
    let text = format!("{}{model}{}", &text[..start], &text[end..]);
    let read = read(text.as_bytes(), &ReadOptions::default()).expect("the file reads");
    let (_, entry) = read.assembly.parts().next().expect("the file has its part");
    assert_eq!(kinds(entry), [ShellKind::Outer, ShellKind::Void]);
}

#[test]
fn a_part_of_two_pieces_writes_as_two_solids() {
    let (mut part, _) = golf_ops::cuboid(1., 1., 1.).expect("the box is valid");
    let (apart, _) = golf_ops::cuboid(1., 1., 1.).expect("the box is valid");
    let apart = placed(apart, &golf_spaces::Isometry3::translation(3., 0., 0.));
    golf_ops::boolean(&mut part, &apart, golf_ops::BooleanOp::Fuse).expect("the boxes fuse");
    assert_eq!(part.shells().count(), 2);
    let text = write(&one_part(part), &WriteOptions::default()).expect("the part writes");
    let data = golf_step::StepData::parse(text.as_bytes()).expect("the text parses");
    assert_eq!(
        (
            data.all("MANIFOLD_SOLID_BREP").len(),
            data.all("BREP_WITH_VOIDS").len()
        ),
        (2, 0)
    );
}

/// How near a placement read back must be to the one written, in each entry of its matrix.
const PLACED: f64 = 1e-12;

/// `text` with the last two arguments of each `record('','',#a,#b)` swapped.
fn swapped(text: &str, record: &str) -> String {
    let opening = format!("{record}('','',");
    text.lines()
        .map(|line| match line.split_once(&opening) {
            Some((before, after)) => {
                let (args, rest) = after.split_once(')').expect("the record closes");
                let (a, b) = args.split_once(',').expect("the record has two references");
                format!("{before}{opening}{b},{a}){rest}")
            }
            None => line.to_string(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// `text` with `lines` added at the end of its data.
fn appended(text: &str, lines: &str) -> String {
    let (data, end) = text
        .rsplit_once("ENDSEC;")
        .expect("the file has a data section");
    format!("{data}{lines}\nENDSEC;{end}")
}

/// The box turned a quarter about z and moved to (1, 2, 3), as the root's one child.
fn placed_box() -> (Assembly, golf_core::geometry::Isometry<3>) {
    let (part, _) = golf_ops::cuboid(1., 2., 3.).expect("the box is valid");
    let mut assembly = Assembly::new();
    let root = assembly.root_key();
    let key = definition(&mut assembly, part, "box", None);
    let placement = golf_spaces::Isometry3::from_parts(
        golf_spaces::Vector3::new(1., 2., 3.),
        golf_spaces::Rotation3::from_axis_angle(
            golf_spaces::Vector3::Z,
            core::f64::consts::FRAC_PI_2,
        ),
    );
    place(&mut assembly, root, key, placement);
    (assembly, placement)
}

fn placements(assembly: &Assembly) -> Vec<glam::DMat4> {
    assembly
        .body_instances()
        .iter()
        .map(|i| i.placement.raw().to_mat4())
        .collect()
}

fn same_placements(found: &[glam::DMat4], expected: &[glam::DMat4]) {
    assert_eq!(found.len(), expected.len());
    for (f, e) in found.iter().zip(expected) {
        assert!(f.abs_diff_eq(*e, PLACED), "{f} is not {e}");
    }
}

#[test]
fn a_component_is_placed_whichever_way_its_relationship_names_the_two_shapes() {
    let (assembly, placement) = placed_box();
    let text = write(&assembly, &WriteOptions::default()).expect("the assembly writes");
    let expected = vec![placement.to_mat4()];
    let read_back = read(text.as_bytes(), &ReadOptions::default()).expect("the file reads");
    assert_eq!(read_back.warnings, vec![]);
    same_placements(&placements(&read_back.assembly), &expected);
    // The parent's shape first, and the transformation's items in the same order.
    let reversed = swapped(
        &swapped(&text, "REPRESENTATION_RELATIONSHIP"),
        "ITEM_DEFINED_TRANSFORMATION",
    );
    assert_ne!(reversed, text);
    let read_back = read(reversed.as_bytes(), &ReadOptions::default()).expect("the file reads");
    assert_eq!(read_back.warnings, vec![]);
    same_placements(&placements(&read_back.assembly), &expected);
}

#[test]
fn a_component_with_no_placement_is_left_out_with_a_warning() {
    let (assembly, _) = placed_box();
    let text = write(&assembly, &WriteOptions::default()).expect("the assembly writes");
    let unplaced = text
        .lines()
        .filter(|l| !l.contains("CONTEXT_DEPENDENT_SHAPE_REPRESENTATION("))
        .collect::<Vec<_>>()
        .join("\n");
    let read_back = read(unplaced.as_bytes(), &ReadOptions::default()).expect("the file reads");
    let problems = read_back
        .warnings
        .iter()
        .map(|w| w.problem.clone())
        .collect::<Vec<_>>();
    assert_eq!(problems, vec![Problem::Unplaced, Problem::NotPlaced]);
    assert_eq!(read_back.assembly.body_instances().len(), 0);
}

#[test]
fn a_usage_that_makes_a_product_its_own_component_is_left_out_with_a_warning() {
    let (assembly, placement) = placed_box();
    let text = write(&assembly, &WriteOptions::default()).expect("the assembly writes");
    let data = golf_step::StepData::parse(text.as_bytes()).expect("the text parses");
    let mut definitions = data
        .all("PRODUCT_DEFINITION")
        .iter()
        .map(|e| e.id)
        .collect::<Vec<_>>();
    definitions.sort();
    let [root, part] = definitions[..] else {
        panic!("{definitions:?} are not the root's and the part's");
    };
    // The part uses the root, as well as the root the part.
    let cycle = appended(
        &text,
        &format!(
            "#90001=NEXT_ASSEMBLY_USAGE_OCCURRENCE('c','c','',#{},#{},$);",
            part.0, root.0
        ),
    );
    let read_back = read(cycle.as_bytes(), &ReadOptions::default()).expect("the file reads");
    assert_eq!(
        read_back.warnings,
        vec![ReadWarning {
            id: Some(golf_step::Id(90001)),
            problem: Problem::Cycle
        }]
    );
    same_placements(&placements(&read_back.assembly), &[placement.to_mat4()]);
}

/// The id, items and context of the one representation of `kind` in `text`.
fn representation(text: &str, kind: &str) -> (String, Vec<String>, String) {
    let opening = format!("={kind}('',(");
    let line = text
        .lines()
        .find(|l| l.contains(&opening))
        .expect("the file has the representation");
    let (id, rest) = line.split_once(&opening).expect("the line opens it");
    let (items, context) = rest.split_once("),").expect("its items close");
    let context = context.trim_end_matches(");").to_string();
    (
        id.to_string(),
        items.split(',').map(str::to_string).collect(),
        context,
    )
}

#[test]
fn a_solid_placed_by_a_mapped_item_is_read_where_it_maps_to() {
    let (part, _) = golf_ops::cuboid(1., 2., 3.).expect("the box is valid");
    let text = write(&one_part(part), &WriteOptions::default()).expect("the part writes");
    let kind = "ADVANCED_BREP_SHAPE_REPRESENTATION";
    let (id, items, context) = representation(&text, kind);
    let [origin, solid] = items.as_slice() else {
        panic!("the representation holds its origin and its solid");
    };
    // The solid moves to a representation of its own, which a mapped item places at (10, 0, 0).
    let text = text.replace(
        &format!("{id}={kind}('',({origin},{solid}),{context});"),
        &format!("{id}=SHAPE_REPRESENTATION('',({origin},#90005),{context});"),
    );
    let text = appended(
        &text,
        &format!(
            "#90001={kind}('',({origin},{solid}),{context});\n\
             #90002=CARTESIAN_POINT('',(10.,0.,0.));\n\
             #90003=AXIS2_PLACEMENT_3D('',#90002,$,$);\n\
             #90004=REPRESENTATION_MAP({origin},#90001);\n\
             #90005=MAPPED_ITEM('',#90004,#90003);"
        ),
    );
    let read_back = read(text.as_bytes(), &ReadOptions::default()).expect("the file reads");
    assert_eq!(read_back.warnings, vec![]);
    let moved = golf_spaces::Isometry3::translation(10., 0., 0.).to_mat4();
    same_placements(&placements(&read_back.assembly), &[moved]);
    // A solid no product reaches is left out, with a warning naming it.
    let (_, shell) = text
        .lines()
        .find_map(|l| l.split_once("=MANIFOLD_SOLID_BREP('',"))
        .expect("the file has the solid");
    let text = appended(&text, &format!("#90006=MANIFOLD_SOLID_BREP('',{shell}"));
    let read_back = read(text.as_bytes(), &ReadOptions::default()).expect("the file reads");
    assert_eq!(
        read_back.warnings,
        vec![ReadWarning {
            id: Some(golf_step::Id(90006)),
            problem: Problem::Unreached
        }]
    );
    assert_eq!(read_back.assembly.parts().count(), 1);
}

#[test]
fn a_file_in_inches_given_as_complex_instances_reads_in_millimetres() {
    const INCH: f64 = 25.4;
    let (part, _) = golf_ops::cuboid(1., 2., 3.).expect("the box is valid");
    let text = write(&one_part(part), &WriteOptions::default()).expect("the part writes");
    let millimetres = "( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) )";
    assert_eq!(text.matches(millimetres).count(), 1);
    let text = appended(
        &text.replace(
            millimetres,
            "(CONVERSION_BASED_UNIT('INCH',#90002)LENGTH_UNIT()NAMED_UNIT(#90003))",
        ),
        &format!(
            "#90001={millimetres};\n\
             #90002=(LENGTH_MEASURE_WITH_UNIT()MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#90001));\n\
             #90003=DIMENSIONAL_EXPONENTS(1.,0.,0.,0.,0.,0.,0.);"
        ),
    );
    let read_back = read(text.as_bytes(), &ReadOptions::default()).expect("the file reads");
    assert_eq!(read_back.warnings, vec![]);
    let (_, entry) = read_back
        .assembly
        .parts()
        .next()
        .expect("the file has its part");
    let volume = entry
        .mass_properties()
        .expect("every face has a domain")
        .volume;
    let expected = 6. * INCH.powi(3);
    assert!((volume - expected).abs() <= 1e-9 * expected, "{volume}");
}

#[test]
fn each_part_is_written_with_its_own_uncertainty() {
    const LOOSE: f64 = 1e-3;
    // One box with every record loose, the other as made.
    let (mut loose, _) = golf_ops::cuboid(1., 1., 1.).expect("the box is valid");
    let entities = loose
        .vertices()
        .map(|(v, _)| golf_core::part::Entity::Vertex(v))
        .chain(loose.edges().map(|(e, _)| golf_core::part::Entity::Edge(e)))
        .chain(loose.faces().map(|(f, _)| golf_core::part::Entity::Face(f)))
        .collect::<Vec<_>>();
    {
        let mut operation = golf_core::part::Operation::new(loose).expect("the part is current");
        let mut edit = operation.batch().expect("the operation is editable");
        for entity in entities {
            match entity {
                golf_core::part::Entity::Vertex(key) => {
                    let reference = edit.vertex(key).expect("the vertex belongs to the part");
                    edit.raise_vertex_tolerance(reference, LOOSE, golf_core::part::Reason::Gap)
                }
                golf_core::part::Entity::Edge(key) => {
                    let reference = edit.edge(key).expect("the edge belongs to the part");
                    edit.raise_edge_tolerance(reference, LOOSE, golf_core::part::Reason::Gap)
                }
                golf_core::part::Entity::Face(key) => {
                    let reference = edit.face(key).expect("the face belongs to the part");
                    edit.raise_face_tolerance(reference, LOOSE, golf_core::part::Reason::Gap)
                }
                _ => unreachable!("only vertices, edges and faces were selected"),
            }
            .expect("the record is in the box");
        }
        edit.materialize()
            .expect("the batch preserves the part structure");
        loose = operation.commit().expect("the edit accepts").0;
    }
    let (tight, _) = golf_ops::cuboid(1., 1., 1.).expect("the box is valid");
    let mut assembly = Assembly::new();
    for (name, part, x) in [("loose", loose, 0.), ("tight", tight, 5.)] {
        let root = assembly.root_key();
        let key = definition(&mut assembly, part, name, None);
        place(
            &mut assembly,
            root,
            key,
            golf_spaces::Isometry3::translation(x, 0., 0.),
        );
    }
    let text = write(&assembly, &WriteOptions::default()).expect("the assembly writes");
    let stated = text
        .lines()
        .filter(|line| line.contains("UNCERTAINTY_MEASURE_WITH_UNIT"))
        .count();
    assert_eq!(stated, 2);
    assert!(text.contains("LENGTH_MEASURE(0.001)"), "{text}");
    let read_back = read(text.as_bytes(), &ReadOptions::default()).expect("the file reads");
    assert_eq!(read_back.warnings, vec![]);
    // Every record is read at its representation's uncertainty, or the precise tolerance where
    // that is less.
    let largest = read_back
        .assembly
        .parts()
        .map(|(_, p)| {
            let tolerance = p.edges().map(|(_, e)| e.tolerance()).fold(0., f64::max);
            (p.name().unwrap_or("").to_owned(), tolerance)
        })
        .collect::<Vec<_>>();
    assert_eq!(
        largest,
        vec![
            ("loose".to_string(), golf_step_io::PRECISE_TOLERANCE),
            ("tight".to_string(), golf_core::part::BASE_TOLERANCE)
        ]
    );
}

#[test]
fn a_part_is_written_with_its_smallest_tolerance() {
    const LOOSE: f64 = 1e-3;
    // A box with one edge loose, though it lies on its faces and ends at its vertices.
    let (mut part, _) = golf_ops::cuboid(1., 1., 1.).expect("the box is valid");
    let edge = part.edges().next().expect("the box has edges").0;
    {
        let mut operation = golf_core::part::Operation::new(part).expect("the part is current");
        let mut edit = operation.batch().expect("the operation is editable");
        {
            let edge = edit.edge(edge).expect("the edge belongs to the part");
            edit.raise_edge_tolerance(edge, LOOSE, golf_core::part::Reason::Gap)
        }
        .expect("the edge is in the box");
        edit.materialize()
            .expect("the batch preserves the part structure");
        part = operation.commit().expect("the edit accepts").0;
    }
    let text = write(&one_part(part), &WriteOptions::default()).expect("the part writes");
    let uncertainty = text
        .split_once("UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(")
        .and_then(|(_, rest)| rest.split_once(')'))
        .map(|(value, _)| value.parse::<f64>().expect("a number"));
    assert_eq!(uncertainty, Some(golf_core::part::BASE_TOLERANCE));
    // Reading measures the edge again, and finds it no looser than the others.
    let read_back = read(text.as_bytes(), &ReadOptions::default()).expect("the file reads");
    let (_, entry) = read_back
        .assembly
        .parts()
        .next()
        .expect("the file has its part");
    assert!(
        entry
            .edges()
            .all(|(_, e)| e.tolerance() == golf_core::part::BASE_TOLERANCE)
    );
}

#[test]
fn a_solid_and_shell_given_as_complex_instances_read_as_simple_ones() {
    let (part, _) = golf_ops::cuboid(1., 2., 3.).expect("the box is valid");
    let text = write(&one_part(part), &WriteOptions::default()).expect("the part writes");
    let complex = text
        .lines()
        .map(|line| {
            if let Some((id, rest)) = line.split_once("=MANIFOLD_SOLID_BREP('',") {
                let shell = rest.strip_suffix(");").expect("the solid ends its line");
                format!(
                    "{id}=(GEOMETRIC_REPRESENTATION_ITEM()MANIFOLD_SOLID_BREP(#90001)\
                     REPRESENTATION_ITEM('')SOLID_MODEL());\n\
                     #90001=ORIENTED_CLOSED_SHELL('',*,{shell},.T.);"
                )
            } else if let Some((id, rest)) = line.split_once("=CLOSED_SHELL('',") {
                let faces = rest.strip_suffix(");").expect("the shell ends its line");
                format!(
                    "{id}=(CLOSED_SHELL()CONNECTED_FACE_SET({faces})REPRESENTATION_ITEM('')\
                     TOPOLOGICAL_REPRESENTATION_ITEM());"
                )
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(complex.matches("(CLOSED_SHELL()").count(), 1);
    assert_eq!(complex.matches("MANIFOLD_SOLID_BREP(#90001)").count(), 1);
    let simple = read(text.as_bytes(), &ReadOptions::default()).expect("the file reads");
    let read_back = read(complex.as_bytes(), &ReadOptions::default()).expect("the file reads");
    assert_eq!(read_back.warnings, vec![]);
    assert_eq!(counts(&read_back.assembly), counts(&simple.assembly));
    let volume = |assembly: &Assembly| {
        let (_, entry) = assembly.parts().next().expect("the file has its part");
        entry
            .mass_properties()
            .expect("every face has a domain")
            .volume
    };
    assert_eq!(volume(&read_back.assembly), volume(&simple.assembly));
}

/// How near a loft's volume read back must be to the one written, relative to it, beyond the
/// report's error times its area.
const VOLUME: f64 = 1e-9;

/// The region a sketch's curves bound, on the xy plane.
fn region(sketch: &golf_sketch::Sketch) -> golf_sketch::Region {
    golf_sketch::regions(&golf_sketch::wires(sketch, 1e-9).expect("the curves are valid"))
        .pop()
        .expect("the curves bound a region")
}

fn flat_sketch() -> golf_sketch::Sketch {
    golf_sketch::Sketch::new(golf_sketch::SketchSurface::XY)
}

fn circle(radius: f64) -> golf_sketch::Region {
    let mut sketch = flat_sketch();
    sketch.circle(golf_spaces::Point2::ZERO, radius);
    region(&sketch)
}

/// A square of side `side` centred on the origin.
fn square(side: f64) -> golf_sketch::Region {
    let h = side / 2.;
    let mut sketch = flat_sketch();
    sketch.polygon(
        &[(-h, -h), (h, -h), (h, h), (-h, h)].map(|(x, y)| golf_spaces::Point2::new(x, y)),
    );
    region(&sketch)
}

fn at_height(z: f64) -> golf_core::geometry::Isometry<3> {
    golf_spaces::Isometry3::translation(0., 0., z)
}

/// Checks a loft written and read back: valid, with its counts, each side within its face's
/// tolerance as the report says, and its volume within the report's error times its area, plus
/// what integration leaves.
fn check_written(part: golf_core::part::Part, faces: usize, edges: usize) {
    let mass = part.mass_properties().expect("every face has a domain");
    let tolerance = part.faces().map(|(_, f)| f.tolerance()).fold(0., f64::max);
    let (text, report) = golf_step_io::write_reported(&one_part(part), &WriteOptions::default())
        .expect("the loft writes");
    let read = read(text.as_bytes(), &ReadOptions::default()).expect("the file reads");
    let (_, entry) = read.assembly.parts().next().expect("the file has the part");
    let back = &entry;
    assert_eq!(back.validate(), Vec::<Issue>::new());
    assert_eq!((back.faces().count(), back.edges().count()), (faces, edges));
    assert!(report.approximated > 0);
    assert!(
        report.largest_error <= tolerance,
        "{} past {tolerance}",
        report.largest_error
    );
    let volume = back
        .mass_properties()
        .expect("every face has a domain")
        .volume;
    let allowed = report.largest_error * mass.area + VOLUME * mass.volume;
    assert!(
        (volume - mass.volume).abs() <= allowed,
        "the volume is {volume}, not {}",
        mass.volume
    );
}

#[test]
fn a_loft_writes_to_step_and_reads_back() {
    let (c, s) = (circle(4.), square(6.));
    let (part, _) = golf_ops::loft(
        &[(&c, at_height(0.)), (&s, at_height(10.))],
        golf_ops::LoftMatching::Length,
    )
    .expect("the sections loft");
    check_written(part, 7, 15);
}

#[test]
fn a_loft_of_three_sections_writes_within_its_tolerance_through_its_spline() {
    let (wide, narrow) = (circle(4.), circle(3.));
    let (part, _) = golf_ops::loft(
        &[
            (&wide, at_height(0.)),
            (&narrow, at_height(5.)),
            (&wide, at_height(10.)),
        ],
        golf_ops::LoftMatching::Length,
    )
    .expect("the sections loft");
    check_written(part, 3, 2);
}

/// A face 10 high on a surface of linear extrusion along z, 200 to 210 above the start of its
/// profile, a parabolic arc that rises 100 along z from `(0, 0)` to `(20, 10)`.
const EXTRUDED: &str = "ISO-10303-21;
HEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;
DATA;
#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=CARTESIAN_POINT('',(10.,0.,100.));
#3=CARTESIAN_POINT('',(20.,10.,100.));
#4=B_SPLINE_CURVE_WITH_KNOTS('',2,(#1,#2,#3),.UNSPECIFIED.,.F.,.F.,(3,3),(0.,1.),.UNSPECIFIED.);
#5=DIRECTION('',(0.,0.,1.));
#6=VECTOR('',#5,1.);
#7=SURFACE_OF_LINEAR_EXTRUSION('',#4,#6);
#10=CARTESIAN_POINT('',(0.,0.,200.));
#11=CARTESIAN_POINT('',(10.,0.,200.));
#12=CARTESIAN_POINT('',(20.,10.,200.));
#13=CARTESIAN_POINT('',(0.,0.,210.));
#14=CARTESIAN_POINT('',(10.,0.,210.));
#15=CARTESIAN_POINT('',(20.,10.,210.));
#20=VERTEX_POINT('',#10);
#21=VERTEX_POINT('',#12);
#22=VERTEX_POINT('',#15);
#23=VERTEX_POINT('',#13);
#30=B_SPLINE_CURVE_WITH_KNOTS('',2,(#10,#11,#12),.UNSPECIFIED.,.F.,.F.,(3,3),(0.,1.),.UNSPECIFIED.);
#31=B_SPLINE_CURVE_WITH_KNOTS('',2,(#13,#14,#15),.UNSPECIFIED.,.F.,.F.,(3,3),(0.,1.),.UNSPECIFIED.);
#32=LINE('',#12,#6);
#33=LINE('',#10,#6);
#40=EDGE_CURVE('',#20,#21,#30,.T.);
#41=EDGE_CURVE('',#21,#22,#32,.T.);
#42=EDGE_CURVE('',#23,#22,#31,.T.);
#43=EDGE_CURVE('',#20,#23,#33,.T.);
#50=ORIENTED_EDGE('',*,*,#40,.T.);
#51=ORIENTED_EDGE('',*,*,#41,.T.);
#52=ORIENTED_EDGE('',*,*,#42,.F.);
#53=ORIENTED_EDGE('',*,*,#43,.F.);
#60=EDGE_LOOP('',(#50,#51,#52,#53));
#61=FACE_OUTER_BOUND('',#60,.T.);
#62=ADVANCED_FACE('',(#61),#7,.T.);
#63=OPEN_SHELL('',(#62));
#64=SHELL_BASED_SURFACE_MODEL('',(#63));
#65=AXIS2_PLACEMENT_3D('',#1,$,$);
#66=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));
#67=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNIT_ASSIGNED_CONTEXT((#66))REPRESENTATION_CONTEXT('',''));
#68=MANIFOLD_SURFACE_SHAPE_REPRESENTATION('',(#65,#64),#67);
ENDSEC;
END-ISO-10303-21;";

/// The area of [`EXTRUDED`]'s face: 10 times the length of the parabola, `20·√(1 + t²)` per unit
/// of its parameter `t` from 0 to 1.
fn extruded_area() -> f64 {
    100. * (core::f64::consts::SQRT_2 + golf_spaces::real::asinh(1.))
}

/// How far an integrated area may be from its closed form, relative to it.
const AREA_ROUNDING: f64 = 1e-10;

/// The one face of a file's only part, which must be on an extrusion, and its area.
fn extruded_face(text: &str) -> (std::sync::Arc<golf_core::part::Part>, f64) {
    let read = read(text.as_bytes(), &ReadOptions::default()).expect("the file reads");
    assert_eq!(read.warnings, vec![]);
    let (_, entry) = read.assembly.parts().next().expect("the file has its part");
    let part = entry.clone();
    let faces = part.faces().map(|(f, _)| f).collect::<Vec<_>>();
    let [face] = faces[..] else {
        panic!("{} faces, not one", faces.len());
    };
    let view = part.face(face).expect("the face exists");
    assert!(
        matches!(
            view.surface_local().geometry.as_ref(),
            golf_core::geometry::Surface::Extrusion(_)
        ),
        "{:?}",
        view.surface_local().geometry
    );
    let area = view.area().expect("the face has a domain");
    (part, area)
}

/// A vertex further out than a 64-bit grid of the tolerance reaches, as a damaged file can have.
#[test]
fn a_vertex_beyond_the_tolerance_grid_reads_without_a_panic() {
    let text = EXTRUDED.replace(
        "#13=CARTESIAN_POINT('',(0.,0.,210.));",
        "#13=CARTESIAN_POINT('',(0.,0.,1.E30));",
    );
    // A tolerance of its own, as the tolerance in proportion to the file's size would be too
    // large to reach the edge of the grid.
    let options = ReadOptions {
        default_tolerance: Some(1e-3),
        ..Default::default()
    };
    // Whether such a file reads or is refused, reading it gives a result.
    let _ = read(text.as_bytes(), &options);
}

#[test]
fn a_face_far_along_a_surface_of_linear_extrusion_is_on_it_and_writes_back_as_one() {
    let expected = extruded_area();
    let (part, area) = extruded_face(EXTRUDED);
    assert!(
        (area - expected).abs() <= AREA_ROUNDING * expected,
        "the area is {area}, not {expected}"
    );
    let tolerance = golf_core::mesh::Tolerance::new(0.01, 0.3);
    let owner = part.owners().next().expect("the face has an owner");
    let mesh = golf_core::mesh::mesh(&part, owner, &tolerance, golf_core::mesh::UvSource::Pcurve)
        .expect("the part can be read");
    mesh.whole().expect("the face meshes");
    // Within the chord tolerance of the face, which is within its own tolerance of the file's.
    let deviation = mesh.deviation.expect("a chord was asked for");
    let own = part.faces().map(|(_, f)| f.tolerance()).fold(0., f64::max);
    assert!(deviation.bound() <= tolerance.chord + own, "{deviation:?}");

    let (text, report) = golf_step_io::write_reported(&one_part(part), &WriteOptions::default())
        .expect("the face writes");
    assert!(text.contains("SURFACE_OF_LINEAR_EXTRUSION("));
    assert_eq!(report.approximated, 0);
    let (_, back) = extruded_face(&text);
    assert!(
        (back - expected).abs() <= AREA_ROUNDING * expected,
        "the area read back is {back}, not {expected}"
    );
}

/// Each part's numbers of vertices, edges and faces.
fn part_counts(part: &golf_core::part::Part) -> (usize, usize, usize) {
    (
        part.vertices().count(),
        part.edges().count(),
        part.faces().count(),
    )
}

/// The part of the only entry in a file read without warnings.
fn only_part(text: &str) -> std::sync::Arc<golf_core::part::Part> {
    let read = read(text.as_bytes(), &ReadOptions::default()).expect("the file reads");
    assert_eq!(read.warnings, vec![]);
    let parts = read
        .assembly
        .parts()
        .map(|(_, p)| p.clone())
        .collect::<Vec<_>>();
    let [part] = &parts[..] else {
        panic!("{} parts, not one", parts.len());
    };
    part.clone()
}

#[test]
fn an_edge_is_not_split_at_the_apex_of_a_cone_whose_face_it_does_not_bound() {
    // A truncated cone, and a post standing on its top whose edge on the axis passes its apex at
    // (0, 0, 2).
    let (mut part, _) = golf_ops::cone(2., 1., 1.).expect("the cone is valid");
    let (post, _) = golf_ops::cuboid(0.5, 0.5, 2.).expect("the post is valid");
    let post = placed(post, &golf_spaces::Isometry3::translation(0., 0., 1.));
    golf_ops::boolean(&mut part, &post, golf_ops::BooleanOp::Fuse).expect("the parts fuse");
    assert_eq!(part.shells().count(), 1);
    let text = write(
        &one_part(part.snapshot().expect("complete part snapshot")),
        &WriteOptions::default(),
    )
    .expect("the part writes");
    let back = only_part(&text);
    assert_eq!(back.validate(), Vec::<Issue>::new());
    assert_eq!(part_counts(&back), part_counts(&part));
}

/// Half, `x ≥ 0`, of the surface of revolution about z of a cubic Bézier profile from `(0, 0, -1)`
/// out to `x = 3/4` and back to `(0, 0, 1)`, and the face across it bounded by one B-spline edge
/// from the pole at `(0, 0, -1)` round through the other pole and back.
const HALF_SPINDLE: &str = "ISO-10303-21;
HEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');
FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;
DATA;
#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=DIRECTION('',(0.,0.,1.));
#4=DIRECTION('',(0.,1.,0.));
#5=DIRECTION('',(-1.,0.,0.));
#6=AXIS1_PLACEMENT('',#1,#2);
#10=CARTESIAN_POINT('',(0.,0.,-1.));
#11=CARTESIAN_POINT('',(1.,0.,-1.));
#12=CARTESIAN_POINT('',(1.,0.,1.));
#13=CARTESIAN_POINT('',(0.,0.,1.));
#14=B_SPLINE_CURVE_WITH_KNOTS('',3,(#10,#11,#12,#13),.UNSPECIFIED.,.F.,.F.,(4,4),(0.,1.),
.UNSPECIFIED.);
#15=SURFACE_OF_REVOLUTION('',#14,#6);
#20=AXIS2_PLACEMENT_3D('',#1,#5,#4);
#21=PLANE('',#20);
#22=CARTESIAN_POINT('',(0.,1.,-1.));
#23=CARTESIAN_POINT('',(0.,1.,1.));
#24=CARTESIAN_POINT('',(0.,-1.,1.));
#25=CARTESIAN_POINT('',(0.,-1.,-1.));
#26=B_SPLINE_CURVE_WITH_KNOTS('',3,(#10,#22,#23,#13,#24,#25,#10),.UNSPECIFIED.,.T.,.F.,(4,3,4),
(0.,1.,2.),.UNSPECIFIED.);
#27=VERTEX_POINT('',#10);
#28=EDGE_CURVE('',#27,#27,#26,.T.);
#30=ORIENTED_EDGE('',*,*,#28,.T.);
#31=EDGE_LOOP('',(#30));
#32=FACE_OUTER_BOUND('',#31,.T.);
#33=ADVANCED_FACE('',(#32),#15,.T.);
#34=ORIENTED_EDGE('',*,*,#28,.F.);
#35=EDGE_LOOP('',(#34));
#36=FACE_OUTER_BOUND('',#35,.T.);
#37=ADVANCED_FACE('',(#36),#21,.T.);
#40=CLOSED_SHELL('',(#33,#37));
#41=MANIFOLD_SOLID_BREP('',#40);
#42=AXIS2_PLACEMENT_3D('',#1,$,$);
#43=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));
#44=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNIT_ASSIGNED_CONTEXT((#43))
REPRESENTATION_CONTEXT('',''));
#45=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#42,#41),#44);
ENDSEC;
END-ISO-10303-21;";

/// How far an integrated volume may be from its closed form, relative to it.
const VOLUME_ROUNDING: f64 = 1e-9;

#[test]
fn an_edge_through_a_pole_of_a_surface_of_revolution_is_split_there() {
    let part = only_part(HALF_SPINDLE);
    assert_eq!(part.validate(), Vec::<Issue>::new());
    // A vertex at each pole, and the edge split at the one it passes through.
    assert_eq!(part_counts(&part), (2, 2, 2));
    // Half of π ∫ r² dz, with r = 3t(1 - t) and z' = 12t(1 - t).
    let expected = 27. / 70. * core::f64::consts::PI;
    let volume = part
        .mass_properties()
        .expect("every face has a domain")
        .volume;
    assert!(
        (volume - expected).abs() <= VOLUME_ROUNDING * expected,
        "the volume is {volume}, not {expected}"
    );
}

/// A file of one face, `#100`, given by `lines`, as a surface model in millimetres.
fn one_face_file(lines: &str) -> String {
    format!(
        "ISO-10303-21;
HEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');
FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;
DATA;
{lines}
#101=OPEN_SHELL('',(#100));
#102=SHELL_BASED_SURFACE_MODEL('',(#101));
#103=CARTESIAN_POINT('',(0.,0.,0.));
#104=AXIS2_PLACEMENT_3D('',#103,$,$);
#105=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));
#106=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNIT_ASSIGNED_CONTEXT((#105))
REPRESENTATION_CONTEXT('',''));
#107=MANIFOLD_SURFACE_SHAPE_REPRESENTATION('',(#104,#102),#106);
ENDSEC;
END-ISO-10303-21;"
    )
}

/// The tolerance [`one_face_file`]s are read with.
const GIVEN_TOLERANCE: f64 = 1e-6;

/// The part in a file read with [`GIVEN_TOLERANCE`], without warnings, and the report.
fn read_with_given_tolerance(
    text: &str,
) -> (
    std::sync::Arc<golf_core::part::Part>,
    golf_step_io::ReadReport,
) {
    let options = ReadOptions {
        default_tolerance: Some(GIVEN_TOLERANCE),
        ..Default::default()
    };
    let read = read(text.as_bytes(), &options).expect("the file reads");
    assert_eq!(read.warnings, vec![]);
    let (_, entry) = read.assembly.parts().next().expect("the file has its part");
    (entry.clone(), read.report)
}

/// The square from (0, 0) to (10, 10) at z = 0, its edges `#40` to `#43`, on surface `#9`, which
/// the other lines give.
fn square_face(lines: &str, side_x10: &str) -> String {
    one_face_file(&format!(
        "{lines}
#10=CARTESIAN_POINT('',(0.,0.,0.));
#11=CARTESIAN_POINT('',(10.,0.,0.));
#12=CARTESIAN_POINT('',(10.,10.,0.));
#13=CARTESIAN_POINT('',(0.,10.,0.));
#20=VERTEX_POINT('',#10);
#21=VERTEX_POINT('',#11);
#22=VERTEX_POINT('',#12);
#23=VERTEX_POINT('',#13);
#24=DIRECTION('',(1.,0.,0.));
#25=DIRECTION('',(0.,1.,0.));
#26=VECTOR('',#24,1.);
#27=VECTOR('',#25,1.);
#30=LINE('',#10,#26);
#31={side_x10};
#32=LINE('',#13,#26);
#33=LINE('',#10,#27);
#40=EDGE_CURVE('',#20,#21,#30,.T.);
#41=EDGE_CURVE('',#21,#22,#31,.T.);
#42=EDGE_CURVE('',#23,#22,#32,.T.);
#43=EDGE_CURVE('',#20,#23,#33,.T.);
#50=ORIENTED_EDGE('',*,*,#40,.T.);
#51=ORIENTED_EDGE('',*,*,#41,.T.);
#52=ORIENTED_EDGE('',*,*,#42,.F.);
#53=ORIENTED_EDGE('',*,*,#43,.F.);
#60=EDGE_LOOP('',(#50,#51,#52,#53));
#61=FACE_OUTER_BOUND('',#60,.T.);
#100=ADVANCED_FACE('',(#61),#9,.T.);"
    ))
}

#[test]
fn a_face_recognised_as_a_plane_takes_the_tolerance_plus_how_far_it_was_found() {
    // A bilinear patch over the square with the corner at (10, 10) raised by 4e-8.
    let text = square_face(
        "#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=CARTESIAN_POINT('',(0.,10.,0.));
#3=CARTESIAN_POINT('',(10.,0.,0.));
#4=CARTESIAN_POINT('',(10.,10.,4.E-8));
#9=B_SPLINE_SURFACE_WITH_KNOTS('',1,1,((#1,#2),(#3,#4)),.UNSPECIFIED.,.F.,.F.,.F.,(2,2),(2,2),
(0.,1.),(0.,1.),.UNSPECIFIED.);",
        "LINE('',#11,#27)",
    );
    let (part, report) = read_with_given_tolerance(&text);
    assert_eq!(report.surfaces_recognised, 1);
    assert!(report.largest_recognised > 0.);
    let tolerances = part.faces().map(|(_, f)| f.tolerance()).collect::<Vec<_>>();
    assert_eq!(
        tolerances,
        vec![GIVEN_TOLERANCE + report.largest_recognised]
    );
}

#[test]
fn an_edge_recognised_as_a_line_takes_the_tolerance_plus_how_far_it_was_found() {
    // The side at x = 10 a quadratic B-spline bowed 1e-8 off its line at its middle.
    let text = square_face(
        "#9=PLANE('',#8);
#8=AXIS2_PLACEMENT_3D('',#10,$,$);
#5=CARTESIAN_POINT('',(10.,5.,2.E-8));",
        "B_SPLINE_CURVE_WITH_KNOTS('',2,(#11,#5,#12),.UNSPECIFIED.,.F.,.F.,(3,3),(0.,1.),\
         .UNSPECIFIED.)",
    );
    let (part, report) = read_with_given_tolerance(&text);
    assert_eq!(report.recognised, 1);
    assert!(report.largest_recognised > 0.);
    let mut tolerances = part.edges().map(|(_, e)| e.tolerance()).collect::<Vec<_>>();
    tolerances.sort_by(f64::total_cmp);
    assert_eq!(
        tolerances,
        vec![
            GIVEN_TOLERANCE,
            GIVEN_TOLERANCE,
            GIVEN_TOLERANCE,
            GIVEN_TOLERANCE + report.largest_recognised
        ]
    );
}

#[test]
fn a_face_whose_side_is_snapped_to_a_point_takes_the_tolerance_plus_how_far_it_moved() {
    // Lines from a side at x = 0 only 1e-7 long, snapped to its middle, to a parabolic arc at
    // x = 10.
    const MOVED: f64 = 5e-8;
    let text = one_face_file(
        "#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=CARTESIAN_POINT('',(0.,5.E-8,0.));
#3=CARTESIAN_POINT('',(0.,1.E-7,0.));
#4=CARTESIAN_POINT('',(10.,0.,0.));
#5=CARTESIAN_POINT('',(10.,5.,4.));
#6=CARTESIAN_POINT('',(10.,10.,0.));
#9=B_SPLINE_SURFACE_WITH_KNOTS('',1,2,((#1,#2,#3),(#4,#5,#6)),.UNSPECIFIED.,.F.,.F.,.F.,(2,2),
(3,3),(0.,1.),(0.,1.),.UNSPECIFIED.);
#20=VERTEX_POINT('',#1);
#21=VERTEX_POINT('',#4);
#22=VERTEX_POINT('',#6);
#24=DIRECTION('',(1.,0.,0.));
#25=DIRECTION('',(-1.,-1.,0.));
#26=VECTOR('',#24,1.);
#27=VECTOR('',#25,1.);
#30=LINE('',#1,#26);
#31=B_SPLINE_CURVE_WITH_KNOTS('',2,(#4,#5,#6),.UNSPECIFIED.,.F.,.F.,(3,3),(0.,1.),.UNSPECIFIED.);
#32=LINE('',#6,#27);
#40=EDGE_CURVE('',#20,#21,#30,.T.);
#41=EDGE_CURVE('',#21,#22,#31,.T.);
#42=EDGE_CURVE('',#22,#20,#32,.T.);
#50=ORIENTED_EDGE('',*,*,#40,.T.);
#51=ORIENTED_EDGE('',*,*,#41,.T.);
#52=ORIENTED_EDGE('',*,*,#42,.T.);
#60=EDGE_LOOP('',(#50,#51,#52));
#61=FACE_OUTER_BOUND('',#60,.T.);
#100=ADVANCED_FACE('',(#61),#9,.T.);",
    );
    let (part, report) = read_with_given_tolerance(&text);
    assert_eq!(report.surfaces_recognised, 0);
    let tolerances = part.faces().map(|(_, f)| f.tolerance()).collect::<Vec<_>>();
    assert_eq!(tolerances, vec![GIVEN_TOLERANCE + MOVED]);
}

/// The share of its record's tolerance a fit may use.
const FIT_SHARE: f64 = 0.1;

#[test]
fn a_fitted_curve_is_within_a_tenth_of_its_tolerance_and_leaves_the_written_uncertainty_alone() {
    use std::sync::Arc;

    use golf_core::geometry::Curve;
    use golf_core::geometry::SpaceCurve;
    use golf_core::geometry::Umm;

    const BASE: f64 = golf_core::part::BASE_TOLERANCE;
    // A face on the plane z = 0 between a half sine wave from (0, 0) up to 5 and down to (10, 0),
    // built on the plane, and the line back. A sinusoid has no form in STEP, so the arch is fitted.
    // Every record has the base tolerance.
    let arch = golf_core::geometry::Sinusoid::new(
        golf_spaces::Vector2::X,
        golf_spaces::Vector2::ZERO,
        golf_spaces::Vector2::new(0., 5.),
        core::f64::consts::PI / 10.,
        10.,
    )
    .expect("the wave is valid");
    let isometry = golf_spaces::Isometry2::IDENTITY;
    let plane = Arc::new(golf_core::geometry::Placed::new(
        golf_core::geometry::Surface::Plane(golf_core::geometry::Plane),
        golf_spaces::Rigid::IDENTITY,
    ));
    let arch = SpaceCurve::on_surface(
        plane.clone(),
        golf_core::geometry::Pcurve::new(
            Curve::Sinusoid(arch),
            golf_spaces::Rigid::new(isometry).expect("finite pcurve placement"),
        ),
    )
    .expect("the plane is shallow");
    let (start, end) = (
        golf_spaces::Point3::ZERO,
        golf_spaces::Point3::new(10., 0., 0.),
    );
    let (line, placed) =
        golf_core::geometry::Line::along(&end, &(start - end), 10.).expect("the line has length");
    let mut operation =
        golf_core::part::Operation::construction().expect("a part stream is available");
    let mut part = operation.batch().expect("the operation is editable");
    let a = part
        .add_vertex(start, BASE)
        .expect("the tolerance is valid");
    let b = part.add_vertex(end, BASE).expect("the tolerance is valid");
    let span = arch.span();
    let edges = [
        part.add_placed_edge(&arch, (Umm(0.), Umm(span)), [a, b], BASE),
        part.add_placed_edge(
            &SpaceCurve::free(
                Curve::Line(line),
                golf_spaces::Rigid::new(placed).expect("finite placement"),
            ),
            (Umm(0.), Umm(10.)),
            [b, a],
            BASE,
        ),
    ]
    .map(|e| golf_core::part::Coedge::new(e.expect("the edge joins its vertices"), false));
    // The loop runs clockwise seen from +z, so the face's normal is -z.
    let face = part
        .add_placed_face(&plane, false, vec![edges.to_vec()], BASE)
        .expect("the loop is closed");
    let shell = part.add_shell(vec![face]).expect("the face is in the part");
    part.add_sheet(shell, None).expect("sheet");

    part.materialize().expect("the sheet has valid structure");
    let part = operation.commit().expect("the sheet accepts").0;

    let (text, report) = golf_step_io::write_reported(&one_part(part), &WriteOptions::default())
        .expect("the part writes");
    assert_eq!(report.approximated, 1);
    assert!(report.largest_error > 0.);
    assert!(
        report.largest_error <= FIT_SHARE * BASE,
        "{}",
        report.largest_error
    );
    // Every record read back takes the uncertainty, the records' own tolerance: the fitted arch is
    // in the plane, so measuring it against its face raises nothing.
    let back = only_part(&text);
    let expected = BASE;
    let tolerances = back
        .vertices()
        .map(|(_, v)| v.tolerance())
        .chain(back.edges().map(|(_, e)| e.tolerance()))
        .chain(back.faces().map(|(_, f)| f.tolerance()))
        .collect::<Vec<_>>();
    assert_eq!(tolerances, vec![expected; 5]);
}

#[test]
fn a_tapered_helix_is_fitted_within_a_tenth_of_its_tolerance() {
    use std::sync::Arc;

    use golf_core::geometry::Curve;
    use golf_core::geometry::Umm;

    const BASE: f64 = golf_core::part::BASE_TOLERANCE;
    // Two and a half turns rising 2 each, from radius 3 to radius 2. STEP has no conical helix,
    // so the edge's curve is fitted.
    let helix = Curve::helix_tapered(3., 2., 2., 2.5).expect("the radii are positive");
    assert!(matches!(helix, Curve::Spiral(_)));
    let span = helix.span();
    let ends = [0., span].map(|u| golf_spaces::Point3::from(helix.point(Umm(u))));
    let mut part = golf_core::part::Part::new().expect("an empty part");
    part.edit(|operation| {
        let mut batch = operation.batch()?;
        let a = batch.add_vertex(ends[0], BASE)?;
        let b = batch.add_vertex(ends[1], BASE)?;
        let curve = golf_core::geometry::SpaceCurve::Free(Arc::new(
            golf_core::geometry::Placed::new(helix.clone(), golf_spaces::Rigid::IDENTITY),
        ));
        let edge = batch.add_placed_edge(&curve, (Umm(0.), Umm(span)), [a, b], BASE)?;
        let wire = batch.add_shell_contents(golf_core::part::ShellInput::Wire(vec![edge]))?;
        batch.add_wireframe(wire, None)?;
        batch.materialize()
    })
    .expect("a wire of one edge");
    let (text, report) = golf_step_io::write_reported(&one_part(part), &WriteOptions::default())
        .expect("the part writes");
    assert_eq!(report.approximated, 1);
    assert!(
        report.largest_error <= FIT_SHARE * BASE,
        "{}",
        report.largest_error
    );
    // Wireframes are not read back, so the fit is found in the text.
    assert_eq!(text.matches("B_SPLINE_CURVE_WITH_KNOTS").count(), 1);
}

#[test]
fn a_revolved_profile_is_written_exactly() {
    use core::f64::consts::FRAC_1_SQRT_2;
    use core::f64::consts::FRAC_PI_2;
    use std::sync::Arc;

    use golf_core::geometry::Curve;
    use golf_core::geometry::SpaceCurve;
    use golf_core::geometry::Umm;
    use golf_spaces::Point3;

    const BASE: f64 = golf_core::part::BASE_TOLERANCE;
    // A quarter of the top of a torus: the quarter circle of radius 1 about (3, 0) from (4, 0) up
    // to (3, 1), turned a quarter of the way round z. Its four sides are circular arcs.
    let profile = golf_core::geometry::Circle::new(1., FRAC_PI_2).expect("the arc is not zero");
    let turned = golf_core::geometry::Revolution::new(
        Curve::Circle(profile),
        golf_spaces::Isometry2::translation(3., 0.),
    )
    .expect("the profile is off the axis");
    let surface = Arc::new(golf_core::geometry::Placed::new(
        golf_core::geometry::Surface::from(turned),
        golf_spaces::Rigid::IDENTITY,
    ));
    let (r, s) = (FRAC_1_SQRT_2, 3. + FRAC_1_SQRT_2);
    let corners = [
        Point3::new(4., 0., 0.),
        Point3::new(0., 4., 0.),
        Point3::new(0., 3., 1.),
        Point3::new(3., 0., 1.),
    ];
    let mut operation =
        golf_core::part::Operation::construction().expect("a part stream is available");
    let mut part = operation.batch().expect("the operation is editable");
    let v = corners.map(|p| part.add_vertex(p, BASE).expect("the tolerance is valid"));
    // Each side as an arc from one corner through a middle to another, and whether the loop runs
    // against it.
    let sides = [
        (0, Point3::new(4. * r, 4. * r, 0.), 1, false),
        (1, Point3::new(0., s, r), 2, false),
        (3, Point3::new(3. * r, 3. * r, 1.), 2, true),
        (0, Point3::new(s, 0., r), 3, true),
    ];
    let coedges = sides
        .map(|(from, middle, to, reversed)| {
            let (arc, placed) =
                golf_core::geometry::Circle::through(&corners[from], &middle, &corners[to])
                    .expect("the corners are not in a line");
            let span = arc.span();
            let edge = part
                .add_placed_edge(
                    &SpaceCurve::free(
                        Curve::Circle(arc),
                        golf_spaces::Rigid::new(placed).expect("finite placement"),
                    ),
                    (Umm(0.), Umm(span)),
                    [v[from], v[to]],
                    BASE,
                )
                .expect("the arc joins its corners");
            golf_core::part::Coedge::new(edge, reversed)
        })
        .to_vec();
    // The loop runs along the turn, up, back and down: anticlockwise seen from outside.
    let face = part
        .add_placed_face(&surface, true, vec![coedges], BASE)
        .expect("the loop is closed");
    let shell = part.add_shell(vec![face]).expect("the face is in the part");
    part.add_sheet(shell, None).expect("sheet");

    part.materialize().expect("the sheet has valid structure");
    let part = operation.commit().expect("the sheet accepts").0;

    let (text, report) = golf_step_io::write_reported(&one_part(part), &WriteOptions::default())
        .expect("the part writes");
    assert!(text.contains("SURFACE_OF_REVOLUTION("));
    // The profile is written as the circle it is.
    assert_eq!((report.approximated, report.largest_error), (0, 0.));
    // The vertices and edges read back take the uncertainty, the records' own tolerance. The face
    // also takes how far it was found from the surface it is recognised as.
    let read = read(text.as_bytes(), &ReadOptions::default()).expect("the file reads");
    assert_eq!(read.warnings, vec![]);
    let (_, entry) = read.assembly.parts().next().expect("the file has its part");
    let expected = BASE;
    let records = entry
        .vertices()
        .map(|(_, v)| v.tolerance())
        .chain(entry.edges().map(|(_, e)| e.tolerance()))
        .collect::<Vec<_>>();
    assert_eq!(records, vec![expected; 8]);
    let faces = entry
        .faces()
        .map(|(_, f)| f.tolerance())
        .collect::<Vec<_>>();
    assert_eq!(faces, vec![expected + read.report.largest_recognised]);
}

/// A disc of radius 5 on the plane z = 0, bounded by one circle whose two vertices are given at
/// `start` and `end`.
fn disc(start: &str, end: &str) -> String {
    one_face_file(&format!(
        "#1=CARTESIAN_POINT('',(0.,0.,0.));
#8=AXIS2_PLACEMENT_3D('',#1,$,$);
#9=PLANE('',#8);
#10=CARTESIAN_POINT('',({start}));
#11=CARTESIAN_POINT('',({end}));
#20=VERTEX_POINT('',#10);
#21=VERTEX_POINT('',#11);
#30=CIRCLE('',#8,5.);
#40=EDGE_CURVE('',#20,#21,#30,.T.);
#50=ORIENTED_EDGE('',*,*,#40,.T.);
#60=EDGE_LOOP('',(#50));
#61=FACE_OUTER_BOUND('',#60,.T.);
#100=ADVANCED_FACE('',(#61),#9,.T.);"
    ))
}

/// The area of the only face of a file read without warnings.
fn face_area(text: &str) -> f64 {
    let part = only_part(text);
    let faces = part.faces().map(|(f, _)| f).collect::<Vec<_>>();
    let [face] = faces[..] else {
        panic!("{} faces, not one", faces.len());
    };
    part.face(face)
        .expect("the face exists")
        .area()
        .expect("the face has a domain")
}

#[test]
fn a_circle_alone_in_its_loop_goes_all_the_way_round_however_its_vertices_are_given() {
    let expected = 25. * core::f64::consts::PI;
    for (start, end) in [("5.,0.,0.", "5.,0.,0."), ("5.,0.,0.", "5.,1.E-9,0.")] {
        let area = face_area(&disc(start, end));
        assert!(
            (area - expected).abs() <= AREA_ROUNDING * expected,
            "{end}: the area is {area}, not {expected}"
        );
    }
}

/// The fillet where a cylinder of radius 2 stands on the plane z = 1, written with its loops running
/// the wrong way round its seam: the quarter of a torus' tube (major radius 3, minor radius 1, axis
/// down through (0, 0, 2)) between the circle of radius 3 on the plane and the circle of radius 2 on
/// the cylinder, joined by a seam.
/// The face faces away from the torus' normal.
const REVERSED_TORUS_FILLET: &str = "#1=CARTESIAN_POINT('',(0.,0.,2.));
#2=DIRECTION('',(0.,0.,-1.));
#3=DIRECTION('',(1.,0.,0.));
#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);
#9=TOROIDAL_SURFACE('',#4,3.,1.);
#10=CARTESIAN_POINT('',(3.,0.,1.));
#11=CARTESIAN_POINT('',(2.,0.,2.));
#12=VERTEX_POINT('',#10);
#13=VERTEX_POINT('',#11);
#14=DIRECTION('',(0.,0.,1.));
#15=CARTESIAN_POINT('',(0.,0.,1.));
#16=AXIS2_PLACEMENT_3D('',#15,#14,#3);
#17=CIRCLE('',#16,3.);
#18=AXIS2_PLACEMENT_3D('',#1,#14,#3);
#19=CIRCLE('',#18,2.);
#20=CARTESIAN_POINT('',(3.,0.,2.));
#21=DIRECTION('',(0.,1.,0.));
#22=AXIS2_PLACEMENT_3D('',#20,#21,#3);
#23=CIRCLE('',#22,1.);
#30=EDGE_CURVE('',#12,#12,#17,.T.);
#31=EDGE_CURVE('',#13,#13,#19,.T.);
#32=EDGE_CURVE('',#12,#13,#23,.T.);
#40=ORIENTED_EDGE('',*,*,#32,.F.);
#41=ORIENTED_EDGE('',*,*,#30,.F.);
#42=ORIENTED_EDGE('',*,*,#32,.T.);
#43=ORIENTED_EDGE('',*,*,#31,.T.);
#60=EDGE_LOOP('',(#40,#41,#42,#43));
#61=FACE_BOUND('',#60,.T.);
#100=ADVANCED_FACE('',(#61),#9,.F.);";

#[test]
fn a_torus_face_against_the_surface_s_normal_is_the_part_of_the_tube_its_loop_bounds() {
    use core::f64::consts::PI;
    // 2π r ∫ (R + r cos v) dv over the quarter v = π/2 to π, with R = 3 and r = 1.
    let expected = 3. * PI * PI - 2. * PI;
    // The loop runs round the rest of the tube, against the seam inside the face.
    let area = face_area(&one_face_file(REVERSED_TORUS_FILLET));
    assert!(
        (area - expected).abs() <= AREA_ROUNDING * expected,
        "the area is {area}, not {expected}"
    );
    // With the seam the other three quarters of its circle, the loop and the seam agree.
    let rest = 12. * PI * PI - expected;
    let long_seam = REVERSED_TORUS_FILLET.replace(
        "#32=EDGE_CURVE('',#12,#13,#23,.T.);",
        "#32=EDGE_CURVE('',#12,#13,#23,.F.);",
    );
    let area = face_area(&one_face_file(&long_seam));
    assert!(
        (area - rest).abs() <= AREA_ROUNDING * rest,
        "the area is {area}, not {rest}"
    );
}

#[test]
fn an_edge_shorter_than_the_tolerance_and_a_loop_of_them_are_left_out_with_warnings() {
    // The square's hole is two edges 1e-8 long, there and back.
    let text = square_face(
        "#9=PLANE('',#8);
#8=AXIS2_PLACEMENT_3D('',#10,$,$);
#70=CARTESIAN_POINT('',(5.,5.,0.));
#71=CARTESIAN_POINT('',(5.00000001,5.,0.));
#72=VERTEX_POINT('',#70);
#73=VERTEX_POINT('',#71);
#74=LINE('',#70,#26);
#75=LINE('',#71,#26);
#76=EDGE_CURVE('',#72,#73,#74,.T.);
#77=EDGE_CURVE('',#73,#72,#75,.F.);
#78=ORIENTED_EDGE('',*,*,#76,.T.);
#79=ORIENTED_EDGE('',*,*,#77,.T.);
#80=EDGE_LOOP('',(#78,#79));
#81=FACE_BOUND('',#80,.T.);",
        "LINE('',#11,#27)",
    )
    .replace(
        "#100=ADVANCED_FACE('',(#61),",
        "#100=ADVANCED_FACE('',(#61,#81),",
    );
    let read = read(text.as_bytes(), &ReadOptions::default()).expect("the file reads");
    let warnings = read
        .warnings
        .iter()
        .map(|w| (w.id, w.problem.clone()))
        .collect::<Vec<_>>();
    assert_eq!(
        warnings,
        [
            (76, Problem::ShortEdge),
            (77, Problem::ShortEdge),
            (100, Problem::EmptyLoop)
        ]
        .map(|(id, problem)| (Some(golf_step::Id(id)), problem))
    );
    let (_, entry) = read.assembly.parts().next().expect("the file has its part");
    let faces = entry.faces().map(|(f, _)| f).collect::<Vec<_>>();
    let area = entry
        .face(faces[0])
        .expect("the face exists")
        .area()
        .expect("the face has a domain");
    assert!((area - 100.).abs() <= AREA_ROUNDING * 100., "{area}");
}

/// `text`, a [`one_face_file`], with `uncertainty` as its representation's.
fn with_uncertainty(text: &str, uncertainty: f64) -> String {
    text.replace(
        "#101=OPEN_SHELL",
        &format!(
            "#108=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE({uncertainty}),#105,\
             'distance_accuracy_value','');\n#101=OPEN_SHELL"
        ),
    )
    .replace(
        "GLOBAL_UNIT_ASSIGNED_CONTEXT((#105))",
        "GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#108))GLOBAL_UNIT_ASSIGNED_CONTEXT((#105))",
    )
}

#[test]
fn an_uncertainty_above_the_largest_tolerance_is_capped_and_its_records_are_precise() {
    const STATED: f64 = 0.02;
    let text = square_face(
        "#9=PLANE('',#8);
#8=AXIS2_PLACEMENT_3D('',#10,$,$);",
        "LINE('',#11,#27)",
    );
    let read = read(
        with_uncertainty(&text, STATED).as_bytes(),
        &ReadOptions::default(),
    )
    .expect("the file reads");
    assert_eq!(read.warnings, vec![]);
    assert_eq!(
        (
            read.report.tolerances_capped,
            read.report.largest_stated_tolerance
        ),
        (1, STATED)
    );
    let (_, entry) = read.assembly.parts().next().expect("the file has its part");
    let vertices = entry
        .vertices()
        .map(|(_, v)| v.tolerance())
        .collect::<Vec<_>>();
    assert_eq!(vertices, [golf_step_io::PRECISE_TOLERANCE; 4]);
}

#[test]
fn a_ring_whose_wall_passes_a_corner_closer_than_the_files_uncertainty_fuses_with_it() {
    // A box's corner is 0.002 inside the outer wall of a ring. Read from a file whose uncertainty
    // is 0.001, a part whose records were all that loose had the ring's wall merged into the
    // corner's edge, and the fuse failed.
    const STATED: &str = "LENGTH_MEASURE(0.001)";
    const INSIDE: f64 = 0.002;
    let (corner, _) = golf_ops::cuboid(6., 6., 6.).expect("the box is valid");
    let corner = placed(
        placed(
            corner,
            &golf_spaces::Isometry3::rotation(golf_spaces::Vector3::Z * 25f64.to_radians()),
        ),
        &golf_spaces::Isometry3::translation(4. - INSIDE, 0., 16.),
    );
    let text = write(&one_part(corner), &WriteOptions::default()).expect("the box writes");
    let loose = text.replace("LENGTH_MEASURE(1.E-7)", STATED);
    assert!(loose.contains(STATED), "{text}");
    let read = read(loose.as_bytes(), &ReadOptions::default()).expect("the file reads");
    assert_eq!(read.warnings, vec![]);
    let (_, entry) = read.assembly.parts().next().expect("the file has its part");
    let mut part = entry.fork().expect("independent edit").0;
    let (mut ring, _) = golf_ops::cylinder(4., 3.).expect("the cylinder is valid");
    let (bore, _) = golf_ops::cylinder(3.5, 3.).expect("the cylinder is valid");
    golf_ops::boolean(&mut ring, &bore, golf_ops::BooleanOp::Cut).expect("the ring cuts");
    let ring = placed(ring, &golf_spaces::Isometry3::translation(0., 0., 17.));
    golf_ops::boolean(&mut part, &ring, golf_ops::BooleanOp::Fuse).expect("the ring fuses");
    assert!(part.validate().is_empty(), "{:?}", part.validate());
}

#[test]
fn a_nurbs_face_narrower_than_the_uncertainty_is_collapsed_without_reading_its_surface() {
    // A cubic profile 3 long swept STEP_HEIGHT along x, alone in its shell, so nothing is left.
    // Its surface, marked closed across its width, is never read.
    let text = one_face_file(
        "#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=CARTESIAN_POINT('',(0.,1.,0.5));
#3=CARTESIAN_POINT('',(0.,2.,0.5));
#4=CARTESIAN_POINT('',(0.,3.,0.));
#5=CARTESIAN_POINT('',(0.01,0.,0.));
#6=CARTESIAN_POINT('',(0.01,1.,0.5));
#7=CARTESIAN_POINT('',(0.01,2.,0.5));
#8=CARTESIAN_POINT('',(0.01,3.,0.));
#9=B_SPLINE_SURFACE_WITH_KNOTS('',3,1,((#1,#5),(#2,#6),(#3,#7),(#4,#8)),.UNSPECIFIED.,.F.,.F.,
.F.,(4,4),(2,2),(0.,1.),(0.,1.),.UNSPECIFIED.);
#20=VERTEX_POINT('',#1);
#21=VERTEX_POINT('',#4);
#22=VERTEX_POINT('',#8);
#23=VERTEX_POINT('',#5);
#30=B_SPLINE_CURVE_WITH_KNOTS('',3,(#1,#2,#3,#4),.UNSPECIFIED.,.F.,.F.,(4,4),(0.,1.),
.UNSPECIFIED.);
#31=B_SPLINE_CURVE_WITH_KNOTS('',3,(#5,#6,#7,#8),.UNSPECIFIED.,.F.,.F.,(4,4),(0.,1.),
.UNSPECIFIED.);
#32=DIRECTION('',(1.,0.,0.));
#33=VECTOR('',#32,1.);
#34=LINE('',#4,#33);
#35=LINE('',#1,#33);
#40=EDGE_CURVE('',#20,#21,#30,.T.);
#41=EDGE_CURVE('',#21,#22,#34,.T.);
#42=EDGE_CURVE('',#23,#22,#31,.T.);
#43=EDGE_CURVE('',#20,#23,#35,.T.);
#50=ORIENTED_EDGE('',*,*,#40,.T.);
#51=ORIENTED_EDGE('',*,*,#41,.T.);
#52=ORIENTED_EDGE('',*,*,#42,.F.);
#53=ORIENTED_EDGE('',*,*,#43,.F.);
#60=EDGE_LOOP('',(#50,#51,#52,#53));
#61=FACE_OUTER_BOUND('',#60,.T.);
#100=ADVANCED_FACE('',(#61),#9,.T.);",
    );
    let read = read(
        with_uncertainty(&text, STEP_UNCERTAINTY).as_bytes(),
        &ReadOptions::default(),
    )
    .expect("the file reads");
    assert_eq!(collapsed(&read.warnings), [100]);
    assert!(
        (read.report.widest_sliver - STEP_HEIGHT).abs() <= WIDTH_ROUNDING,
        "{}",
        read.report.widest_sliver
    );
    assert_eq!((read.report.faces, read.report.edges), (0, 0));
}

/// The square from (0, 0) to (10, 10), its side along x = 0 cut `short` from (0, 0).
fn square_with_a_short_side(short: f64) -> String {
    one_face_file(&format!(
        "#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=AXIS2_PLACEMENT_3D('',#1,$,$);
#9=PLANE('',#2);
#10=CARTESIAN_POINT('',(0.,0.,0.));
#11=CARTESIAN_POINT('',(10.,0.,0.));
#12=CARTESIAN_POINT('',(10.,10.,0.));
#13=CARTESIAN_POINT('',(0.,10.,0.));
#14=CARTESIAN_POINT('',(0.,{short},0.));
#20=VERTEX_POINT('',#10);
#21=VERTEX_POINT('',#11);
#22=VERTEX_POINT('',#12);
#23=VERTEX_POINT('',#13);
#24=VERTEX_POINT('',#14);
#25=DIRECTION('',(1.,0.,0.));
#26=DIRECTION('',(0.,1.,0.));
#27=VECTOR('',#25,1.);
#28=VECTOR('',#26,1.);
#30=LINE('',#10,#27);
#31=LINE('',#11,#28);
#32=LINE('',#13,#27);
#33=LINE('',#10,#28);
#40=EDGE_CURVE('',#20,#21,#30,.T.);
#41=EDGE_CURVE('',#21,#22,#31,.T.);
#42=EDGE_CURVE('',#23,#22,#32,.T.);
#43=EDGE_CURVE('',#24,#23,#33,.T.);
#44=EDGE_CURVE('',#20,#24,#33,.T.);
#50=ORIENTED_EDGE('',*,*,#40,.T.);
#51=ORIENTED_EDGE('',*,*,#41,.T.);
#52=ORIENTED_EDGE('',*,*,#42,.F.);
#53=ORIENTED_EDGE('',*,*,#43,.F.);
#54=ORIENTED_EDGE('',*,*,#44,.F.);
#60=EDGE_LOOP('',(#50,#51,#52,#53,#54));
#61=FACE_OUTER_BOUND('',#60,.T.);
#100=ADVANCED_FACE('',(#61),#9,.T.);"
    ))
}

/// A part's vertices by their points in the plane z = 0, its edges by the distance between their
/// vertices, each in order, and its faces; each with its tolerance and whether that is a maximum.
type Records = (
    Vec<((f64, f64), f64, bool)>,
    Vec<(f64, f64, bool)>,
    Vec<(f64, bool)>,
);

fn records_by_place(part: &golf_core::part::Part) -> Records {
    let at = |p: &golf_spaces::Point3| (p.x, p.y);
    let mut vertices = part
        .vertices()
        .map(|(_, v)| {
            (
                at(&v.point_local()),
                v.tolerance(),
                v.tolerance_is_maximum(),
            )
        })
        .collect::<Vec<_>>();
    vertices.sort_by(|a, b| a.0.partial_cmp(&b.0).expect("finite points"));
    let mut edges = part
        .edges()
        .map(|(_, rec)| {
            let [a, b] = rec.ends().map(|v| {
                part.vertex(v)
                    .expect("the edge's vertex exists")
                    .point_local()
            });
            (
                (a - b).length(),
                rec.tolerance(),
                rec.tolerance_is_maximum(),
            )
        })
        .collect::<Vec<_>>();
    edges.sort_by(|a, b| a.0.total_cmp(&b.0));
    let faces = part
        .faces()
        .map(|(_, f)| (f.tolerance(), f.tolerance_is_maximum()))
        .collect::<Vec<_>>();
    (vertices, edges, faces)
}

/// A [`square_with_a_short_side`] read at `MAX_TOLERANCE`, with no warnings: its records, and the
/// number of edges the report counts as lowered.
fn read_short_side(short: f64) -> (Records, usize) {
    read_short_side_at(short, golf_step_io::MAX_TOLERANCE)
}

/// A [`square_with_a_short_side`] read with `tolerance` as the default, with no warnings: its
/// records, and the number of edges the report counts as lowered.
fn read_short_side_at(short: f64, tolerance: f64) -> (Records, usize) {
    let options = ReadOptions {
        default_tolerance: Some(tolerance),
        ..Default::default()
    };
    let text = square_with_a_short_side(short);
    let read = read(text.as_bytes(), &options).expect("the file reads");
    assert_eq!(read.warnings, vec![]);
    let (_, entry) = read.assembly.parts().next().expect("the file has its part");
    (records_by_place(entry), read.report.edges_lowered)
}

#[test]
fn a_given_default_tolerance_is_limited_as_a_stated_one_is() {
    // Longer than `MAX_TOLERANCE`, so the edge is short only at a larger tolerance.
    const SHORT: f64 = 1. / 512.;
    let at_most = read_short_side_at(SHORT, golf_step_io::MAX_TOLERANCE);
    assert_eq!(at_most.1, 0);
    assert_eq!(read_short_side_at(SHORT, 1e-2), at_most);
    assert_eq!(
        read_short_side_at(SHORT, 1e-12),
        read_short_side_at(SHORT, golf_core::part::BASE_TOLERANCE)
    );
}

#[test]
fn an_edge_no_longer_than_the_tolerance_is_kept_at_a_tenth_of_it_as_a_maximum() {
    // A power of two, so the distance between the edge's vertices is exact, and short enough that
    // a tenth of it is less than the precise tolerance.
    const SHORT: f64 = 1. / 262_144.;
    const LOWERED: f64 = 0.1 * SHORT;
    const PRECISE: f64 = golf_step_io::PRECISE_TOLERANCE;
    let ((vertices, edges, faces), lowered) = read_short_side(SHORT);
    assert_eq!(lowered, 1);
    assert_eq!(
        vertices,
        [
            ((0., 0.), LOWERED, true),
            ((0., SHORT), LOWERED, true),
            ((0., 10.), PRECISE, false),
            ((10., 0.), PRECISE, false),
            ((10., 10.), PRECISE, false),
        ]
    );
    assert_eq!(
        edges,
        [
            (SHORT, LOWERED, true),
            (10. - SHORT, PRECISE, false),
            (10., PRECISE, false),
            (10., PRECISE, false),
            (10., PRECISE, false),
        ]
    );
    assert_eq!(faces, [(LOWERED, true)]);
}

#[test]
fn a_short_edge_whose_tenth_is_at_least_the_precise_tolerance_is_counted_and_made_at_it() {
    // A power of two, so the distance between the edge's vertices is exact, and long enough that a
    // tenth of it is more than the precise tolerance.
    const SHORT: f64 = 1. / 16_384.;
    const PRECISE: f64 = golf_step_io::PRECISE_TOLERANCE;
    const { assert!(0.1 * SHORT > PRECISE) };
    let ((vertices, edges, faces), lowered) = read_short_side(SHORT);
    assert_eq!(lowered, 1);
    assert_eq!(
        vertices,
        [
            ((0., 0.), PRECISE, false),
            ((0., SHORT), PRECISE, false),
            ((0., 10.), PRECISE, false),
            ((10., 0.), PRECISE, false),
            ((10., 10.), PRECISE, false),
        ]
    );
    assert_eq!(
        edges,
        [
            (SHORT, PRECISE, false),
            (10. - SHORT, PRECISE, false),
            (10., PRECISE, false),
            (10., PRECISE, false),
            (10., PRECISE, false),
        ]
    );
    assert_eq!(faces, [(PRECISE, false)]);
}

#[test]
fn a_short_edge_with_a_corner_is_split_there_at_a_vertex_of_its_tolerance_marked_as_a_maximum() {
    // A power of two, so the distance between the edge's vertices is exact, and short enough that
    // a tenth of it is less than the precise tolerance.
    const SHORT: f64 = 1. / 262_144.;
    const LOWERED: f64 = 0.1 * SHORT;
    // The square from (0, 0) to (10, 10) whose side along y = 0 leaves it at (5, 0) and comes back
    // SHORT further along, by a polyline B-spline out to (5, -5) and back, which is a short edge
    // with a corner.
    let text = one_face_file(&format!(
        "#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=CARTESIAN_POINT('',(5.,0.,0.));
#3=CARTESIAN_POINT('',(5.,-5.,0.));
#4=CARTESIAN_POINT('',({end},0.,0.));
#5=CARTESIAN_POINT('',(10.,0.,0.));
#6=CARTESIAN_POINT('',(10.,10.,0.));
#7=CARTESIAN_POINT('',(0.,10.,0.));
#8=AXIS2_PLACEMENT_3D('',#1,$,$);
#9=PLANE('',#8);
#20=VERTEX_POINT('',#1);
#21=VERTEX_POINT('',#2);
#22=VERTEX_POINT('',#4);
#23=VERTEX_POINT('',#5);
#24=VERTEX_POINT('',#6);
#25=VERTEX_POINT('',#7);
#26=DIRECTION('',(1.,0.,0.));
#27=DIRECTION('',(0.,1.,0.));
#28=VECTOR('',#26,1.);
#29=VECTOR('',#27,1.);
#30=LINE('',#1,#28);
#31=B_SPLINE_CURVE_WITH_KNOTS('',1,(#2,#3,#4),.UNSPECIFIED.,.F.,.F.,(2,1,2),(0.,1.,2.),
.UNSPECIFIED.);
#32=LINE('',#5,#29);
#33=LINE('',#7,#28);
#34=LINE('',#1,#29);
#40=EDGE_CURVE('',#20,#21,#30,.T.);
#41=EDGE_CURVE('',#21,#22,#31,.T.);
#42=EDGE_CURVE('',#22,#23,#30,.T.);
#43=EDGE_CURVE('',#23,#24,#32,.T.);
#44=EDGE_CURVE('',#25,#24,#33,.T.);
#45=EDGE_CURVE('',#20,#25,#34,.T.);
#50=ORIENTED_EDGE('',*,*,#40,.T.);
#51=ORIENTED_EDGE('',*,*,#41,.T.);
#52=ORIENTED_EDGE('',*,*,#42,.T.);
#53=ORIENTED_EDGE('',*,*,#43,.T.);
#54=ORIENTED_EDGE('',*,*,#44,.F.);
#55=ORIENTED_EDGE('',*,*,#45,.F.);
#60=EDGE_LOOP('',(#50,#51,#52,#53,#54,#55));
#61=FACE_OUTER_BOUND('',#60,.T.);
#100=ADVANCED_FACE('',(#61),#9,.T.);",
        end = 5. + SHORT
    ));
    let options = ReadOptions {
        default_tolerance: Some(golf_step_io::MAX_TOLERANCE),
        ..Default::default()
    };
    let read = read(text.as_bytes(), &options).expect("the file reads");
    assert_eq!(read.warnings, vec![]);
    let (_, entry) = read.assembly.parts().next().expect("the file has its part");
    let (vertices, edges, _) = records_by_place(entry);
    let corner = vertices
        .iter()
        .filter(|(at, ..)| *at == (5., -5.))
        .map(|&(_, tolerance, maximum)| (tolerance, maximum))
        .collect::<Vec<_>>();
    assert_eq!(corner, [(LOWERED, true)]);
    // The edge's two pieces, out and back, are the only edges below the precise tolerance, and
    // the only maxima.
    let lowered = edges
        .iter()
        .filter(|&&(_, tolerance, _)| tolerance < golf_step_io::PRECISE_TOLERANCE)
        .map(|&(_, _, maximum)| maximum)
        .collect::<Vec<_>>();
    assert_eq!(lowered, [true, true], "{edges:?}");
    assert_eq!(edges.iter().filter(|&&(.., maximum)| maximum).count(), 2);
}

#[test]
#[ignore = "records are made at PRECISE_TOLERANCE, so VERTEX_POINTs further apart than that are \
            two vertices, the loop does not join, and its face is left out"]
fn vertex_points_within_the_uncertainty_where_a_loop_goes_from_one_edge_to_the_next_are_one() {
    /// How far apart the two `VERTEX_POINT`s are: a tenth of the file's uncertainty.
    const APART: f64 = 1e-5;
    // The square, its side at x = 10 starting at a VERTEX_POINT of its own APART along it from the
    // one the side along y = 0 ends at. The file's uncertainty is ten times that.
    let text = square_face(
        &format!(
            "#9=PLANE('',#8);
#8=AXIS2_PLACEMENT_3D('',#10,$,$);
#14=CARTESIAN_POINT('',(10.,{APART},0.));
#28=VERTEX_POINT('',#14);"
        ),
        "LINE('',#11,#27)",
    )
    .replace(
        "#41=EDGE_CURVE('',#21,#22,#31,.T.);",
        "#41=EDGE_CURVE('',#28,#22,#31,.T.);",
    );
    let text = with_uncertainty(&text, 10. * APART);
    let read = read(text.as_bytes(), &ReadOptions::default()).expect("the file reads");
    assert_eq!(read.warnings, vec![]);
    let (_, entry) = read.assembly.parts().next().expect("the file has its part");
    assert_eq!(part_counts(entry), (4, 4, 1));
}

/// How high the step between the two planes of [`step_file`] is.
const STEP_HEIGHT: f64 = 0.01;
/// How far a width measured between two curves may be from its closed form by rounding.
const WIDTH_ROUNDING: f64 = 1e-15;

/// The instances of the faces collapsed, from their warnings; any other warning fails.
fn collapsed(warnings: &[ReadWarning]) -> Vec<u64> {
    warnings
        .iter()
        .map(|w| match (w.id, &w.problem) {
            (Some(id), Problem::Sliver(_)) => id.0,
            _ => panic!("not a collapse: {w:?}"),
        })
        .collect()
}
/// The uncertainty [`step_file`] gives, more than [`STEP_HEIGHT`].
const STEP_UNCERTAINTY: f64 = 0.02;

/// An open shell of two 10 by 10 squares, `#100` at z = 0 from x = 0 to 10 and `#102` at z =
/// `height` from x = 10 to 20, joined by `#101`, a wall at x = 10 whose top edge `#46` is `top`,
/// from `(10, 0, height)` to `(10, 10, height)`. The upper square's surface is the plane z =
/// `plane`, which is its own height in a file that is right.
fn step_file(top: &str, height: f64, plane: f64) -> String {
    format!(
        "ISO-10303-21;
HEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');
FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;
DATA;
#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=CARTESIAN_POINT('',(10.,0.,0.));
#3=CARTESIAN_POINT('',(10.,0.,{plane}));
#4=DIRECTION('',(0.,0.,1.));
#5=DIRECTION('',(-1.,0.,0.));
#6=DIRECTION('',(0.,1.,0.));
#7=AXIS2_PLACEMENT_3D('',#1,#4,$);
#8=AXIS2_PLACEMENT_3D('',#2,#5,#6);
#9=AXIS2_PLACEMENT_3D('',#3,#4,$);
#10=PLANE('',#7);
#11=PLANE('',#8);
#12=PLANE('',#9);
#20=CARTESIAN_POINT('',(0.,0.,0.));
#21=CARTESIAN_POINT('',(10.,0.,0.));
#22=CARTESIAN_POINT('',(10.,10.,0.));
#23=CARTESIAN_POINT('',(0.,10.,0.));
#24=CARTESIAN_POINT('',(10.,0.,{height}));
#25=CARTESIAN_POINT('',(20.,0.,{height}));
#26=CARTESIAN_POINT('',(20.,10.,{height}));
#27=CARTESIAN_POINT('',(10.,10.,{height}));
#30=VERTEX_POINT('',#20);
#31=VERTEX_POINT('',#21);
#32=VERTEX_POINT('',#22);
#33=VERTEX_POINT('',#23);
#34=VERTEX_POINT('',#24);
#35=VERTEX_POINT('',#25);
#36=VERTEX_POINT('',#26);
#37=VERTEX_POINT('',#27);
#38=VECTOR('',#5,1.);
#39=VECTOR('',#6,1.);
#40=VECTOR('',#4,1.);
#41=LINE('',#20,#38);
#42=LINE('',#21,#39);
#43=LINE('',#23,#38);
#44=LINE('',#20,#39);
#45=LINE('',#22,#40);
#46={top};
#47=LINE('',#21,#40);
#48=LINE('',#24,#38);
#49=LINE('',#25,#39);
#50=LINE('',#27,#38);
#60=EDGE_CURVE('',#30,#31,#41,.F.);
#61=EDGE_CURVE('',#31,#32,#42,.T.);
#62=EDGE_CURVE('',#33,#32,#43,.F.);
#63=EDGE_CURVE('',#30,#33,#44,.T.);
#64=EDGE_CURVE('',#32,#37,#45,.T.);
#65=EDGE_CURVE('',#34,#37,#46,.T.);
#66=EDGE_CURVE('',#31,#34,#47,.T.);
#67=EDGE_CURVE('',#34,#35,#48,.F.);
#68=EDGE_CURVE('',#35,#36,#49,.T.);
#69=EDGE_CURVE('',#37,#36,#50,.F.);
#70=ORIENTED_EDGE('',*,*,#60,.T.);
#71=ORIENTED_EDGE('',*,*,#61,.T.);
#72=ORIENTED_EDGE('',*,*,#62,.F.);
#73=ORIENTED_EDGE('',*,*,#63,.F.);
#74=ORIENTED_EDGE('',*,*,#61,.F.);
#75=ORIENTED_EDGE('',*,*,#66,.T.);
#76=ORIENTED_EDGE('',*,*,#65,.T.);
#77=ORIENTED_EDGE('',*,*,#64,.F.);
#78=ORIENTED_EDGE('',*,*,#67,.T.);
#79=ORIENTED_EDGE('',*,*,#68,.T.);
#80=ORIENTED_EDGE('',*,*,#69,.F.);
#81=ORIENTED_EDGE('',*,*,#65,.F.);
#90=EDGE_LOOP('',(#70,#71,#72,#73));
#91=EDGE_LOOP('',(#74,#75,#76,#77));
#92=EDGE_LOOP('',(#78,#79,#80,#81));
#93=FACE_OUTER_BOUND('',#90,.T.);
#94=FACE_OUTER_BOUND('',#91,.T.);
#95=FACE_OUTER_BOUND('',#92,.T.);
#100=ADVANCED_FACE('',(#93),#10,.T.);
#101=ADVANCED_FACE('',(#94),#11,.T.);
#102=ADVANCED_FACE('',(#95),#12,.T.);
#110=OPEN_SHELL('',(#100,#101,#102));
#111=SHELL_BASED_SURFACE_MODEL('',(#110));
#112=CARTESIAN_POINT('',(0.,0.,0.));
#113=AXIS2_PLACEMENT_3D('',#112,$,$);
#114=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));
#115=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE({STEP_UNCERTAINTY}),#114,\
'distance_accuracy_value','');
#116=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#115))
GLOBAL_UNIT_ASSIGNED_CONTEXT((#114))REPRESENTATION_CONTEXT('',''));
#117=MANIFOLD_SURFACE_SHAPE_REPRESENTATION('',(#113,#111),#116);
ENDSEC;
END-ISO-10303-21;"
    )
}

#[test]
fn a_face_no_wider_than_the_uncertainty_is_collapsed_to_one_of_its_sides() {
    let text = step_file("LINE('',#24,#39)", STEP_HEIGHT, STEP_HEIGHT);
    let read = read(text.as_bytes(), &ReadOptions::default()).expect("the file reads");
    assert_eq!(collapsed(&read.warnings), [101]);
    assert!(
        (read.report.widest_sliver - STEP_HEIGHT).abs() <= WIDTH_ROUNDING,
        "{}",
        read.report.widest_sliver
    );
    assert_eq!((read.report.slivers_collapsed, read.report.faces), (1, 2));
    let (_, entry) = read.assembly.parts().next().expect("the file has its part");
    let part = &entry;
    // The two squares share the wall's lower side, which covers its upper side; the shell's other
    // edges are its open boundary.
    let shared = part
        .edges()
        .filter(|&(e, _)| {
            part.edge_faces(e)
                .expect("the edge belongs to the part")
                .len()
                == 2
        })
        .map(|(_, rec)| (rec.tolerance(), rec.tolerance_is_maximum()))
        .collect::<Vec<_>>();
    let [(tolerance, maximum)] = shared[..] else {
        panic!("{} shared edges, not one", shared.len());
    };
    assert!(
        (tolerance - STEP_HEIGHT).abs() <= WIDTH_ROUNDING,
        "{tolerance}"
    );
    assert!(maximum);
    assert_eq!((part.edges().count(), part.vertices().count()), (7, 6));
    // The kept side and the two vertices the wall's ends merged take measured distances, as
    // maxima; nothing else is marked.
    let marked = (
        part.edges()
            .filter(|(_, e)| e.tolerance_is_maximum())
            .count(),
        part.vertices()
            .filter(|(_, v)| v.tolerance_is_maximum())
            .count(),
        part.faces()
            .filter(|(_, f)| f.tolerance_is_maximum())
            .count(),
    );
    assert_eq!(marked, (1, 2, 0));
}

#[test]
fn a_vertex_a_short_edge_lowers_and_a_collapsed_strip_widens_covers_the_strip_as_a_maximum() {
    // A power of two, so the edge's length is exact, and short enough that a tenth of it is less
    // than the precise tolerance.
    const SHORT: f64 = 1. / 262_144.;
    const LOWERED: f64 = 0.1 * SHORT;
    // [`step_file`] with the lower square's side along y = 0 ending SHORT before the wall's corner
    // `#31`, at `#131`, and a short edge `#132` from there to the corner. Collapsing the wall
    // merges its upper corner, STEP_HEIGHT above, into `#31`.
    let text = step_file("LINE('',#24,#39)", STEP_HEIGHT, STEP_HEIGHT)
        .replace("#60=EDGE_CURVE('',#30,#31,", "#60=EDGE_CURVE('',#30,#131,")
        .replace("(#70,#71,#72,#73)", "(#70,#133,#71,#72,#73)")
        .replace(
            "ENDSEC;\nEND-ISO",
            &format!(
                "#130=CARTESIAN_POINT('',({},0.,0.));
#131=VERTEX_POINT('',#130);
#132=EDGE_CURVE('',#131,#31,#41,.F.);
#133=ORIENTED_EDGE('',*,*,#132,.T.);
ENDSEC;\nEND-ISO",
                10. - SHORT
            ),
        );
    let read = read(text.as_bytes(), &ReadOptions::default()).expect("the file reads");
    assert_eq!(collapsed(&read.warnings), [101]);
    assert_eq!(read.report.edges_lowered, 1);
    let (_, entry) = read.assembly.parts().next().expect("the file has its part");
    let part = &entry;
    let mut along = part
        .vertices()
        .map(|(_, v)| (v.point_local(), v.tolerance(), v.tolerance_is_maximum()))
        .filter(|(p, ..)| p.y == 0. && p.z == 0.)
        .map(|(p, tolerance, maximum)| (p.x, tolerance, maximum))
        .collect::<Vec<_>>();
    along.sort_by(|a, b| a.0.total_cmp(&b.0));
    let [start, end, (corner, tolerance, maximum)] = along[..] else {
        panic!("{along:?}: not three vertices along y = 0");
    };
    assert_eq!(
        [start, end],
        [
            (0., golf_step_io::PRECISE_TOLERANCE, false),
            (10. - SHORT, LOWERED, true)
        ]
    );
    // The corner's own tolerance is LOWERED, raised to cover the upper corner merged into it.
    assert_eq!((corner, maximum), (10., true));
    assert!(
        (tolerance - STEP_HEIGHT).abs() <= WIDTH_ROUNDING,
        "{tolerance}"
    );
    let short = part
        .edges()
        .map(|(_, rec)| {
            let [a, b] = rec.ends().map(|v| {
                part.vertex(v)
                    .expect("the edge's vertex exists")
                    .point_local()
            });
            (
                (a - b).length(),
                rec.tolerance(),
                rec.tolerance_is_maximum(),
            )
        })
        .filter(|(length, ..)| *length < STEP_HEIGHT)
        .collect::<Vec<_>>();
    assert_eq!(short, [(SHORT, LOWERED, true)]);
}

#[test]
fn strips_whose_sides_would_merge_further_apart_than_the_uncertainty_are_kept() {
    // [`step_file`]'s wall 0.015 high, and a second wall `#103` on it up to 0.03, where the upper
    // square is: each strip is narrower than the uncertainty, but collapsing both would merge
    // sides 0.03 apart.
    let h = 0.015;
    let upper = 2. * h;
    let text = step_file("LINE('',#24,#39)", h, upper)
        .replace(&format!("(20.,0.,{h})"), &format!("(20.,0.,{upper})"))
        .replace(&format!("(20.,10.,{h})"), &format!("(20.,10.,{upper})"))
        .replace("#48=LINE('',#24,#38)", "#48=LINE('',#128,#38)")
        .replace("#50=LINE('',#27,#38)", "#50=LINE('',#129,#38)")
        .replace("#67=EDGE_CURVE('',#34,#35,", "#67=EDGE_CURVE('',#140,#35,")
        .replace("#69=EDGE_CURVE('',#37,#36,", "#69=EDGE_CURVE('',#141,#36,")
        .replace("(#78,#79,#80,#81)", "(#78,#79,#80,#164)")
        .replace("(#100,#101,#102)", "(#100,#101,#102,#103)")
        .replace(
            "ENDSEC;\nEND-ISO",
            &format!(
                "#128=CARTESIAN_POINT('',(10.,0.,{upper}));
#129=CARTESIAN_POINT('',(10.,10.,{upper}));
#140=VERTEX_POINT('',#128);
#141=VERTEX_POINT('',#129);
#142=LINE('',#128,#39);
#150=EDGE_CURVE('',#34,#140,#47,.T.);
#151=EDGE_CURVE('',#140,#141,#142,.T.);
#152=EDGE_CURVE('',#37,#141,#45,.T.);
#160=ORIENTED_EDGE('',*,*,#150,.T.);
#161=ORIENTED_EDGE('',*,*,#151,.T.);
#162=ORIENTED_EDGE('',*,*,#152,.F.);
#164=ORIENTED_EDGE('',*,*,#151,.F.);
#96=EDGE_LOOP('',(#160,#161,#162,#81));
#97=FACE_OUTER_BOUND('',#96,.T.);
#103=ADVANCED_FACE('',(#97),#11,.T.);
ENDSEC;\nEND-ISO"
            ),
        );
    let read = read(text.as_bytes(), &ReadOptions::default()).expect("the file reads");
    let kept = read
        .warnings
        .iter()
        .filter_map(|w| match (w.id, &w.problem) {
            (Some(id), Problem::SliverKept(_)) => Some(id.0),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(kept, [101, 103]);
    assert_eq!(
        (read.report.slivers_collapsed, read.report.slivers_kept),
        (0, 2)
    );
}

#[test]
fn a_side_merged_through_two_strips_is_covered_by_the_kept_edges_tolerance() {
    // A second strip `#103` on the upper plane, from the wall's top to x = 10 + STEP_HEIGHT: its
    // far side ends up STEP_HEIGHT across and STEP_HEIGHT up from the wall's lower side.
    let h = STEP_HEIGHT;
    let far = 10. + h;
    let text = step_file("LINE('',#24,#39)", h, h)
        .replace("#67=EDGE_CURVE('',#34,#35,", "#67=EDGE_CURVE('',#140,#35,")
        .replace("#69=EDGE_CURVE('',#37,#36,", "#69=EDGE_CURVE('',#141,#36,")
        .replace("(#78,#79,#80,#81)", "(#78,#79,#80,#164)")
        .replace("(#100,#101,#102)", "(#100,#101,#102,#103)")
        .replace(
            "ENDSEC;\nEND-ISO",
            &format!(
                "#128=CARTESIAN_POINT('',({far},0.,{h}));
#129=CARTESIAN_POINT('',({far},10.,{h}));
#140=VERTEX_POINT('',#128);
#141=VERTEX_POINT('',#129);
#142=LINE('',#128,#39);
#150=EDGE_CURVE('',#34,#140,#48,.F.);
#151=EDGE_CURVE('',#140,#141,#142,.T.);
#152=EDGE_CURVE('',#37,#141,#50,.F.);
#160=ORIENTED_EDGE('',*,*,#150,.T.);
#161=ORIENTED_EDGE('',*,*,#151,.T.);
#162=ORIENTED_EDGE('',*,*,#152,.F.);
#164=ORIENTED_EDGE('',*,*,#151,.F.);
#96=EDGE_LOOP('',(#160,#161,#162,#81));
#97=FACE_OUTER_BOUND('',#96,.T.);
#103=ADVANCED_FACE('',(#97),#12,.T.);
ENDSEC;\nEND-ISO"
            ),
        );
    let read = read(text.as_bytes(), &ReadOptions::default()).expect("the file reads");
    assert_eq!(collapsed(&read.warnings), [101, 103]);
    let (_, entry) = read.assembly.parts().next().expect("the file has its part");
    let part = &entry;
    let shared = part
        .edges()
        .filter(|&(e, _)| {
            part.edge_faces(e)
                .expect("the edge belongs to the part")
                .len()
                == 2
        })
        .map(|(_, rec)| rec.tolerance())
        .collect::<Vec<_>>();
    let [tolerance] = shared[..] else {
        panic!("{} shared edges, not one", shared.len());
    };
    assert!(
        (tolerance - STEP_HEIGHT * core::f64::consts::SQRT_2).abs() <= WIDTH_ROUNDING,
        "{tolerance}"
    );
}

/// [`step_file`] with its wall cut across at y = 5 and y = 5 + `gap` into three faces on the plane
/// x = 10: `#101` and `#103`, strips, and between them `#102`, no longer than the uncertainty
/// either way. The squares are `#100` and `#104`.
fn cut_wall_file(gap: f64) -> String {
    let h = STEP_HEIGHT;
    let y = 5. + gap;
    format!(
        "ISO-10303-21;
HEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');
FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;
DATA;
#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=CARTESIAN_POINT('',(10.,0.,0.));
#3=CARTESIAN_POINT('',(10.,0.,{h}));
#4=DIRECTION('',(0.,0.,1.));
#5=DIRECTION('',(-1.,0.,0.));
#6=DIRECTION('',(0.,1.,0.));
#7=AXIS2_PLACEMENT_3D('',#1,#4,$);
#8=AXIS2_PLACEMENT_3D('',#2,#5,#6);
#9=AXIS2_PLACEMENT_3D('',#3,#4,$);
#10=PLANE('',#7);
#11=PLANE('',#8);
#12=PLANE('',#9);
#13=DIRECTION('',(1.,0.,0.));
#14=VECTOR('',#13,1.);
#15=VECTOR('',#6,1.);
#16=VECTOR('',#4,1.);
#20=CARTESIAN_POINT('',(0.,0.,0.));
#21=CARTESIAN_POINT('',(10.,0.,0.));
#22=CARTESIAN_POINT('',(10.,10.,0.));
#23=CARTESIAN_POINT('',(0.,10.,0.));
#24=CARTESIAN_POINT('',(10.,0.,{h}));
#25=CARTESIAN_POINT('',(20.,0.,{h}));
#26=CARTESIAN_POINT('',(20.,10.,{h}));
#27=CARTESIAN_POINT('',(10.,10.,{h}));
#28=CARTESIAN_POINT('',(10.,5.,0.));
#29=CARTESIAN_POINT('',(10.,{y},0.));
#30=CARTESIAN_POINT('',(10.,5.,{h}));
#31=CARTESIAN_POINT('',(10.,{y},{h}));
#40=VERTEX_POINT('',#20);
#41=VERTEX_POINT('',#21);
#42=VERTEX_POINT('',#22);
#43=VERTEX_POINT('',#23);
#44=VERTEX_POINT('',#24);
#45=VERTEX_POINT('',#25);
#46=VERTEX_POINT('',#26);
#47=VERTEX_POINT('',#27);
#48=VERTEX_POINT('',#28);
#49=VERTEX_POINT('',#29);
#50=VERTEX_POINT('',#30);
#51=VERTEX_POINT('',#31);
#52=LINE('',#20,#14);
#53=LINE('',#23,#14);
#54=LINE('',#20,#15);
#55=LINE('',#21,#15);
#56=LINE('',#24,#15);
#57=LINE('',#24,#14);
#58=LINE('',#25,#15);
#59=LINE('',#27,#14);
#60=LINE('',#21,#16);
#61=LINE('',#28,#16);
#62=LINE('',#29,#16);
#63=LINE('',#22,#16);
#200=EDGE_CURVE('',#40,#41,#52,.T.);
#201=EDGE_CURVE('',#43,#42,#53,.T.);
#202=EDGE_CURVE('',#40,#43,#54,.T.);
#203=EDGE_CURVE('',#41,#48,#55,.T.);
#204=EDGE_CURVE('',#48,#49,#55,.T.);
#205=EDGE_CURVE('',#49,#42,#55,.T.);
#206=EDGE_CURVE('',#44,#50,#56,.T.);
#207=EDGE_CURVE('',#50,#51,#56,.T.);
#208=EDGE_CURVE('',#51,#47,#56,.T.);
#209=EDGE_CURVE('',#44,#45,#57,.T.);
#210=EDGE_CURVE('',#45,#46,#58,.T.);
#211=EDGE_CURVE('',#47,#46,#59,.T.);
#212=EDGE_CURVE('',#41,#44,#60,.T.);
#213=EDGE_CURVE('',#48,#50,#61,.T.);
#214=EDGE_CURVE('',#49,#51,#62,.T.);
#215=EDGE_CURVE('',#42,#47,#63,.T.);
#300=ORIENTED_EDGE('',*,*,#200,.T.);
#301=ORIENTED_EDGE('',*,*,#203,.T.);
#302=ORIENTED_EDGE('',*,*,#204,.T.);
#303=ORIENTED_EDGE('',*,*,#205,.T.);
#304=ORIENTED_EDGE('',*,*,#201,.F.);
#305=ORIENTED_EDGE('',*,*,#202,.F.);
#310=ORIENTED_EDGE('',*,*,#203,.F.);
#311=ORIENTED_EDGE('',*,*,#212,.T.);
#312=ORIENTED_EDGE('',*,*,#206,.T.);
#313=ORIENTED_EDGE('',*,*,#213,.F.);
#320=ORIENTED_EDGE('',*,*,#204,.F.);
#321=ORIENTED_EDGE('',*,*,#213,.T.);
#322=ORIENTED_EDGE('',*,*,#207,.T.);
#323=ORIENTED_EDGE('',*,*,#214,.F.);
#330=ORIENTED_EDGE('',*,*,#205,.F.);
#331=ORIENTED_EDGE('',*,*,#214,.T.);
#332=ORIENTED_EDGE('',*,*,#208,.T.);
#333=ORIENTED_EDGE('',*,*,#215,.F.);
#340=ORIENTED_EDGE('',*,*,#209,.T.);
#341=ORIENTED_EDGE('',*,*,#210,.T.);
#342=ORIENTED_EDGE('',*,*,#211,.F.);
#343=ORIENTED_EDGE('',*,*,#208,.F.);
#344=ORIENTED_EDGE('',*,*,#207,.F.);
#345=ORIENTED_EDGE('',*,*,#206,.F.);
#400=EDGE_LOOP('',(#300,#301,#302,#303,#304,#305));
#401=EDGE_LOOP('',(#310,#311,#312,#313));
#402=EDGE_LOOP('',(#320,#321,#322,#323));
#403=EDGE_LOOP('',(#330,#331,#332,#333));
#404=EDGE_LOOP('',(#340,#341,#342,#343,#344,#345));
#410=FACE_OUTER_BOUND('',#400,.T.);
#411=FACE_OUTER_BOUND('',#401,.T.);
#412=FACE_OUTER_BOUND('',#402,.T.);
#413=FACE_OUTER_BOUND('',#403,.T.);
#414=FACE_OUTER_BOUND('',#404,.T.);
#100=ADVANCED_FACE('',(#410),#10,.T.);
#101=ADVANCED_FACE('',(#411),#11,.T.);
#102=ADVANCED_FACE('',(#412),#11,.T.);
#103=ADVANCED_FACE('',(#413),#11,.T.);
#104=ADVANCED_FACE('',(#414),#12,.T.);
#110=OPEN_SHELL('',(#100,#101,#102,#103,#104));
#111=SHELL_BASED_SURFACE_MODEL('',(#110));
#112=CARTESIAN_POINT('',(0.,0.,0.));
#113=AXIS2_PLACEMENT_3D('',#112,$,$);
#114=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));
#115=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE({STEP_UNCERTAINTY}),#114,\
'distance_accuracy_value','');
#116=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#115))
GLOBAL_UNIT_ASSIGNED_CONTEXT((#114))REPRESENTATION_CONTEXT('',''));
#117=MANIFOLD_SURFACE_SHAPE_REPRESENTATION('',(#113,#111),#116);
ENDSEC;
END-ISO-10303-21;"
    )
}

#[test]
fn a_face_left_with_no_width_by_the_strips_beside_it_is_collapsed_too() {
    // Longer than the wall is high, and no longer than the uncertainty: `#102` has no long side, so
    // it is not a strip, but once `#101` and `#103` are collapsed it is two edges between the same
    // two vertices, STEP_HEIGHT apart.
    let text = cut_wall_file(0.012);
    let read = read(text.as_bytes(), &ReadOptions::default()).expect("the file reads");
    assert_eq!(collapsed(&read.warnings), [101, 102, 103]);
    assert_eq!(read.report.faces, 2);
    let (_, entry) = read.assembly.parts().next().expect("the file has its part");
    let part = &entry;
    // Only the shell's open boundary is unpaired.
    let issues = part.validate();
    assert!(
        issues.iter().all(|i| matches!(i, Issue::Unpaired { .. })),
        "{issues:?}"
    );
    // The squares share the wall's three lower sides; nothing else is shared.
    let shared = part
        .edges()
        .filter(|&(e, _)| {
            part.edge_faces(e)
                .expect("the edge belongs to the part")
                .len()
                == 2
        })
        .count();
    assert_eq!(shared, 3);
    assert_eq!((part.edges().count(), part.vertices().count()), (9, 8));
}

#[test]
fn a_face_left_with_no_width_that_would_bound_three_faces_keeps_the_strips_beside_it() {
    // A face `#520` on the wall's plane above `#102`, from its top `#207` up to a side at z = 5
    // from y = -10 to 20, gives `#207` three faces, so `#102` can't be collapsed.
    let text = cut_wall_file(0.012).replace(
        "(#100,#101,#102,#103,#104)",
        "(#100,#101,#102,#103,#104,#520)",
    );
    let text = text.replace(
        "ENDSEC;\nEND-ISO",
        "#500=CARTESIAN_POINT('',(10.,-10.,5.));
#501=CARTESIAN_POINT('',(10.,20.,5.));
#502=VERTEX_POINT('',#500);
#503=VERTEX_POINT('',#501);
#504=DIRECTION('',(0.,-15.,4.99));
#505=DIRECTION('',(0.,14.988,4.99));
#508=LINE('',#500,#15);
#509=EDGE_CURVE('',#50,#502,#511,.T.);
#510=EDGE_CURVE('',#51,#503,#512,.T.);
#511=LINE('',#30,#513);
#512=LINE('',#31,#514);
#513=VECTOR('',#504,1.);
#514=VECTOR('',#505,1.);
#515=EDGE_CURVE('',#502,#503,#508,.T.);
#516=ORIENTED_EDGE('',*,*,#207,.F.);
#517=ORIENTED_EDGE('',*,*,#509,.T.);
#518=ORIENTED_EDGE('',*,*,#515,.T.);
#519=ORIENTED_EDGE('',*,*,#510,.F.);
#521=EDGE_LOOP('',(#516,#517,#518,#519));
#522=FACE_OUTER_BOUND('',#521,.T.);
#520=ADVANCED_FACE('',(#522),#11,.T.);
ENDSEC;\nEND-ISO",
    );
    let read = read(text.as_bytes(), &ReadOptions::default()).expect("the file reads");
    let kept = read
        .warnings
        .iter()
        .filter_map(|w| match (w.id, &w.problem) {
            (Some(id), Problem::SliverKept(_)) => Some(id.0),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(kept, [101, 103]);
    assert_eq!(
        (
            read.report.slivers_collapsed,
            read.report.slivers_kept,
            read.report.faces
        ),
        (0, 2, 6)
    );
}

#[test]
fn a_strips_short_edges_are_counted_as_the_strip_not_as_lowered_edges() {
    // Narrower than MAX_TOLERANCE, so its ends are also edges short enough to lower.
    const HEIGHT: f64 = 0.0005;
    for (plane, collapsed, kept) in [(HEIGHT, 1, 0), (HEIGHT + 0.05, 0, 1)] {
        let text = step_file("LINE('',#24,#39)", HEIGHT, plane);
        let read = read(text.as_bytes(), &ReadOptions::default()).expect("the file reads");
        assert_eq!(
            (
                read.report.slivers_collapsed,
                read.report.slivers_kept,
                read.report.edges_lowered
            ),
            (collapsed, kept, 0)
        );
    }
}

#[test]
fn a_face_whose_sides_part_by_more_than_the_uncertainty_is_kept() {
    // The wall's top is an arc in the plane x = 10 rising 0.05 above STEP_HEIGHT halfway along.
    const SAGITTA: f64 = 0.05;
    let radius = (25. + SAGITTA * SAGITTA) / (2. * SAGITTA);
    let centre_z = STEP_HEIGHT + SAGITTA - radius;
    let text = step_file(
        &format!(
            "CIRCLE('',#120,{radius});
#118=CARTESIAN_POINT('',(10.,5.,{centre_z}));
#119=DIRECTION('',(1.,0.,0.));
#120=AXIS2_PLACEMENT_3D('',#118,#119,#6)"
        ),
        STEP_HEIGHT,
        STEP_HEIGHT,
    );
    let read = read(text.as_bytes(), &ReadOptions::default()).expect("the file reads");
    assert_eq!((read.report.slivers_collapsed, read.report.faces), (0, 3));
}

#[test]
fn a_face_whose_sides_part_by_more_than_the_uncertainty_over_a_short_stretch_is_kept() {
    // The wall's top is a polyline in the plane x = 10 with a spike rising SPIKE above
    // STEP_HEIGHT at y = 10 * 11 / 32, 0.15 wide on either side, between points at 1/16 steps
    // along the top.
    const SPIKE: f64 = 0.03;
    let h = STEP_HEIGHT;
    let (middle, half) = (10. * 11. / 32., 0.15);
    let (before, after) = (middle - half, middle + half);
    let peak = h + SPIKE;
    let text = step_file(
        &format!(
            "B_SPLINE_CURVE_WITH_KNOTS('',1,(#24,#118,#119,#120,#27),.POLYLINE_FORM.,.F.,.F.,\
(2,1,1,1,2),(0.,{before},{middle},{after},10.),.UNSPECIFIED.);
#118=CARTESIAN_POINT('',(10.,{before},{h}));
#119=CARTESIAN_POINT('',(10.,{middle},{peak}));
#120=CARTESIAN_POINT('',(10.,{after},{h}))"
        ),
        h,
        h,
    );
    let read = read(text.as_bytes(), &ReadOptions::default()).expect("the file reads");
    assert_eq!((read.report.slivers_collapsed, read.report.faces), (0, 3));
}

/// A record's tolerance, and whether it is a maximum.
type Marked = (f64, bool);

/// A [`step_file`] whose wall, `height` high, is kept: the tolerances of its vertices at x = 10 and
/// of the others, each with whether it is a maximum, and the smallest of its faces'.
fn kept_wall(height: f64) -> (Vec<Marked>, Vec<Marked>, f64) {
    // The upper square's plane is 0.05 above its edges, so the wall's lower side, which would take
    // the place of its upper side there, is further than the uncertainty from that face.
    let text = step_file("LINE('',#24,#39)", height, height + 0.05);
    let read = read(text.as_bytes(), &ReadOptions::default()).expect("the file reads");
    let kept = read
        .warnings
        .iter()
        .filter_map(|w| match (w.id, &w.problem) {
            (Some(id), Problem::SliverKept(_)) => Some(id.0),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(kept, [101]);
    assert_eq!(
        (
            read.report.slivers_collapsed,
            read.report.slivers_kept,
            read.report.faces
        ),
        (0, 1, 3)
    );
    let (_, entry) = read.assembly.parts().next().expect("the file has its part");
    let (wall, far) = entry
        .vertices()
        .map(|(_, v)| {
            (
                v.point_local().x == 10.,
                (v.tolerance(), v.tolerance_is_maximum()),
            )
        })
        .partition::<Vec<_>, _>(|&(wall, _)| wall);
    let tolerances = |vertices: Vec<(bool, (f64, bool))>| {
        vertices.into_iter().map(|(_, v)| v).collect::<Vec<_>>()
    };
    let narrowest = entry
        .faces()
        .map(|(_, f)| f.tolerance())
        .fold(f64::INFINITY, f64::min);
    (tolerances(wall), tolerances(far), narrowest)
}

#[test]
fn a_narrow_face_that_would_not_join_the_faces_beside_it_is_kept_at_a_tenth_of_its_width() {
    // Narrow enough that a tenth of it is less than the precise tolerance the other records are
    // made at.
    const HEIGHT: f64 = 5e-6;
    const LOWERED: f64 = HEIGHT / 10.;
    let (wall, far, narrowest) = kept_wall(HEIGHT);
    // The wall's four vertices are read at a tenth of its width, marked as maxima, and stay apart;
    // the others at the precise tolerance.
    assert_eq!(far, [(golf_step_io::PRECISE_TOLERANCE, false); 4]);
    assert_eq!(wall.len(), 4);
    for &(tolerance, maximum) in &wall {
        assert!(
            (tolerance - LOWERED).abs() <= WIDTH_ROUNDING && maximum,
            "{wall:?}"
        );
    }
    assert!((narrowest - LOWERED).abs() <= WIDTH_ROUNDING, "{narrowest}");
}

#[test]
fn a_kept_narrow_face_whose_tenth_is_at_least_the_precise_tolerance_is_made_at_it() {
    const HEIGHT: f64 = 1e-4;
    const PRECISE: f64 = golf_step_io::PRECISE_TOLERANCE;
    const { assert!(HEIGHT / 10. > PRECISE) };
    let (wall, far, narrowest) = kept_wall(HEIGHT);
    assert_eq!(far, [(PRECISE, false); 4]);
    assert_eq!(wall, [(PRECISE, false); 4]);
    assert_eq!(narrowest, PRECISE);
}

/// [`step_file`] with the upper square tilted about its edge at y = 0, which is at z = 0, up to
/// `STEP_HEIGHT` at y = 10: the wall `#101` between them is a triangle whose two long sides meet
/// at `(10, 0, 0)`.
fn pointed_file() -> String {
    format!(
        "ISO-10303-21;
HEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');
FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;
DATA;
#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=CARTESIAN_POINT('',(10.,0.,0.));
#4=DIRECTION('',(0.,0.,1.));
#5=DIRECTION('',(-1.,0.,0.));
#6=DIRECTION('',(0.,1.,0.));
#13=DIRECTION('',(0.,-{STEP_HEIGHT},10.));
#14=DIRECTION('',(1.,0.,0.));
#15=DIRECTION('',(0.,10.,{STEP_HEIGHT}));
#7=AXIS2_PLACEMENT_3D('',#1,#4,$);
#8=AXIS2_PLACEMENT_3D('',#2,#5,#6);
#9=AXIS2_PLACEMENT_3D('',#2,#13,#14);
#10=PLANE('',#7);
#11=PLANE('',#8);
#12=PLANE('',#9);
#20=CARTESIAN_POINT('',(0.,0.,0.));
#21=CARTESIAN_POINT('',(10.,0.,0.));
#22=CARTESIAN_POINT('',(10.,10.,0.));
#23=CARTESIAN_POINT('',(0.,10.,0.));
#25=CARTESIAN_POINT('',(20.,0.,0.));
#26=CARTESIAN_POINT('',(20.,10.,{STEP_HEIGHT}));
#27=CARTESIAN_POINT('',(10.,10.,{STEP_HEIGHT}));
#30=VERTEX_POINT('',#20);
#31=VERTEX_POINT('',#21);
#32=VERTEX_POINT('',#22);
#33=VERTEX_POINT('',#23);
#35=VERTEX_POINT('',#25);
#36=VERTEX_POINT('',#26);
#37=VERTEX_POINT('',#27);
#38=VECTOR('',#5,1.);
#39=VECTOR('',#6,1.);
#40=VECTOR('',#4,1.);
#16=VECTOR('',#15,1.);
#41=LINE('',#20,#38);
#42=LINE('',#21,#39);
#43=LINE('',#23,#38);
#44=LINE('',#20,#39);
#45=LINE('',#22,#40);
#46=LINE('',#21,#16);
#48=LINE('',#21,#38);
#49=LINE('',#25,#16);
#50=LINE('',#27,#38);
#60=EDGE_CURVE('',#30,#31,#41,.F.);
#61=EDGE_CURVE('',#31,#32,#42,.T.);
#62=EDGE_CURVE('',#33,#32,#43,.F.);
#63=EDGE_CURVE('',#30,#33,#44,.T.);
#64=EDGE_CURVE('',#32,#37,#45,.T.);
#65=EDGE_CURVE('',#31,#37,#46,.T.);
#67=EDGE_CURVE('',#31,#35,#48,.F.);
#68=EDGE_CURVE('',#35,#36,#49,.T.);
#69=EDGE_CURVE('',#37,#36,#50,.F.);
#70=ORIENTED_EDGE('',*,*,#60,.T.);
#71=ORIENTED_EDGE('',*,*,#61,.T.);
#72=ORIENTED_EDGE('',*,*,#62,.F.);
#73=ORIENTED_EDGE('',*,*,#63,.F.);
#74=ORIENTED_EDGE('',*,*,#61,.F.);
#76=ORIENTED_EDGE('',*,*,#65,.T.);
#77=ORIENTED_EDGE('',*,*,#64,.F.);
#78=ORIENTED_EDGE('',*,*,#67,.T.);
#79=ORIENTED_EDGE('',*,*,#68,.T.);
#80=ORIENTED_EDGE('',*,*,#69,.F.);
#81=ORIENTED_EDGE('',*,*,#65,.F.);
#90=EDGE_LOOP('',(#70,#71,#72,#73));
#91=EDGE_LOOP('',(#74,#76,#77));
#92=EDGE_LOOP('',(#78,#79,#80,#81));
#93=FACE_OUTER_BOUND('',#90,.T.);
#94=FACE_OUTER_BOUND('',#91,.T.);
#95=FACE_OUTER_BOUND('',#92,.T.);
#100=ADVANCED_FACE('',(#93),#10,.T.);
#101=ADVANCED_FACE('',(#94),#11,.T.);
#102=ADVANCED_FACE('',(#95),#12,.T.);
#110=OPEN_SHELL('',(#100,#101,#102));
#111=SHELL_BASED_SURFACE_MODEL('',(#110));
#112=CARTESIAN_POINT('',(0.,0.,0.));
#113=AXIS2_PLACEMENT_3D('',#112,$,$);
#114=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));
#115=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE({STEP_UNCERTAINTY}),#114,\
'distance_accuracy_value','');
#116=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#115))
GLOBAL_UNIT_ASSIGNED_CONTEXT((#114))REPRESENTATION_CONTEXT('',''));
#117=MANIFOLD_SURFACE_SHAPE_REPRESENTATION('',(#113,#111),#116);
ENDSEC;
END-ISO-10303-21;"
    )
}

#[test]
fn a_narrow_face_whose_long_sides_meet_at_a_point_is_collapsed_to_one_of_them() {
    let read = read(pointed_file().as_bytes(), &ReadOptions::default()).expect("the file reads");
    assert_eq!(collapsed(&read.warnings), [101]);
    assert!(
        (read.report.widest_sliver - STEP_HEIGHT).abs() <= WIDTH_ROUNDING,
        "{}",
        read.report.widest_sliver
    );
    let (_, entry) = read.assembly.parts().next().expect("the file has its part");
    let part = &entry;
    let shared = part
        .edges()
        .filter(|&(e, _)| {
            part.edge_faces(e)
                .expect("the edge belongs to the part")
                .len()
                == 2
        })
        .count();
    assert_eq!(
        (
            read.report.faces,
            shared,
            part.edges().count(),
            part.vertices().count()
        ),
        (2, 1, 7, 6)
    );
}

#[test]
fn a_void_is_written_in_the_solid_it_is_in() {
    let centred = |size: f64| {
        let (part, _) = golf_ops::cuboid(size, size, size).expect("the box is valid");
        placed(
            part,
            &golf_spaces::Isometry3::translation(-size / 2., -size / 2., -size / 2.),
        )
    };
    // A box of 10 hollowed by one of 8, and in the hollow a box of 6 hollowed by one of 4.
    let mut part = centred(10.);
    for (size, op) in [
        (8., golf_ops::BooleanOp::Cut),
        (6., golf_ops::BooleanOp::Fuse),
        (4., golf_ops::BooleanOp::Cut),
    ] {
        golf_ops::boolean(&mut part, &centred(size), op).expect("the boxes combine");
    }
    assert_eq!(
        kinds(&part),
        [
            ShellKind::Outer,
            ShellKind::Void,
            ShellKind::Outer,
            ShellKind::Void
        ]
    );
    let text = write(&one_part(part), &WriteOptions::default()).expect("the part writes");
    let read = read(text.as_bytes(), &ReadOptions::default()).expect("the file reads");
    assert_eq!(read.warnings, vec![]);
    for (_, entry) in read.assembly.parts() {
        assert_eq!(kinds(entry), [ShellKind::Outer, ShellKind::Void]);
    }
    let volumes = read
        .assembly
        .parts()
        .map(|(_, p)| p.mass_properties().expect("every face has a domain").volume)
        .collect::<Vec<_>>();
    let expected = [1000. - 512., 216. - 64.];
    assert_eq!(volumes.len(), expected.len());
    for (volume, expected) in volumes.iter().zip(expected) {
        assert!(
            (volume - expected).abs() <= VOLUME_ROUNDING * expected,
            "the volume is {volume}, not {expected}"
        );
    }
}

#[test]
fn a_mesh_faces_own_colour_survives_a_round_trip() {
    let colour = |red: f32| golf_core::part::Colour {
        red,
        green: 0.5,
        blue: 0.25,
        alpha: None,
    };
    let mut part = two_faced_cube();
    let first = part
        .faces()
        .map(|(f, _)| f)
        .next()
        .expect("the cube has faces");
    {
        let mut operation = golf_core::part::Operation::new(
            std::sync::Arc::try_unwrap(part).expect("one fixture owner"),
        )
        .expect("the part is current");
        let mut edit = operation.batch().expect("the operation is editable");
        edit.set_colour(Some(colour(0.75)))
            .expect("the operation is editable");
        let first = edit.face(first).expect("the face belongs to the part");
        edit.set_face_colour(first, Some(colour(1.)))
            .expect("the face exists");
        edit.materialize()
            .expect("the batch preserves the part structure");
        part = operation.commit().expect("the edit accepts").0.into();
    }
    let triangles = |part: &golf_core::part::Part| {
        part.faces()
            .map(|(key, f)| match f.surface_local().geometry.as_ref() {
                golf_core::geometry::Surface::Mesh(patch) => {
                    (patch.facets().triangles().len(), part.own_face_colour(key))
                }
                _ => (0, None),
            })
            .collect::<Vec<_>>()
    };
    let expected = triangles(&part);
    let text = write(&one_part(part), &WriteOptions::default()).expect("the part writes");
    let back = only_part(&text);
    assert_eq!(back.colour(), Some(colour(0.75)));
    assert_eq!(triangles(&back), expected);
}

#[test]
fn a_style_element_that_cannot_be_read_leaves_the_colour_found() {
    let colour = golf_core::part::Colour {
        red: 0.75,
        green: 0.5,
        blue: 0.25,
        alpha: None,
    };
    let (mut part, _) = golf_ops::cuboid(1., 2., 3.).expect("the box is valid");
    {
        let mut operation = golf_core::part::Operation::new(part).expect("the part is current");
        let mut edit = operation.batch().expect("the operation is editable");
        edit.set_colour(Some(colour))
            .expect("the operation is editable");
        edit.materialize()
            .expect("the batch preserves the part structure");
        part = operation.commit().expect("the edit accepts").0;
    }
    let text = write(&one_part(part), &WriteOptions::default()).expect("the part writes");
    // A rendering with no list of properties after the fill.
    let (side, rest) = text
        .split_once("SURFACE_SIDE_STYLE('',(")
        .expect("the colour has a side style");
    let (fill, rest) = rest.split_once("))").expect("the side style closes");
    let text = appended(
        &format!("{side}SURFACE_SIDE_STYLE('',({fill},#90001)){rest}"),
        "#90001=SURFACE_STYLE_RENDERING_WITH_PROPERTIES(.NORMAL_SHADING.,#90002,$);\n\
         #90002=COLOUR_RGB('',0.,0.,0.);",
    );
    assert_eq!(only_part(&text).colour(), Some(colour));
}

#[test]
fn a_solid_in_a_file_without_products_is_read_where_each_mapped_item_maps_it() {
    let (part, _) = golf_ops::cuboid(1., 2., 3.).expect("the box is valid");
    let text = write(&one_part(part), &WriteOptions::default()).expect("the part writes");
    // Without its product structure.
    let text = text
        .lines()
        .filter(|l| {
            !["PRODUCT", "SHAPE_DEFINITION_REPRESENTATION", "APPLICATION"]
                .iter()
                .any(|name| l.contains(name))
        })
        .collect::<Vec<_>>()
        .join("\n");
    let kind = "ADVANCED_BREP_SHAPE_REPRESENTATION";
    let (id, items, context) = representation(&text, kind);
    let [origin, solid] = items.as_slice() else {
        panic!("the representation holds its origin and its solid");
    };
    // The solid moves to a representation of its own, which two mapped items place at (10, 0, 0)
    // and (0, 20, 0).
    let text = text.replace(
        &format!("{id}={kind}('',({origin},{solid}),{context});"),
        &format!("{id}=SHAPE_REPRESENTATION('',({origin},#90005,#90008),{context});"),
    );
    let text = appended(
        &text,
        &format!(
            "#90001={kind}('',({origin},{solid}),{context});\n\
             #90002=CARTESIAN_POINT('',(10.,0.,0.));\n\
             #90003=AXIS2_PLACEMENT_3D('',#90002,$,$);\n\
             #90004=REPRESENTATION_MAP({origin},#90001);\n\
             #90005=MAPPED_ITEM('',#90004,#90003);\n\
             #90006=CARTESIAN_POINT('',(0.,20.,0.));\n\
             #90007=AXIS2_PLACEMENT_3D('',#90006,$,$);\n\
             #90008=MAPPED_ITEM('',#90004,#90007);"
        ),
    );
    assert!(!text.contains("PRODUCT"));
    let read_back = read(text.as_bytes(), &ReadOptions::default()).expect("the file reads");
    assert_eq!(read_back.warnings, vec![]);
    assert_eq!(read_back.assembly.parts().count(), 1);
    let moved = |x: f64, y: f64| golf_spaces::Isometry3::translation(x, y, 0.).to_mat4();
    same_placements(
        &placements(&read_back.assembly),
        &[moved(10., 0.), moved(0., 20.)],
    );
}

#[test]
fn a_warning_names_its_instance_only_where_it_has_one() {
    let (part, _) = golf_ops::cuboid(1., 2., 3.).expect("the box is valid");
    let text = write(&one_part(part), &WriteOptions::default()).expect("the part writes");
    // A header record and an instance that cannot be parsed.
    let text = appended(
        &text.replacen("FILE_NAME(", "FILE_NAME(,", 1),
        "#90001=CARTESIAN_POINT('',(1.,);",
    );
    let read = read(text.as_bytes(), &ReadOptions::default()).expect("the file reads");
    let warnings = read
        .warnings
        .iter()
        .map(|w| (w.id, matches!(w.problem, Problem::Parse { .. })))
        .collect::<Vec<_>>();
    assert_eq!(
        warnings,
        vec![(None, true), (Some(golf_step::Id(90001)), true)]
    );
    assert!(read.warnings[0].to_string().starts_with("line 4: "));
    assert!(read.warnings[1].to_string().starts_with("#90001: line "));
}

#[test]
fn a_component_whose_placement_cannot_be_read_is_left_out_with_a_warning() {
    let (assembly, _) = placed_box();
    let text = write(&assembly, &WriteOptions::default()).expect("the assembly writes");
    // The transformation's second item is the application context, not a placement.
    let text = text
        .lines()
        .map(
            |line| match line.contains("=ITEM_DEFINED_TRANSFORMATION(") {
                true => {
                    let (items, _) = line.rsplit_once(',').expect("the record has two items");
                    format!("{items},#1);")
                }
                false => line.to_string(),
            },
        )
        .collect::<Vec<_>>()
        .join("\n");
    let read_back = read(text.as_bytes(), &ReadOptions::default()).expect("the file reads");
    let problems = read_back
        .warnings
        .iter()
        .map(|w| w.problem.clone())
        .collect::<Vec<_>>();
    assert_eq!(problems, vec![Problem::UnreadPlacement, Problem::NotPlaced]);
    assert_eq!(read_back.assembly.body_instances().len(), 0);
}

#[test]
fn a_representation_without_an_uncertainty_takes_a_billionth_of_the_files_size_as_its_tolerance() {
    // The records are made at no more than the precise tolerance, so the part's tolerance is seen
    // through which edges it makes short: a side SIDE long is short in a file a little more than
    // SIDE / SHARE across, and not in one a little less. Such a file is past the default largest
    // length, so the limit is raised.
    const SHARE: f64 = 1e-9;
    const SIDE: f64 = 0.25;
    let options = ReadOptions {
        max_length: 1e9,
        ..Default::default()
    };
    for (across, short) in [(1.04 * SIDE / SHARE, 1), (0.96 * SIDE / SHARE, 0)] {
        let text = appended(
            &square_with_a_short_side(SIDE),
            &format!("#90001=CARTESIAN_POINT('',({across:?},0.,0.));"),
        );
        let read = read(text.as_bytes(), &options).expect("the file reads");
        assert_eq!(read.warnings, vec![]);
        assert_eq!(read.report.edges_lowered, short, "{across}");
    }
}

#[test]
fn a_representation_without_an_uncertainty_reads_its_records_at_a_billionth_of_the_files_size_or_less()
 {
    /// The share of the size of a file's points a representation without an uncertainty takes.
    const SHARE: f64 = 1e-9;
    let records = |part: &golf_core::part::Part| {
        part.vertices()
            .map(|(_, v)| v.tolerance())
            .chain(part.edges().map(|(_, e)| e.tolerance()))
            .chain(part.faces().map(|(_, f)| f.tolerance()))
            .collect::<Vec<_>>()
    };
    // A disc 10 across: a billionth of that is less than the base tolerance.
    let small = disc("5.,0.,0.", "5.,0.,0.");
    assert_eq!(
        records(&only_part(&small)),
        vec![golf_core::part::BASE_TOLERANCE; 3]
    );
    // The same with a point 5000 from the origin.
    let large = appended(&small, "#90001=CARTESIAN_POINT('',(3000.,4000.,0.));");
    // A billionth of that is more than the precise tolerance the records are made at.
    const { assert!(SHARE * 5e3 > golf_step_io::PRECISE_TOLERANCE) };
    assert_eq!(
        records(&only_part(&large)),
        vec![golf_step_io::PRECISE_TOLERANCE; 3]
    );
}

#[test]
fn a_step_line_between_vertices_uses_the_vertices_even_when_the_line_misses_them() {
    let text = square_face(
        "#9=PLANE('',#8);
#8=AXIS2_PLACEMENT_3D('',#10,$,$);
#7=CARTESIAN_POINT('',(10.000002,0.,0.));",
        "LINE('',#7,#27)",
    );
    let read = read(text.as_bytes(), &ReadOptions::default()).expect("the file reads");
    assert_eq!(read.warnings, vec![]);
    assert_eq!(read.report.tolerances_raised, 0);
    let (_, part) = read.assembly.parts().next().expect("one sheet");
    for (_, edge) in part.edges() {
        let (from, to) = edge.range();
        let curve = edge.curve_local();
        let ends = edge.vertex_positions_local();
        let rounding = golf_spaces::rounding::of(golf_spaces::rounding::size_of(ends));
        for (u, point) in [from, to].into_iter().zip(ends) {
            assert!((curve.point(u) - point).length() <= rounding);
        }
    }
}

#[test]
fn a_line_far_from_the_vertices_keeps_its_direction_and_reports_the_gap() {
    let text = square_face(
        "#9=PLANE('',#8);
#8=AXIS2_PLACEMENT_3D('',#10,$,$);
#7=CARTESIAN_POINT('',(10.002,0.,0.));",
        "LINE('',#7,#27)",
    );
    let read = read(text.as_bytes(), &ReadOptions::default()).expect("the file reads");
    assert_eq!(read.report.tolerances_raised, 1);
    assert!((read.report.largest_gap - 0.002).abs() < 1e-12);
}

#[test]
fn an_arc_whose_curve_ends_away_from_its_vertices_takes_the_gap_as_its_tolerance() {
    // A semicircle with its radius two nanometres longer than the distance to either vertex.
    let text = square_face(
        "#9=PLANE('',#8);
#8=AXIS2_PLACEMENT_3D('',#10,$,$);
#7=CARTESIAN_POINT('',(10.,5.,0.));
#6=AXIS2_PLACEMENT_3D('',#7,$,$);",
        "CIRCLE('',#6,5.000002)",
    );
    let read = read(text.as_bytes(), &ReadOptions::default()).expect("the file reads");
    assert_eq!(read.warnings, vec![]);
    assert_eq!(read.report.tolerances_raised, 1);
    let gap = 5.000002 - 5.;
    // The coordinates are at most 15 mm from the origin.
    const GAP_ROUNDING: f64 = 15. * f64::EPSILON;
    assert!(
        (read.report.largest_gap - gap).abs() <= GAP_ROUNDING,
        "{}",
        read.report.largest_gap
    );
    let (_, entry) = read.assembly.parts().next().expect("the file has its part");
    let largest = entry.edges().map(|(_, e)| e.tolerance()).fold(0., f64::max);
    assert_eq!(largest, read.report.largest_gap);
}

#[test]
fn an_edge_further_from_its_face_than_its_tolerance_takes_the_distance_as_its_tolerance() {
    // The side at x = 10 is an arc between its vertices rising 1e-3 above the plane at its middle,
    // which is sampled.
    const SAGITTA: f64 = 1e-3;
    let radius = (25. + SAGITTA * SAGITTA) / (2. * SAGITTA);
    let text = square_face(
        &format!(
            "#9=PLANE('',#8);
#8=AXIS2_PLACEMENT_3D('',#10,$,$);
#7=CARTESIAN_POINT('',(10.,5.,{centre:?}));
#6=DIRECTION('',(-1.,0.,0.));
#5=DIRECTION('',(0.,0.,1.));
#4=AXIS2_PLACEMENT_3D('',#7,#6,#5);",
            centre = SAGITTA - radius
        ),
        &format!("CIRCLE('',#4,{radius:?})"),
    );
    let read = read(text.as_bytes(), &ReadOptions::default()).expect("the file reads");
    assert_eq!(read.warnings, vec![]);
    assert_eq!(read.report.tolerances_raised_to_faces, 1);
    // The arc's points are found from a centre 12500 away.
    let rounding = 1e-15 * radius;
    assert!(
        (read.report.largest_face_gap - SAGITTA).abs() <= rounding,
        "{}",
        read.report.largest_face_gap
    );
    let (_, entry) = read.assembly.parts().next().expect("the file has its part");
    let largest = entry.edges().map(|(_, e)| e.tolerance()).fold(0., f64::max);
    assert_eq!(largest, read.report.largest_face_gap);
}

#[test]
fn a_nurbs_edge_that_turns_a_corner_at_a_knot_is_split_there() {
    // A plane face bounded by a polyline B-spline from (0, 0) by (10, 0) to (10, 10), and lines
    // back by (0, 10).
    let text = one_face_file(
        "#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=CARTESIAN_POINT('',(10.,0.,0.));
#3=CARTESIAN_POINT('',(10.,10.,0.));
#4=CARTESIAN_POINT('',(0.,10.,0.));
#8=AXIS2_PLACEMENT_3D('',#1,$,$);
#9=PLANE('',#8);
#20=VERTEX_POINT('',#1);
#22=VERTEX_POINT('',#3);
#23=VERTEX_POINT('',#4);
#24=DIRECTION('',(1.,0.,0.));
#25=DIRECTION('',(0.,1.,0.));
#26=VECTOR('',#24,1.);
#27=VECTOR('',#25,1.);
#30=B_SPLINE_CURVE_WITH_KNOTS('',1,(#1,#2,#3),.UNSPECIFIED.,.F.,.F.,(2,1,2),(0.,1.,2.),
.UNSPECIFIED.);
#31=LINE('',#4,#26);
#32=LINE('',#1,#27);
#40=EDGE_CURVE('',#20,#22,#30,.T.);
#41=EDGE_CURVE('',#23,#22,#31,.T.);
#42=EDGE_CURVE('',#20,#23,#32,.T.);
#50=ORIENTED_EDGE('',*,*,#40,.T.);
#51=ORIENTED_EDGE('',*,*,#41,.F.);
#52=ORIENTED_EDGE('',*,*,#42,.F.);
#60=EDGE_LOOP('',(#50,#51,#52));
#61=FACE_OUTER_BOUND('',#60,.T.);
#100=ADVANCED_FACE('',(#61),#9,.T.);",
    );
    let part = only_part(&text);
    assert_eq!(part_counts(&part), (4, 4, 1));
    let area = face_area(&text);
    assert!((area - 100.).abs() <= AREA_ROUNDING * 100., "{area}");
}

#[test]
fn a_face_that_cannot_be_read_is_left_out_with_a_warning() {
    let text = square_face(
        "#9=CURVE_BOUNDED_SURFACE('',#8,(),.F.);
#8=PLANE('',#7);
#7=AXIS2_PLACEMENT_3D('',#10,$,$);",
        "LINE('',#11,#27)",
    );
    let read = read(text.as_bytes(), &ReadOptions::default()).expect("the file reads");
    assert_eq!(
        read.warnings,
        vec![ReadWarning {
            id: Some(golf_step::Id(9)),
            problem: Problem::Unsupported {
                kind: golf_step_io::InstanceKind::Surface,
                name: "CURVE_BOUNDED_SURFACE".to_string()
            }
        }]
    );
    assert_eq!((read.report.faces, read.report.faces_skipped), (0, 1));
}

#[test]
fn a_shells_style_and_a_predefined_colour_become_the_parts_colour() {
    let (mut part, _) = golf_ops::cuboid(1., 2., 3.).expect("the box is valid");
    {
        let mut operation = golf_core::part::Operation::new(part).expect("the part is current");
        let mut edit = operation.batch().expect("the operation is editable");
        edit.set_colour(Some(golf_core::part::Colour {
            red: 0.75,
            green: 0.5,
            blue: 0.25,
            alpha: None,
        }))
        .expect("the operation is editable");
        edit.materialize()
            .expect("the batch preserves the part structure");
        part = operation.commit().expect("the edit accepts").0;
    }
    let text = write(&one_part(part), &WriteOptions::default()).expect("the part writes");
    let (solid, shell) = text
        .lines()
        .find_map(|l| l.split_once("=MANIFOLD_SOLID_BREP('',"))
        .expect("the file has the solid");
    let shell = shell.trim_end_matches(");");
    // The solid's style on its shell instead, in a predefined colour.
    let text = text
        .replace(&format!("),{solid});"), &format!("),{shell});"))
        .replace(
            "COLOUR_RGB('',0.75,0.5,0.25)",
            "DRAUGHTING_PRE_DEFINED_COLOUR('red')",
        );
    assert!(text.contains(&format!("),{shell});")));
    let red = golf_core::part::Colour {
        red: 1.,
        green: 0.,
        blue: 0.,
        alpha: None,
    };
    assert_eq!(only_part(&text).colour(), Some(red));
}

#[test]
fn a_cone_whose_half_angle_is_in_degrees_reads_in_radians() {
    let (part, _) = golf_ops::cone(2., 1., 1.).expect("the cone is valid");
    let text = write(&one_part(part), &WriteOptions::default()).expect("the part writes");
    let radians = "( NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.) )";
    assert_eq!(text.matches(radians).count(), 1);
    let text = text
        .replace(
            radians,
            "(CONVERSION_BASED_UNIT('DEGREE',#90002)NAMED_UNIT(#90003)PLANE_ANGLE_UNIT())",
        )
        .lines()
        .map(|line| match line.contains("=CONICAL_SURFACE(") {
            true => {
                let (before, angle) = line.rsplit_once(',').expect("the cone has its angle");
                let angle = angle
                    .trim_end_matches(");")
                    .parse::<f64>()
                    .expect("the angle is a number");
                format!("{before},{:?});", angle.to_degrees())
            }
            false => line.to_string(),
        })
        .collect::<Vec<_>>()
        .join("\n");
    let text = appended(
        &text,
        &format!(
            "#90001={radians};\n\
             #90002=PLANE_ANGLE_MEASURE_WITH_UNIT(PLANE_ANGLE_MEASURE(0.0174532925),#90001);\n\
             #90003=DIMENSIONAL_EXPONENTS(0.,0.,0.,0.,0.,0.,0.);"
        ),
    );
    let volume = only_part(&text)
        .mass_properties()
        .expect("every face has a domain")
        .volume;
    // π h (R² + R r + r²) / 3.
    let expected = 7. / 3. * core::f64::consts::PI;
    assert!(
        (volume - expected).abs() <= VOLUME_ROUNDING * expected,
        "the volume is {volume}, not {expected}"
    );
}

#[test]
fn conics_and_analytic_surfaces_are_written_exactly() {
    use core::f64::consts::PI;
    let parts = [
        (
            golf_ops::cylinder(1., 2.),
            &["CYLINDRICAL_SURFACE(", "CIRCLE("][..],
            2. * PI,
        ),
        (
            golf_ops::cone(2., 1., 1.),
            &["CONICAL_SURFACE(", "CIRCLE("],
            7. / 3. * PI,
        ),
        (golf_ops::sphere(1.), &["SPHERICAL_SURFACE("], 4. / 3. * PI),
        (
            golf_ops::torus(3., 1.),
            &["TOROIDAL_SURFACE("],
            6. * PI * PI,
        ),
    ];
    for (made, kinds, expected) in parts {
        let (part, _) = made.expect("the part is valid");
        let (text, report) =
            golf_step_io::write_reported(&one_part(part), &WriteOptions::default())
                .expect("the part writes");
        assert_eq!(report.approximated, 0, "{kinds:?}");
        assert!(kinds.iter().all(|k| text.contains(k)), "{kinds:?}");
        assert!(!text.contains("B_SPLINE"), "{kinds:?}");
        let volume = only_part(&text)
            .mass_properties()
            .expect("every face has a domain")
            .volume;
        assert!(
            (volume - expected).abs() <= VOLUME_ROUNDING * expected,
            "{kinds:?}: the volume is {volume}, not {expected}"
        );
    }
    // A plane face bounded by an ellipse of radii 5 and 3.
    let expected = 15. * PI;
    let ellipse = disc("5.,0.,0.", "5.,0.,0.").replace("CIRCLE('',#8,5.)", "ELLIPSE('',#8,5.,3.)");
    let (text, report) =
        golf_step_io::write_reported(&one_part(only_part(&ellipse)), &WriteOptions::default())
            .expect("the face writes");
    assert_eq!(report.approximated, 0);
    assert!(text.contains("ELLIPSE(") && text.contains("PLANE("));
    for text in [ellipse.as_str(), text.as_str()] {
        let area = face_area(text);
        assert!(
            (area - expected).abs() <= AREA_ROUNDING * expected,
            "the area is {area}, not {expected}"
        );
    }
}

#[test]
fn an_open_part_is_written_as_a_surface_model() {
    let text = square_face(
        "#9=PLANE('',#8);
#8=AXIS2_PLACEMENT_3D('',#10,$,$);",
        "LINE('',#11,#27)",
    );
    let written =
        write(&one_part(only_part(&text)), &WriteOptions::default()).expect("the face writes");
    assert!(written.contains("SHELL_BASED_SURFACE_MODEL(") && written.contains("OPEN_SHELL("));
    assert!(!written.contains("MANIFOLD_SOLID_BREP("));
    let area = face_area(&written);
    assert!((area - 100.).abs() <= AREA_ROUNDING * 100., "{area}");
}

#[test]
fn a_mesh_triangle_of_no_area_is_left_out_when_written() {
    let (mut points, quads) = cube_quads();
    // The front, y = 0, split at the middle of its bottom edge, and a sliver of no area along
    // that edge between it and the bottom.
    let middle = points.len() as u32;
    points.push(golf_spaces::Point3::new(0.5, 0., 0.));
    let mut triangles = quads
        .iter()
        .filter(|q| **q != [0, 1, 5, 4])
        .flat_map(|q| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]].map(|t| t.map(|i| i as u32)))
        .collect::<Vec<_>>();
    triangles.extend([[0, middle, 5], [middle, 1, 5], [0, 5, 4], [0, 1, middle]]);
    assert_eq!(triangles.len(), 14);
    let facets = golf_facets::FacetBody::new(points, triangles).expect("the indices are in range");
    let part = golf_core::part::from_facets(&facets, 0.5).expect("the cube converts");
    let text = write(&one_part(part), &WriteOptions::default()).expect("the part writes");
    assert_eq!(text.matches("=FACE_SURFACE(").count(), 13);
}

#[test]
fn a_nurbs_surface_closed_round_is_written_closed_round() {
    use std::sync::Arc;

    use golf_core::geometry::Curve;
    use golf_core::geometry::SpaceCurve;
    use golf_core::geometry::Umm;
    use golf_spaces::Point2;
    use golf_spaces::Point3;

    const BASE: f64 = golf_core::part::BASE_TOLERANCE;
    // A rational quadratic circle of radius 2 round a triangle, moved up 3: a cylinder closed
    // round in `u` and open in `v`.
    let corners = [
        (4., 0.),
        (-2., 3f64.sqrt() * 2.),
        (-2., -(3f64.sqrt()) * 2.),
    ];
    let ring = (0..7)
        .map(|i| match i % 2 {
            0 => {
                let angle = core::f64::consts::PI * i as f64 / 3. + core::f64::consts::PI / 3.;
                (
                    2. * golf_spaces::real::cos(angle),
                    2. * golf_spaces::real::sin(angle),
                )
            }
            _ => corners[(i / 2 + 1) % 3],
        })
        .collect::<Vec<_>>();
    let net = ring
        .iter()
        .flat_map(|&(x, y)| [0., 3.].map(|z| Point3::new(x, y, z)))
        .collect::<Vec<_>>();
    let weights = (0..ring.len())
        .flat_map(|i| [[1., 0.5][i % 2]; 2])
        .collect::<Vec<_>>();
    let around =
        golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 1., 1., 2., 2., 3., 3., 3.], 2, true)
            .expect("closed quadratic knots");
    let up =
        golf_core::nurbs::KnotVector::new(vec![0., 0., 1., 1.], 1, false).expect("linear knots");
    let nurbs = golf_core::nurbs::SplineSurface::new(around, up, net, Some(weights))
        .expect("one point and weight per control point");
    let (standard, isometry) =
        golf_core::geometry::NurbsSurface::standardised(nurbs).expect("the surface has size");
    let (lo, hi) = standard.spline().domain();
    let surface = Arc::new(golf_core::geometry::Placed::new(
        golf_core::geometry::Surface::Nurbs(standard),
        golf_spaces::Rigid::new(isometry).expect("finite placement"),
    ));
    // A patch a third of the way round, between the cylinder's ends.
    let (start, end) = (lo.x, lo.x + (hi.x - lo.x) / 3.);
    let corners =
        [(start, lo.y), (end, lo.y), (end, hi.y), (start, hi.y)].map(|(u, v)| Point2::new(u, v));
    let mut operation =
        golf_core::part::Operation::construction().expect("a part stream is available");
    let mut part = operation.batch().expect("the operation is editable");
    let vertices = corners.map(|c| {
        part.add_vertex(
            surface.isometry * surface.geometry.point(golf_core::geometry::UVmm(c)),
            BASE,
        )
        .expect("the tolerance is valid")
    });
    let coedges = (0..4)
        .map(|i| {
            let (line, placed) =
                golf_core::geometry::Line::between(&corners[i], &corners[(i + 1) % 4])
                    .expect("the corners are apart");
            let span = line.length();
            let pcurve = golf_core::geometry::Pcurve::new(
                Curve::Line(line),
                golf_spaces::Rigid::new(placed).expect("finite pcurve placement"),
            );
            let curve = SpaceCurve::on_surface(surface.clone(), pcurve.clone())
                .expect("the line is on the surface");
            let edge = part
                .add_placed_edge(
                    &curve,
                    (Umm(0.), Umm(span)),
                    [vertices[i], vertices[(i + 1) % 4]],
                    BASE,
                )
                .expect("the edge joins its vertices");
            golf_core::part::Coedge::new(edge, false).with_pcurve(Some(Arc::new(pcurve)))
        })
        .collect::<Vec<_>>();
    let face = part
        .add_placed_face(&surface, true, vec![coedges], BASE)
        .expect("the loop is closed");
    let shell = part.add_shell(vec![face]).expect("the face is in the part");
    part.add_sheet(shell, None).expect("sheet");
    part.materialize().expect("the sheet has valid structure");
    let part = operation.commit().expect("the sheet accepts").0;

    let text = write(&one_part(part), &WriteOptions::default()).expect("the part writes");
    let written = text
        .lines()
        .filter(|l| l.contains("B_SPLINE_SURFACE("))
        .collect::<Vec<_>>();
    assert_eq!(written.len(), 1);
    // Closed in `u`, open in `v`, not self-intersecting.
    assert!(written[0].contains("B_SPLINE_SURFACE(2,1,"));
    assert!(written[0].contains(",.UNSPECIFIED.,.T.,.F.,.F.)"));
}

#[test]
fn a_body_with_only_a_bounding_shell_writes_as_one_solid() {
    let (part, _) = golf_ops::cuboid(1., 2., 3.).expect("the box is valid");
    let text = write(&one_part(part), &WriteOptions::default()).expect("the part writes");
    assert_eq!(text.matches("MANIFOLD_SOLID_BREP('',").count(), 1);
    assert_eq!(text.matches("BREP_WITH_VOIDS").count(), 0);
}

#[test]
fn supplied_part_names_and_generated_part_names_have_distinct_provenance() {
    let part = golf_ops::cuboid(2., 3., 4.).expect("positive box").0;
    let text = write(&one_part(part), &WriteOptions::default()).expect("synthetic STEP");
    let named = text.replace("'mesh'", "'body'");
    let named = read(named.as_bytes(), &ReadOptions::default()).expect("explicit name reads");
    assert_eq!(
        named
            .assembly
            .parts()
            .map(|(_, entry)| entry.name().unwrap_or(""))
            .collect::<Vec<_>>(),
        vec!["body"]
    );
    assert_eq!(
        named
            .names
            .definitions
            .iter()
            .map(|(_, origin)| *origin)
            .collect::<Vec<_>>(),
        vec![golf_step_io::NameSource::Inherited]
    );
    let unnamed = text.replace("'mesh'", "''");
    let unnamed = read(unnamed.as_bytes(), &ReadOptions::default()).expect("unnamed solid reads");
    assert_eq!(
        unnamed
            .assembly
            .parts()
            .map(|(_, entry)| entry.name().unwrap_or(""))
            .collect::<Vec<_>>(),
        vec!["body"]
    );
    assert_eq!(
        unnamed
            .names
            .definitions
            .iter()
            .map(|(_, origin)| *origin)
            .collect::<Vec<_>>(),
        vec![golf_step_io::NameSource::Generated]
    );
}

#[test]
fn malformed_face_does_not_discard_valid_faces_of_the_same_shell() {
    let text = square_face(
        "#9=PLANE('',#8);\n#8=AXIS2_PLACEMENT_3D('',#10,$,$);",
        "LINE('',#11,#27)",
    )
    .replace(
        "#101=OPEN_SHELL('',(#100));",
        concat!(
            "#200=EDGE_LOOP('',(#50,#52,#51,#53));\n",
            "#201=FACE_OUTER_BOUND('',#200,.T.);\n",
            "#202=ADVANCED_FACE('',(#201),#9,.T.);\n",
            "#101=OPEN_SHELL('',(#100,#202));",
        ),
    );
    let imported =
        read(text.as_bytes(), &ReadOptions::default()).expect("the file reads partially");
    assert_eq!(
        imported.assembly.parts().count(),
        1,
        "warnings: {:?}",
        imported.warnings
    );
    let part = &imported
        .assembly
        .parts()
        .next()
        .expect("the valid face has a part")
        .1;
    assert_eq!(part.faces().count(), 1);
    assert_eq!(imported.report.faces_skipped, 1);
    assert_eq!(
        imported.warnings,
        vec![golf_step_io::ReadWarning {
            id: Some(golf_step::Id(202)),
            problem: golf_step_io::Problem::Part(golf_core::part::PartError::Unjoined {
                r#loop: 0,
                after: 0
            }),
        }]
    );
    assert_eq!(part.validate_structure(), vec![]);
}

#[test]
fn only_placed_bodies_are_written_and_shared_uses_keep_their_colours() {
    use std::sync::Arc;

    use golf_core::geometry::Curve;
    use golf_core::geometry::Line;
    use golf_core::geometry::Umm;
    use golf_core::part::BASE_TOLERANCE;
    use golf_core::part::Colour;
    use golf_core::part::PlacedBody;
    use golf_core::part::ShellInput;
    use golf_spaces::Isometry3;
    use golf_spaces::Point3;
    use golf_spaces::typed::Isometry;

    let colour = |red| Colour {
        red,
        green: 0.25,
        blue: 0.75,
        alpha: None,
    };
    let (mut part, _) = golf_ops::cuboid(1., 2., 3.).expect("box");
    let (other, _) = golf_ops::cuboid(2., 1., 1.).expect("second box");
    let other = placed(other, &Isometry3::translation(5., 0., 0.));
    golf_ops::boolean(&mut part, &other, golf_ops::BooleanOp::Fuse).expect("two disjoint boxes");
    let face = part.faces().next().expect("box face").0;
    part.edit(|op| {
        let mut batch = op.batch()?;
        batch.set_name("block".into())?;
        batch.set_colour(Some(colour(0.5)))?;
        let face = batch.face(face)?;
        batch.set_face_colour(face, Some(colour(0.125)))?;
        let a = batch.add_vertex(Point3::ZERO, BASE_TOLERANCE)?;
        let b = batch.add_vertex(Point3::X, BASE_TOLERANCE)?;
        let line =
            batch.add_free_curve(Arc::new(Curve::Line(Line::new(1.).expect("unit line"))))?;
        let edge = batch.add_edge(
            line,
            Isometry3::IDENTITY,
            (Umm(0.), Umm(1.)),
            [a, b],
            BASE_TOLERANCE,
        )?;
        let shell = batch.add_shell_contents(ShellInput::Wire(vec![edge]))?;
        batch.add_wireframe(shell, None)?;
        batch.materialize()
    })
    .expect("two boxes and a wire");
    let bodies: Vec<_> = part.bodies().map(|(id, _)| id).collect();
    let [first, second] = bodies[..] else {
        panic!("two bodies")
    };
    let (wire, _) = part.wireframes().next().expect("the wire");
    let mut asm = Assembly::new();
    let part = asm.store_part(Arc::new(part)).expect("owned part");
    let root = asm.root_key();
    asm.set_node_metadata(
        root,
        "blocks".into(),
        Isometry::identity(),
        Some(colour(0.25)),
    )
    .expect("root");
    let parent = asm
        .add_node(
            root,
            "left".into(),
            Isometry::from_raw(Isometry3::translation(4., 0., 0.))
                .expect("finite fixture placement"),
            Some(colour(0.75)),
        )
        .expect("parent");
    let other = asm
        .add_node(root, "right".into(), Isometry::identity(), None)
        .expect("second parent");
    for (node, body, name, red, x) in [
        (parent, first, "front", Some(1.), 1.),
        (other, second, "middle", None, 2.),
        (other, first, "back", Some(0.), 3.),
    ] {
        asm.place_body(
            node,
            PlacedBody {
                part,
                owner: golf_core::part::Owner::Body(body),
                name: name.into(),
                colour: red.map(colour),
                placement: Isometry::from_raw(Isometry3::translation(x, 0., 0.))
                    .expect("finite fixture placement"),
            },
        )
        .expect("use");
    }
    let (text, report) =
        golf_step_io::write_reported(&asm, &Default::default()).expect("only boxes written");
    assert_eq!(report.unwritten_colours, 2);
    let data = golf_step::StepData::parse(text.as_bytes()).expect("STEP");
    assert_eq!(data.all("MANIFOLD_SOLID_BREP").len(), 2);
    let read = read(text.as_bytes(), &Default::default()).expect("placed boxes");
    assert!(read.warnings.is_empty(), "{:?}", read.warnings);
    let asm_read = read.assembly;
    assert_eq!(asm_read.parts().count(), 2);
    let instances = asm_read.body_instances();
    assert_eq!(instances.len(), 3);
    for (instance, (name, red, x)) in instances.iter().zip([
        ("front", Some(1.), 5.),
        ("middle", None, 7.),
        ("back", Some(0.), 3.),
    ]) {
        let leaf = asm_read.placed_body(instance.key).expect("leaf");
        assert_eq!(leaf.name, name);
        assert_eq!(leaf.colour, red.map(colour));
        assert_eq!(instance.placement.raw().translation.x, x);
        let def = asm_read.part(leaf.part).expect("shared definition");
        assert_eq!(def.name(), Some("block"));
        assert_eq!(def.colour(), Some(colour(0.5)));
        for (face, _) in def.faces() {
            assert_eq!(
                asm_read
                    .instance_face_colour(instance, face)
                    .expect("face colour"),
                def.own_face_colour(face).or(leaf.colour).or(def.colour())
            );
        }
    }
    assert_eq!(
        asm_read.placed_body(instances[0].key).expect("first").part,
        asm_read.placed_body(instances[2].key).expect("repeat").part
    );
    asm.place_body(
        root,
        PlacedBody {
            part,
            owner: golf_core::part::Owner::Wireframe(wire),
            name: "wire".into(),
            colour: None,
            placement: Isometry::identity(),
        },
    )
    .expect("visible wire");
    let text = write(&asm, &Default::default()).expect("a visible wire is written");
    assert_eq!(text.matches("=EDGE_BASED_WIREFRAME_MODEL(").count(), 1);
}

/// A solid cylinder of radius 5 from z = 0 to z = 10: its side on surface `#20`, its bottom on
/// `#21` and its top on `#22`, each face with the sense given, and `lines` giving the surfaces.
/// `#4` and `#6` are axes along z at the bottom and top.
fn cylinder_file(lines: &str, senses: [&str; 3]) -> String {
    let [side, bottom, top] = senses;
    format!(
        "ISO-10303-21;
HEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');
FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;
DATA;
#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=DIRECTION('',(0.,0.,1.));
#3=DIRECTION('',(1.,0.,0.));
#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);
#5=CARTESIAN_POINT('',(0.,0.,10.));
#6=AXIS2_PLACEMENT_3D('',#5,#2,#3);
#10=CIRCLE('',#4,5.);
#11=CIRCLE('',#6,5.);
#12=CARTESIAN_POINT('',(5.,0.,0.));
#13=CARTESIAN_POINT('',(5.,0.,10.));
#14=VERTEX_POINT('',#12);
#15=VERTEX_POINT('',#13);
#16=EDGE_CURVE('',#14,#14,#10,.T.);
#17=EDGE_CURVE('',#15,#15,#11,.T.);
{lines}
#30=ORIENTED_EDGE('',*,*,#16,.T.);
#31=ORIENTED_EDGE('',*,*,#17,.F.);
#32=EDGE_LOOP('',(#30));
#33=FACE_BOUND('',#32,.T.);
#34=EDGE_LOOP('',(#31));
#35=FACE_BOUND('',#34,.T.);
#36=ADVANCED_FACE('',(#33,#35),#20,{side});
#37=ORIENTED_EDGE('',*,*,#16,.F.);
#38=EDGE_LOOP('',(#37));
#39=FACE_BOUND('',#38,.T.);
#40=ADVANCED_FACE('',(#39),#21,{bottom});
#41=ORIENTED_EDGE('',*,*,#17,.T.);
#42=EDGE_LOOP('',(#41));
#43=FACE_BOUND('',#42,.T.);
#44=ADVANCED_FACE('',(#43),#22,{top});
#45=CLOSED_SHELL('',(#36,#40,#44));
#46=MANIFOLD_SOLID_BREP('',#45);
#47=AXIS2_PLACEMENT_3D('',#1,$,$);
#48=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));
#49=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNIT_ASSIGNED_CONTEXT((#48))
REPRESENTATION_CONTEXT('',''));
#50=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#47,#46),#49);
ENDSEC;
END-ISO-10303-21;"
    )
}

/// A cylinder file's only part, checked valid with the volume of a cylinder of radius 5 and
/// height 10.
fn check_cylinder(text: &str) {
    let part = only_part(text);
    assert_eq!(part.validate(), Vec::<Issue>::new());
    assert_eq!(part_counts(&part), (2, 2, 3));
    let expected = 250. * core::f64::consts::PI;
    let volume = part
        .mass_properties()
        .expect("every face has a domain")
        .volume;
    assert!(
        (volume - expected).abs() <= VOLUME_ROUNDING * expected,
        "the volume is {volume}, not {expected}"
    );
}

#[test]
fn faces_on_offsets_of_planes_lie_along_the_planes_normals() {
    // The top, z = 10, the plane z = 0 moved 10 up its normal; the bottom, z = 0, the plane
    // z = -3 facing down moved -3 along its normal.
    check_cylinder(&cylinder_file(
        "#20=CYLINDRICAL_SURFACE('',#4,5.);
#60=CARTESIAN_POINT('',(0.,0.,-3.));
#61=DIRECTION('',(0.,0.,-1.));
#62=AXIS2_PLACEMENT_3D('',#60,#61,#3);
#63=PLANE('',#62);
#21=OFFSET_SURFACE('',#63,-3.,.F.);
#64=PLANE('',#4);
#22=OFFSET_SURFACE('',#64,10.,.F.);",
        [".T.", ".T.", ".T."],
    ));
}

#[test]
fn faces_on_offsets_of_cylinders_lie_along_the_cylinders_normals() {
    // Radius 3 moved 2 out, and radius 8 moved 3 in.
    for (radius, distance) in [("3.", "2."), ("8.", "-3.")] {
        check_cylinder(&cylinder_file(
            &format!(
                "#60=CYLINDRICAL_SURFACE('',#4,{radius});
#20=OFFSET_SURFACE('',#60,{distance},.F.);
#21=PLANE('',#4);
#22=PLANE('',#6);"
            ),
            [".T.", ".F.", ".T."],
        ));
    }
}

#[test]
fn a_face_on_an_offset_of_a_b_spline_surface_lies_along_its_normal() {
    // A rational B-spline cylinder of radius 7, `u` up the axis and `v` round it, so that its
    // normal faces the axis, moved 2 along it to radius 5.
    let corners = [
        (1., 0.),
        (1., 1.),
        (0., 1.),
        (-1., 1.),
        (-1., 0.),
        (-1., -1.),
        (0., -1.),
        (1., -1.),
        (1., 0.),
    ];
    let points = [0., 10.]
        .iter()
        .enumerate()
        .flat_map(|(row, z)| {
            corners.iter().enumerate().map(move |(k, (x, y))| {
                format!(
                    "#{}=CARTESIAN_POINT('',({:?},{:?},{z:?}));",
                    100 + 9 * row + k,
                    7. * x,
                    7. * y
                )
            })
        })
        .collect::<Vec<_>>()
        .join("\n");
    let row = |r: usize| {
        (0..9)
            .map(|k| format!("#{}", 100 + 9 * r + k))
            .collect::<Vec<_>>()
            .join(",")
    };
    let corner = core::f64::consts::FRAC_1_SQRT_2;
    let weights = (0..9)
        .map(|k| match k % 2 {
            0 => "1.".to_string(),
            _ => format!("{corner:?}"),
        })
        .collect::<Vec<_>>()
        .join(",");
    check_cylinder(&cylinder_file(
        &format!(
            "{points}
#60=( BOUNDED_SURFACE() B_SPLINE_SURFACE(1,2,(({}),({})),.UNSPECIFIED.,.F.,.T.,.F.)
B_SPLINE_SURFACE_WITH_KNOTS((2,2),(3,2,2,2,3),(0.,10.),(0.,1.,2.,3.,4.),.UNSPECIFIED.)
GEOMETRIC_REPRESENTATION_ITEM() RATIONAL_B_SPLINE_SURFACE((({weights}),({weights})))
REPRESENTATION_ITEM('') SURFACE() );
#20=OFFSET_SURFACE('',#60,2.,.F.);
#21=PLANE('',#4);
#22=PLANE('',#6);",
            row(0),
            row(1)
        ),
        [".F.", ".F.", ".T."],
    ));
}

/// The degree of [`bumped_box`]'s patch.
const BUMP_DEGREE: usize = 5;

/// The control points of a Bézier patch of degree 5 over (0, 0) to (10, 10), flat on and next to
/// its sides and raised inside, in rows along `v`, one for each control point along `u`.
fn bump_net() -> Vec<golf_spaces::Point3> {
    let raised = |i: usize, j: usize| match (i, j) {
        (2, 2) | (3, 3) => 3.,
        (2, 3) | (3, 2) => 1.,
        _ => 0.,
    };
    (0..=BUMP_DEGREE)
        .flat_map(|i| (0..=BUMP_DEGREE).map(move |j| (i, j)))
        .map(|(i, j)| golf_spaces::Point3::new(2. * i as f64, 2. * j as f64, raised(i, j)))
        .collect()
}

/// How far [`bumped_box`]'s top is moved from its patch.
const BUMP_OFFSET: f64 = 2.;

/// A box over (0, 0) to (10, 10) from z = 0 up to a top on the patch of [`bump_net`] moved
/// [`BUMP_OFFSET`] up its normal, which along the patch's sides is z, so that the top's edges are
/// the lines at z = 2 above them.
fn bumped_box() -> String {
    let count = BUMP_DEGREE + 1;
    let net = bump_net();
    let points = net
        .iter()
        .enumerate()
        .map(|(k, p)| {
            format!(
                "#{}=CARTESIAN_POINT('',({:?},{:?},{:?}));",
                200 + k,
                p.x,
                p.y,
                p.z
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let rows = (0..count)
        .map(|i| {
            let row = (0..count)
                .map(|j| format!("#{}", 200 + count * i + j))
                .collect::<Vec<_>>()
                .join(",");
            format!("({row})")
        })
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "ISO-10303-21;
HEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');
FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;
DATA;
{points}
#1=B_SPLINE_SURFACE_WITH_KNOTS('',{BUMP_DEGREE},{BUMP_DEGREE},({rows}),.UNSPECIFIED.,.F.,.F.,
.F.,({count},{count}),({count},{count}),(0.,1.),(0.,1.),.UNSPECIFIED.);
#2=OFFSET_SURFACE('',#1,{BUMP_OFFSET:?},.U.);
#10=CARTESIAN_POINT('',(0.,0.,0.));
#11=CARTESIAN_POINT('',(10.,0.,0.));
#12=CARTESIAN_POINT('',(10.,10.,0.));
#13=CARTESIAN_POINT('',(0.,10.,0.));
#14=CARTESIAN_POINT('',(0.,0.,2.));
#15=CARTESIAN_POINT('',(10.,0.,2.));
#16=CARTESIAN_POINT('',(10.,10.,2.));
#17=CARTESIAN_POINT('',(0.,10.,2.));
#20=VERTEX_POINT('',#10);
#21=VERTEX_POINT('',#11);
#22=VERTEX_POINT('',#12);
#23=VERTEX_POINT('',#13);
#24=VERTEX_POINT('',#14);
#25=VERTEX_POINT('',#15);
#26=VERTEX_POINT('',#16);
#27=VERTEX_POINT('',#17);
#30=DIRECTION('',(1.,0.,0.));
#31=DIRECTION('',(0.,1.,0.));
#32=DIRECTION('',(0.,0.,1.));
#33=VECTOR('',#30,1.);
#34=VECTOR('',#31,1.);
#35=VECTOR('',#32,1.);
#140=LINE('',#10,#33);
#40=EDGE_CURVE('',#20,#21,#140,.T.);
#141=LINE('',#11,#34);
#41=EDGE_CURVE('',#21,#22,#141,.T.);
#142=LINE('',#13,#33);
#42=EDGE_CURVE('',#23,#22,#142,.T.);
#143=LINE('',#10,#34);
#43=EDGE_CURVE('',#20,#23,#143,.T.);
#144=LINE('',#14,#33);
#44=EDGE_CURVE('',#24,#25,#144,.T.);
#145=LINE('',#15,#34);
#45=EDGE_CURVE('',#25,#26,#145,.T.);
#146=LINE('',#17,#33);
#46=EDGE_CURVE('',#27,#26,#146,.T.);
#147=LINE('',#14,#34);
#47=EDGE_CURVE('',#24,#27,#147,.T.);
#148=LINE('',#10,#35);
#48=EDGE_CURVE('',#20,#24,#148,.T.);
#149=LINE('',#11,#35);
#49=EDGE_CURVE('',#21,#25,#149,.T.);
#150=LINE('',#12,#35);
#50=EDGE_CURVE('',#22,#26,#150,.T.);
#151=LINE('',#13,#35);
#51=EDGE_CURVE('',#23,#27,#151,.T.);
#36=DIRECTION('',(0.,0.,-1.));
#37=DIRECTION('',(0.,-1.,0.));
#38=DIRECTION('',(-1.,0.,0.));
#171=AXIS2_PLACEMENT_3D('',#10,#36,#30);
#161=PLANE('',#171);
#172=AXIS2_PLACEMENT_3D('',#10,#37,#30);
#162=PLANE('',#172);
#173=AXIS2_PLACEMENT_3D('',#11,#30,#31);
#163=PLANE('',#173);
#174=AXIS2_PLACEMENT_3D('',#13,#31,#30);
#164=PLANE('',#174);
#175=AXIS2_PLACEMENT_3D('',#10,#38,#31);
#165=PLANE('',#175);
#300=ORIENTED_EDGE('',*,*,#44,.T.);
#301=ORIENTED_EDGE('',*,*,#45,.T.);
#302=ORIENTED_EDGE('',*,*,#46,.F.);
#303=ORIENTED_EDGE('',*,*,#47,.F.);
#304=EDGE_LOOP('',(#300,#301,#302,#303));
#305=FACE_BOUND('',#304,.T.);
#60=ADVANCED_FACE('',(#305),#2,.T.);
#306=ORIENTED_EDGE('',*,*,#43,.T.);
#307=ORIENTED_EDGE('',*,*,#42,.T.);
#308=ORIENTED_EDGE('',*,*,#41,.F.);
#309=ORIENTED_EDGE('',*,*,#40,.F.);
#310=EDGE_LOOP('',(#306,#307,#308,#309));
#311=FACE_BOUND('',#310,.T.);
#61=ADVANCED_FACE('',(#311),#161,.T.);
#312=ORIENTED_EDGE('',*,*,#40,.T.);
#313=ORIENTED_EDGE('',*,*,#49,.T.);
#314=ORIENTED_EDGE('',*,*,#44,.F.);
#315=ORIENTED_EDGE('',*,*,#48,.F.);
#316=EDGE_LOOP('',(#312,#313,#314,#315));
#317=FACE_BOUND('',#316,.T.);
#62=ADVANCED_FACE('',(#317),#162,.T.);
#318=ORIENTED_EDGE('',*,*,#41,.T.);
#319=ORIENTED_EDGE('',*,*,#50,.T.);
#320=ORIENTED_EDGE('',*,*,#45,.F.);
#321=ORIENTED_EDGE('',*,*,#49,.F.);
#322=EDGE_LOOP('',(#318,#319,#320,#321));
#323=FACE_BOUND('',#322,.T.);
#63=ADVANCED_FACE('',(#323),#163,.T.);
#324=ORIENTED_EDGE('',*,*,#42,.F.);
#325=ORIENTED_EDGE('',*,*,#51,.T.);
#326=ORIENTED_EDGE('',*,*,#46,.T.);
#327=ORIENTED_EDGE('',*,*,#50,.F.);
#328=EDGE_LOOP('',(#324,#325,#326,#327));
#329=FACE_BOUND('',#328,.T.);
#64=ADVANCED_FACE('',(#329),#164,.T.);
#330=ORIENTED_EDGE('',*,*,#43,.F.);
#331=ORIENTED_EDGE('',*,*,#48,.T.);
#332=ORIENTED_EDGE('',*,*,#47,.T.);
#333=ORIENTED_EDGE('',*,*,#51,.F.);
#334=EDGE_LOOP('',(#330,#331,#332,#333));
#335=FACE_BOUND('',#334,.T.);
#65=ADVANCED_FACE('',(#335),#165,.T.);
#70=CLOSED_SHELL('',(#60,#61,#62,#63,#64,#65));
#71=MANIFOLD_SOLID_BREP('',#70);
#72=AXIS2_PLACEMENT_3D('',#10,$,$);
#73=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));
#74=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNIT_ASSIGNED_CONTEXT((#73))
REPRESENTATION_CONTEXT('',''));
#75=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#72,#71),#74);
ENDSEC;
END-ISO-10303-21;"
    )
}

/// How far a point of an offset surface may be from its closed form, by rounding and the solver
/// stop of a projection, for a part about ten millimetres across.
const OFFSET_ROUNDING: f64 = 1e-9;

/// The part's one face on an offset, checked to pass through points of [`bump_net`]'s patch
/// moved [`BUMP_OFFSET`] along its normal.
fn check_bumped_top(part: &golf_core::part::Part) {
    let tops = part
        .faces()
        .filter(|(_, f)| {
            f.surface_local().geometry.kind() == golf_core::geometry::SurfaceKind::Offset
        })
        .map(|(key, _)| key)
        .collect::<Vec<_>>();
    let [top] = tops[..] else {
        panic!("{} faces on offsets, not one", tops.len());
    };
    let surface = part.face(top).expect("the top exists").surface_local();
    let knots = golf_core::nurbs::KnotVector::new(
        [vec![0.; BUMP_DEGREE + 1], vec![1.; BUMP_DEGREE + 1]].concat(),
        BUMP_DEGREE,
        false,
    )
    .expect("Bézier knots");
    let patch = golf_core::nurbs::SplineSurface::new(knots.clone(), knots, bump_net(), None)
        .expect("the patch is a NURBS");
    for (u, v) in [(0.5, 0.5), (0.3, 0.6), (0.8, 0.2)] {
        let [[p, along_v], [along_u, _]] = patch.derivatives::<2>(golf_spaces::Point2::new(u, v));
        let moved = p + along_u.cross(along_v).normalize() * BUMP_OFFSET;
        let uv = surface.project(&moved, None).expect("the point projects");
        let apart = (surface.point(uv) - moved).length();
        assert!(apart <= OFFSET_ROUNDING, "{apart} from {moved:?}");
    }
}

#[test]
fn a_face_on_an_offset_of_a_nurbs_surface_writes_back_as_one() {
    let part = only_part(&bumped_box());
    assert_eq!(part.validate(), Vec::<Issue>::new());
    assert_eq!(part_counts(&part), (8, 12, 6));
    check_bumped_top(&part);
    let volume = part
        .mass_properties()
        .expect("every face has a domain")
        .volume;
    let (text, report) = golf_step_io::write_reported(&one_part(part), &WriteOptions::default())
        .expect("the part writes");
    assert!(text.contains("OFFSET_SURFACE("));
    assert_eq!(report.approximated, 0);
    let back = only_part(&text);
    assert_eq!(back.validate(), Vec::<Issue>::new());
    assert_eq!(part_counts(&back), (8, 12, 6));
    check_bumped_top(&back);
    let back_volume = back
        .mass_properties()
        .expect("every face has a domain")
        .volume;
    assert!(
        (back_volume - volume).abs() <= VOLUME_ROUNDING * volume,
        "the volume read back is {back_volume}, not {volume}"
    );
}

/// The kinds, counts and first instances the warnings about unread shape items give.
fn unread(warnings: &[ReadWarning]) -> Vec<(String, usize, u64)> {
    warnings
        .iter()
        .filter_map(|w| match &w.problem {
            Problem::Unread { name, count } => Some((
                name.clone(),
                *count,
                w.id.expect("the first item is named").0,
            )),
            _ => None,
        })
        .collect()
}

#[test]
fn shape_items_that_are_not_read_are_counted_by_kind_in_warnings() {
    // A wire, a point and a mesh beside a cylinder, in a file without products.
    let text = appended(
        &cylinder_file(
            "#20=CYLINDRICAL_SURFACE('',#4,5.);
#21=PLANE('',#4);
#22=PLANE('',#6);",
            [".T.", ".F.", ".T."],
        ),
        "#90=CARTESIAN_POINT('',(1.,2.,3.));
#91=POLYLINE('',(#1,#90));
#92=GEOMETRIC_CURVE_SET('',(#91,#90));
#93=GEOMETRIC_CURVE_SET('',(#91));
#94=GEOMETRICALLY_BOUNDED_WIREFRAME_SHAPE_REPRESENTATION('',(#47,#92,#93,#90),#49);
#95=COORDINATES_LIST('',3,((0.,0.,0.),(1.,0.,0.),(0.,1.,0.)));
#96=TESSELLATED_SOLID('',(#95),$);
#97=TESSELLATED_SHAPE_REPRESENTATION('',(#96),#49);",
    );
    let read_back = read(text.as_bytes(), &ReadOptions::default()).expect("the file reads");
    assert_eq!(read_back.assembly.parts().count(), 1);
    assert_eq!(read_back.warnings.len(), 3);
    assert_eq!(
        unread(&read_back.warnings),
        vec![
            ("CARTESIAN_POINT".to_string(), 1, 90),
            ("GEOMETRIC_CURVE_SET".to_string(), 2, 92),
            ("TESSELLATED_SOLID".to_string(), 1, 96),
        ]
    );
    // A product whose only shape is a mesh: the solid it held is left unreached.
    let (part, _) = golf_ops::cuboid(1., 2., 3.).expect("the box is valid");
    let text = write(&one_part(part), &WriteOptions::default()).expect("the box writes");
    let (rep, items, context) = representation(&text, "ADVANCED_BREP_SHAPE_REPRESENTATION");
    let line = format!(
        "{rep}=ADVANCED_BREP_SHAPE_REPRESENTATION('',({}),{context});",
        items.join(",")
    );
    assert!(text.contains(&line), "{line}");
    let meshed = appended(
        &text.replace(
            &line,
            &format!(
                "{rep}=TESSELLATED_SHAPE_REPRESENTATION('',({},#90001),{context});",
                items[0]
            ),
        ),
        "#90000=COORDINATES_LIST('',3,((0.,0.,0.),(1.,0.,0.),(0.,1.,0.)));
#90001=TESSELLATED_SOLID('',(#90000),$);",
    );
    let read_back = read(meshed.as_bytes(), &ReadOptions::default()).expect("the file reads");
    assert_eq!(read_back.assembly.parts().count(), 0);
    assert_eq!(
        unread(&read_back.warnings),
        vec![("TESSELLATED_SOLID".to_string(), 1, 90001)]
    );
}

#[test]
fn a_rational_spline_sphere_with_only_poles_at_its_meridian_knots_has_a_domain() {
    use std::fmt::Write as _;

    let mut text = String::from(
        "ISO-10303-21;
HEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;
DATA;
#1=CARTESIAN_POINT('',(11.,-4.,7.));
#2=CARTESIAN_POINT('',(11.,-4.,9.));
#3=CARTESIAN_POINT('',(11.,-4.,5.));
#4=DIRECTION('',(0.,1.,0.));
#5=DIRECTION('',(0.,0.,1.));
#6=AXIS2_PLACEMENT_3D('',#1,#4,#5);
#7=CIRCLE('',#6,2.);
#8=VERTEX_POINT('',#2);
#9=VERTEX_POINT('',#3);
#10=EDGE_CURVE('',#8,#9,#7,.T.);
#11=ORIENTED_EDGE('',*,*,#10,.T.);
#12=ORIENTED_EDGE('',*,*,#10,.F.);
#13=EDGE_LOOP('',(#11,#12));
#14=FACE_OUTER_BOUND('',#13,.T.);
#15=ADVANCED_FACE('',(#14),#100,.T.);
#16=CLOSED_SHELL('',(#15));
#17=MANIFOLD_SOLID_BREP('',#16);
",
    );
    let root_three = 3_f64.sqrt();
    let parallel = [
        (1., 0., 1.),
        (1., root_three, 0.5),
        (-0.5, root_three / 2., 1.),
        (-2., 0., 0.5),
        (-0.5, -root_three / 2., 1.),
        (1., -root_three, 0.5),
        (1., 0., 1.),
    ];
    let meridian = [
        (0., 2., 1.),
        (4., 2., 1. / 3.),
        (4., -2., 1. / 3.),
        (0., -2., 1.),
    ];
    let mut rows = Vec::new();
    let mut weights = Vec::new();
    for (i, (r, z, w)) in meridian.into_iter().enumerate() {
        let mut row = Vec::new();
        let mut weight_row = Vec::new();
        for (j, (x, y, weight)) in parallel.into_iter().enumerate() {
            let id = 20 + i * parallel.len() + j;
            writeln!(
                text,
                "#{id}=CARTESIAN_POINT('',({:.17e},{:.17e},{:.17e}));",
                11. + r * x,
                -4. + r * y,
                7. + z,
            )
            .expect("a point writes to the string");
            row.push(format!("#{id}"));
            weight_row.push(format!("{:.17e}", w * weight));
        }
        rows.push(format!("({})", row.join(",")));
        weights.push(format!("({})", weight_row.join(",")));
    }
    writeln!(
        text,
        "#100=(BOUNDED_SURFACE()
B_SPLINE_SURFACE(3,2,({}),.UNSPECIFIED.,.F.,.T.,.F.)
B_SPLINE_SURFACE_WITH_KNOTS((4,4),(3,2,2,3),(0.,1.),(0.,1.,2.,3.),.UNSPECIFIED.)
GEOMETRIC_REPRESENTATION_ITEM()RATIONAL_B_SPLINE_SURFACE(({}))
REPRESENTATION_ITEM('')SURFACE());
ENDSEC;END-ISO-10303-21;",
        rows.join(","),
        weights.join(","),
    )
    .expect("the surface writes to the string");

    let part = only_part(&text);
    let properties = part
        .mass_properties()
        .expect("the spherical face has a domain");
    let area = 16. * core::f64::consts::PI;
    let volume = area * 2. / 3.;
    assert!((properties.area - area).abs() <= AREA_ROUNDING * area);
    assert!((properties.volume - volume).abs() <= AREA_ROUNDING * volume);
}

#[test]
fn a_closed_spline_extrusion_is_bounded_by_two_loops_that_wrap_around_it() {
    // The last knot interval rounds the basis at the end away from 1.
    let text = "ISO-10303-21;
HEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;
DATA;
#1=CARTESIAN_POINT('',(4.,0.,0.));
#2=CARTESIAN_POINT('',(5.,0.,0.));
#3=CARTESIAN_POINT('',(5.,1.,0.));
#4=CARTESIAN_POINT('',(4.,1.,0.));
#5=CARTESIAN_POINT('',(4.,0.,2.));
#6=CARTESIAN_POINT('',(5.,0.,2.));
#7=CARTESIAN_POINT('',(5.,1.,2.));
#8=CARTESIAN_POINT('',(4.,1.,2.));
#9=B_SPLINE_CURVE_WITH_KNOTS('',1,(#1,#2,#3,#4,#1),.UNSPECIFIED.,.T.,.F.,
                           (2,1,1,1,2),(0.,0.25,0.5,0.9232734450952059,1.),.UNSPECIFIED.);
#10=B_SPLINE_CURVE_WITH_KNOTS('',1,(#5,#6,#7,#8,#5),.UNSPECIFIED.,.T.,.F.,
                            (2,1,1,1,2),(0.,0.25,0.5,0.9232734450952059,1.),.UNSPECIFIED.);
#11=DIRECTION('',(0.,0.,1.));
#12=VECTOR('',#11,1.);
#13=SURFACE_OF_LINEAR_EXTRUSION('',#9,#12);
#14=VERTEX_POINT('',#1);
#15=VERTEX_POINT('',#5);
#16=EDGE_CURVE('',#14,#14,#9,.T.);
#17=EDGE_CURVE('',#15,#15,#10,.T.);
#18=ORIENTED_EDGE('',*,*,#16,.T.);
#19=ORIENTED_EDGE('',*,*,#17,.F.);
#20=EDGE_LOOP('',(#18));
#21=EDGE_LOOP('',(#19));
#22=FACE_BOUND('',#20,.T.);
#23=FACE_BOUND('',#21,.T.);
#24=ADVANCED_FACE('',(#22,#23),#13,.T.);
#25=OPEN_SHELL('',(#24));
#26=SHELL_BASED_SURFACE_MODEL('',(#25));
ENDSEC;
END-ISO-10303-21;";
    let (_, area) = extruded_face(text);
    assert!((area - 8.).abs() <= AREA_ROUNDING * 8., "area {area}");
}

#[test]
fn a_face_s_marks_are_written_as_a_curve_set_and_the_solid_reads_back_the_same() {
    use golf_core::geometry::Curve;
    use golf_core::geometry::SpaceCurve;
    use golf_spaces::Vector3;

    let (mut part, _) = golf_ops::cuboid(10., 20., 30.).expect("the box is valid");
    let z = |v: golf_core::part::VertexKey| part.vertex(v).expect("a vertex").point_local().z;
    let top_z = part
        .vertices()
        .map(|(v, _)| z(v))
        .fold(f64::NEG_INFINITY, f64::max);
    let top = part
        .faces()
        .find(|(_, f)| {
            f.loops().iter().flatten().all(|c| {
                let edge = part.edge(c.edge_key()).expect("an edge");
                edge.ends().iter().all(|&v| z(v) == top_z)
            })
        })
        .map(|(k, _)| k)
        .expect("the box has a top");
    let corners = part
        .vertices()
        .map(|(_, v)| v.point_local())
        .filter(|p| p.z == top_z)
        .collect::<Vec<_>>();
    assert_eq!(corners.len(), 4);
    let centre = corners[0]
        + ((corners[1] - corners[0]) + (corners[2] - corners[0]) + (corners[3] - corners[0])) / 4.;
    let ends = [
        centre - Vector3::new(2., 3., 0.),
        centre + Vector3::new(3., 4., 0.),
    ];
    let (line, placement) =
        golf_core::geometry::Line::between(&ends[0], &ends[1]).expect("the ends differ");
    let span = line.length();
    let curve = SpaceCurve::free(
        Curve::Line(line),
        golf_spaces::Rigid::new(placement).expect("a finite placement"),
    );
    golf_ops::add_mark(&mut part, top, &curve, (0., span), 1e-6).expect("the line marks the top");
    assert_eq!(part.face_mark_keys(top).len(), 1);

    let text = write(&one_part(part), &WriteOptions::default()).expect("the part writes");
    assert_eq!(text.matches("GEOMETRIC_CURVE_SET(").count(), 1);
    assert_eq!(text.matches("TRIMMED_CURVE(").count(), 1);
    // The trims are the points at the mark's ends, as far from them as rounding takes a point the
    // size of the box's coordinates.
    let data = golf_step::StepData::parse(text.as_bytes()).expect("the text parses");
    let [trimmed] = data.all("TRIMMED_CURVE")[..] else {
        panic!("one trimmed curve");
    };
    let trimmed = &trimmed.records[0];
    let trims = [2, 3].map(|index| {
        let [trim] = trimmed.references(index).expect("a trim is a point")[..] else {
            panic!("each trim is one point");
        };
        let reals = data
            .record(trim, "CARTESIAN_POINT")
            .expect("the trim is a point")
            .reals(1)
            .expect("a point has coordinates");
        golf_spaces::Point3::new(reals[0], reals[1], reals[2])
    });
    let bound = golf_spaces::rounding::of(golf_spaces::rounding::size_of(ends));
    for (trim, end) in trims.iter().zip(&ends) {
        assert!(
            (*trim - *end).length() <= bound,
            "{trim:?} is not the mark's end {end:?}"
        );
    }
    let read = read(text.as_bytes(), &ReadOptions::default()).expect("the file reads");
    // The reader reads no marks: it names the curve set as an item it left unread.
    assert_eq!(
        unread(&read.warnings)
            .into_iter()
            .map(|(name, count, _)| (name, count))
            .collect::<Vec<_>>(),
        [("GEOMETRIC_CURVE_SET".to_owned(), 1)]
    );
    assert_eq!(read.warnings.len(), 1);
    assert_eq!(
        counts(&read.assembly)
            .into_iter()
            .map(|(_, v, e, f)| (v, e, f))
            .collect::<Vec<_>>(),
        [(8, 12, 6)]
    );
    let (_, entry) = read.assembly.parts().next().expect("the file has its part");
    assert_eq!(entry.validate(), Vec::<Issue>::new());
    assert_eq!(entry.bodies().count(), 1);
    assert_eq!(entry.marks().count(), 0);
}

/// `thru_rounded.step` with the minor radius of its torus `#16` made `2147483647` metres.
fn huge_torus() -> String {
    const TORUS: &str = "#16=TOROIDAL_SURFACE('',#543,0.989827561840733,0.3379899);";
    let text = String::from_utf8(golf_test_data::THRU_ROUNDED.bytes()).expect("the file is text");
    assert!(text.contains(TORUS));
    text.replace(
        TORUS,
        "#16=TOROIDAL_SURFACE('',#543,0.989827561840733,2147483647);",
    )
}

#[test]
fn a_radius_larger_than_the_limit_is_left_out_with_a_warning_naming_its_instance() {
    let read = read(huge_torus().as_bytes(), &ReadOptions::default()).expect("the file reads");
    let warning = ReadWarning {
        id: Some(golf_step::Id(16)),
        problem: Problem::TooLarge {
            length: 2147483647e3,
            limit: golf_step_io::MAX_LENGTH,
        },
    };
    assert_eq!(read.warnings, vec![warning]);
}

#[test]
fn a_solid_whose_search_passes_the_limit_is_left_out_with_a_warning() {
    const LIMIT: usize = 1000;
    let options = ReadOptions {
        max_length: 1e13,
        search_limit: LIMIT,
        ..Default::default()
    };
    let read = read(huge_torus().as_bytes(), &options).expect("the file reads");
    let warning = ReadWarning {
        id: Some(golf_step::Id(493)),
        problem: Problem::Project(golf_core::geometry::ProjectError::SearchLimit(LIMIT)),
    };
    assert_eq!(read.warnings, vec![warning]);
    assert_eq!(read.assembly.parts().count(), 0);
}

#[test]
fn write_products_names_a_cycle_and_a_missing_definition_by_variant() {
    let cyclic = [golf_step_io::ProductDefinition::Assembly {
        name: "loop",
        uses: vec![golf_step_io::ProductUse {
            definition: 0,
            name: "itself".into(),
            placement: golf_spaces::Rigid::IDENTITY,
            colour: None,
        }],
    }];
    let error = golf_step_io::write_products(&cyclic, 0, &Default::default())
        .expect_err("an assembly that uses itself has no form in STEP");
    assert!(matches!(
        error,
        golf_step_io::WriteError::Unsupported(golf_step_io::Unsupported::CyclicAssembly)
    ));
    let error = golf_step_io::write_products(&cyclic, 1, &Default::default())
        .expect_err("there is no second definition");
    assert!(matches!(
        error,
        golf_step_io::WriteError::Missing(golf_step_io::Missing::ProductDefinition)
    ));
}
