/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! CONTRACT.md, Files: STEP and group snapshots written and read back, and STL read.

use std::f64::consts::PI;

use golf_modelling_api::Axis;
use golf_modelling_api::Colour;
use golf_modelling_api::ErrorKind;
use golf_modelling_api::FaceNoteKind;
use golf_modelling_api::Location;
use golf_modelling_api::Part;
use golf_modelling_api::SurfaceKind;
use golf_modelling_api::ThreadGuessStrength;
use golf_modelling_api::ThreadSide;
use golf_modelling_api::export_step;
use golf_modelling_api::import_parasolid_file;
use golf_modelling_api::import_step;
use golf_modelling_api::import_stl;

/// How much a measure may change when a part is written and read again, relative to it: the
/// writer gives the same geometry, so only the integration's rounding.
const ROUND_TRIP: f64 = 1e-9;

const RED: Colour = Colour {
    red: 1.,
    green: 0.,
    blue: 0.,
    alpha: None,
};

#[test]
fn parts_written_to_step_read_back_with_their_names_places_and_colours() {
    let mut plate = Part::cuboid(10., 20., 4., None).expect("a plate");
    plate
        .cut(&Part::cylinder(3., 4., None).expect("a pin"))
        .expect("a hole");
    plate
        .set_colour(Some(RED))
        .expect("the fixture operation accepts");
    plate.set_name("plate").expect("the part can be named");
    let mut pin = Part::cylinder(2., 8., None).expect("a pin");
    pin.move_by(&Location::translation(30., 0., 0.).expect("finite location"))
        .expect("the fixture operation accepts");
    let text = export_step(&[&plate, &pin]).expect("a STEP file");
    let read = import_step(text.as_bytes(), &Default::default()).expect("the file reads back");
    assert_eq!(read.warnings, Vec::<String>::new());
    let names = read
        .parts
        .iter()
        .map(|part| part.name())
        .collect::<Vec<_>>();
    assert_eq!(names, [Some("plate"), Some("part1")]);
    for (before, after) in [&plate, &pin].into_iter().zip(&read.parts) {
        let (a, b) = (
            before.volume().expect("a volume"),
            after.volume().expect("a volume"),
        );
        assert!((a - b).abs() <= ROUND_TRIP * a, "{a} against {b}");
        let (a, b) = (
            before.centre().expect("a centre"),
            after.centre().expect("a centre"),
        );
        assert!((a - b).length() <= ROUND_TRIP * 30., "{a:?} against {b:?}");
        assert_eq!(after.faces().len(), before.faces().len());
    }
    assert_eq!(read.parts[0].colour(), Some(RED));
}

#[test]
fn handles_distinguish_instances_of_one_step_definition() {
    let mut assembly = golf_core::part::Assembly::new();
    let cube = Part::cuboid(1., 2., 3., None).expect("box");
    let part = cube.retained_part();
    let key = assembly.store_part(part.clone()).expect("complete box");
    let body = part.bodies().next().expect("box body").0;
    for x in [0., 5.] {
        assembly
            .place_body(
                assembly.root_key(),
                golf_core::part::PlacedBody {
                    part: key,
                    owner: golf_core::part::Owner::Body(body),
                    name: "box".into(),
                    colour: None,
                    placement: golf_spaces::typed::Isometry::from_raw(
                        golf_spaces::Isometry3::translation(x, 0., 0.),
                    )
                    .expect("finite fixture placement"),
                },
            )
            .expect("placed box");
    }
    let text = golf_step_io::write(&assembly, &Default::default()).expect("assembly");
    let read = import_step(text.as_bytes(), &Default::default()).expect("placed instances");
    let [first, second] = read.parts.as_slice() else {
        panic!("expected two instances")
    };
    let face = first.faces()[0];
    assert!(face.area(first).is_ok());
    assert_eq!(
        face.area(second).expect_err("different instance").kind,
        ErrorKind::WrongPart
    );
}

#[test]
fn text_that_is_not_step_is_an_io_error() {
    let error = import_step(b"not a STEP file", &Default::default()).expect_err("no file");
    assert_eq!(error.kind, ErrorKind::Io);
}

#[test]
fn parasolid_files_read_as_named_parts_with_volumes_in_cubic_millimetres() {
    // Relative volume allowance for integration on curved faces and rounding on planar faces.
    const CURVED_VOLUME: f64 = 1e-8;
    const PLANAR_VOLUME: f64 = 1e-12;
    const NUT_VOLUME: f64 = PI * (25.4 * 25.4 - 12.7 * 12.7) * 25.4;
    const BLOCK_VOLUME: f64 = 100.0 * 20.0 * 60.0;
    for (file, volume, relative, faces) in [
        (golf_test_data::NUT_X_T, NUT_VOLUME, CURVED_VOLUME, 4),
        (golf_test_data::BLOCK_X_B, BLOCK_VOLUME, PLANAR_VOLUME, 6),
    ] {
        let read = import_parasolid_file(&file.path()).expect("the Parasolid file reads");
        assert_eq!(read.num_parts(), 1, "{}", file.label);
        assert!(read.warnings.is_empty(), "{:?}", read.warnings);
        let part = read.fork_part(0).expect("the import contains a part");
        assert_eq!(part.name(), Some("body 1"), "{}", file.label);
        assert_eq!(part.faces().len(), faces, "{}", file.label);
        let actual = part.volume().expect("the part is a solid");
        assert!(
            (actual - volume).abs() <= relative * volume,
            "{actual} against {volume}"
        );
    }
}

#[test]
fn a_file_that_is_not_cad_is_a_parasolid_io_error() {
    let error = import_parasolid_file(&golf_test_data::CUBE_STL.path())
        .expect_err("an STL file holds no CAD data");
    assert_eq!(error.kind, ErrorKind::Io);
    assert_eq!(error.operation, "import_parasolid_file");
}

#[test]
fn a_missing_parasolid_file_is_an_io_error() {
    let error = import_parasolid_file(&golf_test_data::data_dir().join("none.x_b"))
        .expect_err("no file at the path");
    assert_eq!(error.kind, ErrorKind::Io);
    assert_eq!(error.operation, "import_parasolid_file");
}

/// A binary STL file of the triangles.
fn stl(points: &[golf_modelling_api::Point3], triangles: &[[u32; 3]]) -> Vec<u8> {
    let mut bytes = vec![0u8; 80];
    bytes.extend((triangles.len() as u32).to_le_bytes());
    for t in triangles {
        bytes.extend([0f32; 3].iter().flat_map(|v| v.to_le_bytes()));
        for &i in t {
            let p = points[i as usize];
            bytes.extend(
                [p.x, p.y, p.z]
                    .iter()
                    .flat_map(|&v| (v as f32).to_le_bytes()),
            );
        }
        bytes.extend([0u8; 2]);
    }
    bytes
}

#[test]
fn an_stl_file_reads_as_mesh_faces_grouped_where_they_turn_sharply() {
    let cube = Part::cuboid(10., 10., 10., None).expect("a cube");
    let mesh = cube.mesh(0.1, 17.).expect("a mesh");
    let part = import_stl(&stl(&mesh.points, &mesh.triangles), 10.).expect("an STL file");
    assert_eq!(part.faces().len(), 6);
    assert!(
        part.faces()
            .iter()
            .all(|f| f.kind(&part).expect("a kind") == SurfaceKind::Mesh)
    );
    let volume = part.volume().expect("a closed mesh");
    assert!((volume - 1000.).abs() <= ROUND_TRIP * 1000., "{volume}");
    let top = part
        .faces()
        .highest(&part, &Axis::Z)
        .expect("faces to group");
    assert_eq!(top.len(), 1);
}

#[test]
fn an_open_part_has_an_area_and_no_volume() {
    let triangle = stl(
        &[
            golf_modelling_api::Point3::ZERO,
            golf_modelling_api::Point3::X,
            golf_modelling_api::Point3::Y,
        ],
        &[[0, 1, 2]],
    );
    let part = import_stl(&triangle, 10.).expect("an STL file");
    assert_eq!(part.area().expect("an area"), 0.5);
    let mesh = part.mesh(0.1, 17.).expect("a mesh");
    assert_eq!(mesh.triangles.len(), 1);
    let mut open = mesh.open_edges.clone();
    open.sort();
    let [a, b, c] = mesh.triangles[0];
    let mut sides = vec![[a, b], [b, c], [c, a]];
    sides.sort();
    assert_eq!(open, sides);
    for error in [
        part.volume().expect_err("no volume"),
        part.centre().expect_err("no centre"),
    ] {
        assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error}");
    }
}

#[test]
fn groups_are_written_as_nested_assemblies() {
    use golf_modelling_api::Group;
    use golf_modelling_api::Member;
    let named = |name: &str, x: f64| {
        Member::Part(std::sync::Arc::new(
            {
                let mut part = Part::cuboid(1., 1., 1., None).expect("a box");
                part.move_by(&Location::translation(x, 0., 0.).expect("finite location"))
                    .expect("the fixture operation accepts");
                part.set_name(name).expect("the part can be named");
                part.set_colour(Some(RED))
                    .expect("the fixture operation accepts");
                part
            }
            .snapshot(),
        ))
    };
    let group = |name: &str, members| Group {
        name: name.to_owned(),
        members,
    };
    let spare = group("spare", vec![named("lead", 4.)]);
    let pencil = group(
        "pencil",
        vec![
            Member::Group(group("body", vec![named("barrel", 0.), named("grip", 2.)])),
            Member::Group(group("leads", vec![Member::Group(spare)])),
            named("eraser", 6.),
        ],
    );
    let text = golf_modelling_api::export_group(&pencil).expect("a STEP file");
    let read = golf_step_io::read(text.as_bytes(), &Default::default()).expect("the file reads");
    fn tree(assembly: &golf_core::part::Assembly, child: golf_core::part::Child) -> String {
        match child {
            golf_core::part::Child::Leaf(key) => {
                assembly.placed_body(key).expect("leaf").name.clone()
            }
            golf_core::part::Child::Node(key) => {
                let node = assembly.assembly_node(key).expect("node");
                format!(
                    "{}({})",
                    node.name,
                    node.children()
                        .iter()
                        .map(|&child| tree(assembly, child))
                        .collect::<Vec<_>>()
                        .join(",")
                )
            }
        }
    }
    assert_eq!(
        tree(
            &read.assembly,
            golf_core::part::Child::Node(read.assembly.root_key())
        ),
        "pencil(body(barrel(barrel),grip(grip)),leads(spare(lead(lead))),eraser(eraser))"
    );
    let read = import_step(text.as_bytes(), &Default::default()).expect("the file reads back");
    assert_eq!(read.parts.len(), 4);
    // The import keeps the tree, with the same parts in the same order as its list.
    fn members(group: &golf_modelling_api::Group, parts: &mut Vec<std::sync::Arc<Part>>) -> String {
        let inner = group
            .members
            .iter()
            .map(|m| match m {
                golf_modelling_api::Member::Part(part) => {
                    let name = part.name().unwrap_or_default().to_owned();
                    parts.push(part.clone());
                    name
                }
                golf_modelling_api::Member::Shown { part, name, .. } => {
                    parts.push(part.clone());
                    name.clone()
                }
                golf_modelling_api::Member::Group(g) => members(g, parts),
            })
            .collect::<Vec<_>>()
            .join(",");
        format!("{}({inner})", group.name)
    }
    let mut in_tree = Vec::new();
    assert_eq!(
        members(&read.group, &mut in_tree),
        "pencil(body(barrel,grip),leads(spare(lead)),eraser)"
    );
    let listed = read
        .parts
        .iter()
        .map(|p| p.name().unwrap_or_default().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(
        in_tree
            .iter()
            .map(|p| p.name().unwrap_or_default().to_owned())
            .collect::<Vec<_>>(),
        listed
    );
    for (index, (nested, flat)) in in_tree.iter().zip(&read.parts).enumerate() {
        assert!(nested.part().same_model(flat.part()));
        assert_eq!(nested.colour(), Some(RED));
        let bounds = nested.bounding_box().expect("an imported cube has bounds");
        let expected_x = index as f64 * 2. - 0.5;
        assert!((bounds.min.x - expected_x).abs() <= ROUND_TRIP);
    }
}

#[test]
fn group_pickle_preserves_member_order_labels_and_repeated_parts()
-> Result<(), Box<dyn std::error::Error>> {
    use std::sync::Arc;

    use golf_modelling_api::Group;
    use golf_modelling_api::Member;

    let mut part = Part::cuboid(2., 3., 4., None)?;
    part.set_name("original")?;
    let original = part.snapshot();
    let original_faces = original
        .faces()
        .iter()
        .map(|face| face.debug_record_key())
        .collect::<Vec<_>>();
    part.set_name("edited")?;
    let empty = Part::from_part(golf_core::part::Part::new()?)?;
    let colour = Colour {
        alpha: Some(0.5),
        ..RED
    };
    let group = Group {
        name: "root".into(),
        members: vec![
            Member::Part(Arc::new(original.snapshot())),
            Member::Group(Group {
                name: "branch".into(),
                members: vec![
                    Member::Shown {
                        part: Arc::new(original),
                        name: "label".into(),
                        colour: Some(colour),
                    },
                    Member::Group(Group {
                        name: "empty group".into(),
                        members: vec![],
                    }),
                    Member::Part(Arc::new(empty)),
                ],
            }),
            Member::Part(Arc::new(part)),
        ],
    };
    let bytes = group.pickle_bytes()?;
    let restored = Group::from_pickle_bytes(&bytes)?;
    assert_eq!(restored.name, "root");
    let [
        Member::Part(original),
        Member::Group(branch),
        Member::Part(edited),
    ] = restored.members.as_slice()
    else {
        panic!("expected the original part, the branch and the edited part in that order");
    };
    assert_eq!(branch.name, "branch");
    let [
        Member::Shown {
            part,
            name,
            colour: shown_colour,
        },
        Member::Group(empty_group),
        Member::Part(empty_part),
    ] = branch.members.as_slice()
    else {
        panic!("expected the shown part, the empty group and the empty part in that order");
    };
    assert_eq!(name, "label");
    assert_eq!(*shown_colour, Some(colour));
    assert!(Arc::ptr_eq(original, part));
    assert_eq!(original.name(), Some("original"));
    assert_eq!(edited.name(), Some("edited"));
    assert_eq!(
        original
            .faces()
            .iter()
            .map(|face| face.debug_record_key())
            .collect::<Vec<_>>(),
        original_faces
    );
    assert_eq!(empty_group.name, "empty group");
    assert!(empty_group.members.is_empty());
    assert_eq!(empty_part.num_faces(), 0);
    let direct = restored.fork_part(1)?;
    assert_eq!(direct.name(), edited.name());
    Ok(())
}

#[test]
fn view_transfer_bytes_do_not_depend_on_restore_order() {
    use std::sync::Arc;

    use golf_modelling_api::Group;
    use golf_modelling_api::Member;

    let body = Member::Part(Arc::new(Part::cuboid(1., 2., 3., None).expect("box")));
    let pin = Member::Part(Arc::new(Part::cylinder(1., 2., None).expect("pin")));
    let model = Group {
        name: "stand".into(),
        members: vec![
            body.clone(),
            Member::Group(Group {
                name: "nested".into(),
                members: vec![body, pin],
            }),
        ],
    };
    let snapshot = model.pickle_bytes().expect("write private snapshot");
    let restore_and_export = || {
        let group = Group::from_pickle_bytes(&snapshot).expect("restore model");
        let mut bytes = Vec::new();
        group
            .write_view_transfer(&mut bytes, 0.1, 15.)
            .expect("write public transfer");
        bytes
    };
    let first = restore_and_export();
    Part::sphere(1., None).expect("allocate another kernel part before the next restore");
    assert_eq!(first, restore_and_export());
    let second = Group::from_pickle_bytes(&snapshot)
        .expect("restore")
        .pickle_bytes()
        .expect("resave");
    let mut after_resave = Vec::new();
    Group::from_pickle_bytes(&second)
        .expect("restore again")
        .write_view_transfer(&mut after_resave, 0.1, 15.)
        .expect("export again");
    assert_eq!(first, after_resave);

    let group = golf_modelling_api::import_group_transfer(&first).expect("read public transfer");
    let [Member::Part(outer), Member::Group(nested)] = group.members.as_slice() else {
        panic!("expected a part and a subgroup");
    };
    let [Member::Part(inner), Member::Part(_)] = nested.members.as_slice() else {
        panic!("expected two subgroup parts");
    };
    assert!(
        Arc::ptr_eq(outer, inner),
        "shared occurrences keep one definition"
    );
}

#[test]
fn a_solidworks_screws_misfit_thread_is_a_face_note_and_its_shank_a_likely_m3() {
    // The screw's cosmetic thread says M1.6 on its 3 mm shank, which is chamfered 0.25 at its tip.
    let read = import_parasolid_file(&golf_test_data::CHC_SLDPRT.path()).expect("the screw read");
    let [warning] = &read.warnings[..] else {
        panic!("one warning: {:?}", read.warnings);
    };
    assert!(
        warning.ends_with(
            "M1.6 thread on a Ø3 face does not fit: on a shaft it needs Ø1.496 to 1.6, so it is \
             left out"
        ),
        "{warning}"
    );
    let part = &read.parts[0];
    assert_eq!(part.threads(), []);
    let threads = part.possible_threads().expect("possible threads");
    let [shank] = &threads[..] else {
        panic!("one possible thread: {}", threads.len());
    };
    assert_eq!(shank.side(), ThreadSide::External);
    let guesses = shank
        .guesses()
        .iter()
        .map(|g| {
            (
                g.spec().designation().expect("a designation"),
                g.strength(),
                g.reasons()
                    .iter()
                    .map(|r| r.text().to_owned())
                    .collect::<Vec<_>>(),
            )
        })
        .collect::<Vec<_>>();
    let texts = |list: &[&str]| list.iter().map(|&t| t.to_owned()).collect::<Vec<_>>();
    assert_eq!(
        guesses,
        [
            (
                "M3".to_owned(),
                ThreadGuessStrength::Likely,
                texts(&[
                    "Ø3 is M3's major diameter",
                    "an end is chamfered at 45°, 0.25 deep, about one thread depth (0.2706)",
                ])
            ),
            (
                "M3x0.35".to_owned(),
                ThreadGuessStrength::Likely,
                texts(&[
                    "Ø3 is M3x0.35's major diameter",
                    "an end is chamfered at 45°, 0.25 deep, about one thread depth (0.1894)",
                ])
            ),
            (
                "M1.6".to_owned(),
                ThreadGuessStrength::Possible,
                texts(&[
                    "callout 'M1.6 Filetages mécaniques (ISO)' names M1.6, but Ø3 does not fit it"
                ])
            ),
        ]
    );
    let notes = shank.faces()[0].notes(part).expect("the shank's notes");
    assert_eq!(
        notes
            .iter()
            .map(|n| (n.kind(), n.text()))
            .collect::<Vec<_>>(),
        [(FaceNoteKind::Callout, "M1.6 Filetages mécaniques (ISO)")]
    );
    // golf's own thread refuses M1.6 on the shank too, on a copy of the part.
    let mut screw =
        Part::from_pickle_bytes(&part.pickle_bytes().expect("pickled")).expect("restored");
    let faces = screw.possible_threads().expect("possible threads")[0]
        .faces()
        .to_vec();
    let error = screw
        .thread(&faces, "M1.6")
        .expect_err("M1.6 on a 3 mm shank");
    assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error}");
    assert!(error.message.contains("these faces' is 3"), "{error}");
}
