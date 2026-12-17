/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeSet;
use std::sync::Arc;

use golf_core::part::Assembly;
use golf_core::part::Part;
use golf_modelling_api as api;
use golf_transfer::ChangeError;
use golf_transfer::Display;
use golf_transfer::Error;
use golf_transfer::File;
use golf_transfer::Model;
use golf_transfer::Options;
use golf_transfer::PartDisplay;
use golf_transfer::RecordError;
use golf_transfer::ValueError;
use golf_transfer::ViewDisplay;

type Result = std::result::Result<(), Box<dyn std::error::Error>>;

/// Two named uses share the same part, with the second below a translated node.
fn assembly(part: Arc<Part>) -> Assembly {
    let mut assembly = Assembly::new();
    let key = assembly.store_part(part.clone()).expect("complete fixture");
    let root = assembly.root_key();
    let child = assembly
        .add_node(
            root,
            "instance".into(),
            golf_spaces::typed::Isometry::from_raw(golf_spaces::Isometry3::translation(1., 2., 3.))
                .expect("finite fixture placement"),
            None,
        )
        .expect("fixture node");
    for (node, name) in [(root, "first"), (child, "second")] {
        for (body, _) in part.bodies() {
            assembly
                .place_body(
                    node,
                    golf_core::part::PlacedBody {
                        part: key,
                        owner: golf_core::part::Owner::Body(body),
                        name: name.into(),
                        colour: None,
                        placement: golf_spaces::typed::Isometry::identity(),
                    },
                )
                .expect("placed fixture body");
        }
    }
    assembly
}

fn meshed() -> Options {
    Options {
        meshes: Some(golf_core::mesh::Tolerance::new(0.1, 15f64.to_radians())),
    }
}

fn filleted() -> std::result::Result<Arc<Part>, api::ModelError> {
    let mut cuboid = api::Part::cuboid(10., 8., 6., None)?;
    let edges = cuboid.edges();
    Ok({
        cuboid.fillet(&edges[..1], 1.)?;
        cuboid
    }
    .retained_part())
}

#[test]
fn native_transfer_keeps_the_second_owners_face_ids_at_each_use() -> Result {
    use golf_core::part::PlacedBody;
    use golf_core::part::Placement;
    use golf_transfer::Definition;

    let mut pair = api::Part::cuboid(2., 2., 2., None)?;
    let offset = api::Location::translation(10., 0., 0.)?;
    pair.fuse(&api::Part::cuboid(1., 1., 1., Some(&offset))?)?;
    let owner = pair.part().owners().nth(1).expect("the second solid");
    let (second, _) = pair.part().fork_owners(&[owner])?;
    let second = api::Part::from_part(second)?;
    let mut native = Assembly::new();
    let part = native.store_part(pair.retained_part())?;
    let root = native.root_key();
    for (name, placement) in [
        ("first", Placement::identity()),
        ("second", Placement::from_rigid(offset.pose())),
    ] {
        native.place_body(
            root,
            PlacedBody {
                part,
                owner,
                name: name.into(),
                placement,
                colour: None,
            },
        )?;
    }
    let raw = Model::from_assembly(&native, &Options::default())?;
    assert!(raw.layout.is_none());
    assert!(raw.script_uses.is_none());
    let restored = api::AssemblyTransferImport::read(
        &File::Model {
            model: Box::new(raw),
        }
        .to_bytes()?,
    )?;
    assert_eq!(restored.model.parts.len(), 1);
    let [first, second_use] = restored.model.layout.roots.as_slice() else {
        panic!("expected both uses of the second owner");
    };
    let expected = second
        .faces()
        .debug_record_keys()
        .iter()
        .map(ToString::to_string)
        .collect::<BTreeSet<_>>();
    for (placement, name) in [(first, "first"), (second_use, "second")] {
        let Definition::Part(index) = placement.target else {
            panic!("expected a part use");
        };
        assert_eq!(index, 0);
        assert_eq!(placement.name.as_deref(), Some(name));
        let selected = &restored.model.parts[index];
        let bodies = placement
            .bodies
            .as_ref()
            .expect("native owners are explicit")
            .iter()
            .map(|&row| api::ModellingBody::from_chosen_in(row, selected))
            .collect::<api::Result<Vec<_>>>()?;
        let placed = selected.with_only_bodies(&bodies)?;
        assert_eq!(placed.bounding_box()?, second.bounding_box()?);
        let faces = restored.entities[index]
            .iter()
            .filter_map(|row| match row.entity {
                api::EntityHandle::Face(face)
                    if placed
                        .debug_face_by_record_key(&face.debug_record_key())
                        .is_ok() =>
                {
                    Some(&row.file_id)
                }
                _ => None,
            })
            .cloned()
            .collect::<BTreeSet<_>>();
        assert_eq!(faces, expected);
    }
    assert_ne!(first.location, second_use.location);
    Ok(())
}

#[test]
fn a_cone_read_without_an_apex_vertex_is_disjoint_from_a_box_above_it() -> Result {
    let cone = api::Part::cone(
        0.002,
        0.,
        0.004,
        Some(&api::Location::translation(0., 0., 0.002).expect("finite location")),
    )?;
    let (file, _) = golf_transfer::Part::from_part(cone.part(), &Options::default())?;
    let (read, _) = file.to_part()?;
    assert!(
        read.vertices()
            .all(|(_, vertex)| vertex.point_local().z == 0.)
    );
    let mut cone = api::Part::from_part(read)?;
    let block = api::Part::cuboid(
        0.0005,
        0.0005,
        0.0005,
        Some(&api::Location::translation(0., 0., 0.00725).expect("finite location")),
    )?;
    cone.intersect(&block)?;
    assert_eq!(cone.num_faces(), 0);
    Ok(())
}

#[test]
fn shell_closed_flag_must_agree_with_face_uses() -> Result {
    let original = api::Part::cuboid(1., 1., 1., None)?;
    let (mut file, _) = golf_transfer::Part::from_part(original.part(), &Options::default())?;
    file.ownership.bodies[0].bounding.closed = false;
    assert!(matches!(
        file.to_part(),
        Err(Error::Records(RecordError::ClosedFlag))
    ));
    Ok(())
}

#[test]
fn display_round_trips() -> Result {
    let display = Display {
        parts: vec![PartDisplay {
            name: "bracket".into(),
            faint: true,
            hidden: false,
            highlight: vec!["Face(3v1)".into()],
            opaque: true,
        }],
        view: Some(ViewDisplay::Named("front".into())),
        section: vec![[0., 0., 1., 2.]],
        section_ghost: true,
        show_hidden_edges: true,
        frame: vec!["bracket".into()],
        frame_box: Some([0., 1., 2., 3., 4., 5.]),
    };
    let bytes = File::Model {
        model: Box::new(Model {
            display: Some(Box::new(display.clone())),
            ..Model::default()
        }),
    }
    .to_bytes()?;
    let File::Model { model } = File::from_bytes(&bytes)? else {
        return Err("not a model".into());
    };
    assert_eq!(model.display, Some(Box::new(display)));
    Ok(())
}

#[test]
fn model_and_display_fields_keep_their_positions() -> Result {
    let display = Display {
        parts: vec![PartDisplay {
            name: "box".into(),
            hidden: true,
            ..Default::default()
        }],
        view: Some(ViewDisplay::Direction([1., 0., 0.])),
        ..Default::default()
    };
    let assembly = Model::default().assembly;
    let bytes = File::Model {
        model: Box::new(Model {
            display: Some(Box::new(display)),
            assembly: assembly.clone(),
            ..Default::default()
        }),
    }
    .to_bytes()?;
    let expected = (
        "model",
        (
            Vec::<()>::new(),
            Vec::<String>::new(),
            Some((
                vec![("box", false, true, Vec::<String>::new(), false)],
                [1., 0., 0.],
                Vec::<[f64; 4]>::new(),
                false,
                false,
                Vec::<String>::new(),
                None::<[f64; 6]>,
            )),
            &assembly,
            None::<()>,
            None::<()>,
            None::<()>,
        ),
    );
    assert_eq!(&bytes[10..], rmp_serde::to_vec(&expected)?);
    let absent = File::Model {
        model: Box::new(Model {
            assembly: assembly.clone(),
            ..Model::default()
        }),
    }
    .to_bytes()?;
    assert_eq!(
        &absent[10..],
        rmp_serde::to_vec(&(
            "model",
            (
                Vec::<()>::new(),
                Vec::<String>::new(),
                None::<()>,
                &assembly,
                None::<()>,
                None::<()>,
                None::<()>
            )
        ))?
    );
    let change = File::Change {
        change: Box::default(),
    }
    .to_bytes()?;
    assert_eq!(
        &change[10..],
        rmp_serde::to_vec(&("change", (Vec::<()>::new(), None::<()>)))?
    );
    Ok(())
}

#[test]
fn a_model_without_display_reads_none() -> Result {
    let bytes = File::Model {
        model: Box::new(Model::default()),
    }
    .to_bytes()?;
    let File::Model { model } = File::from_bytes(&bytes)? else {
        return Err("not a model".into());
    };
    assert_eq!(model.display, None);
    Ok(())
}

/// Through bytes and back into a part.
fn round_trip(part: &Arc<Part>) -> std::result::Result<(Part, golf_transfer::IdMap), Error> {
    let model = Model::from_assembly(&assembly(part.clone()), &Options::default())?;
    let file = File::from_bytes(
        &File::Model {
            model: Box::new(model),
        }
        .to_bytes()?,
    )?;
    let File::Model { model } = file else {
        panic!("a model was written");
    };
    model.parts[0].to_part()
}

#[test]
fn shared_part_written_once() -> Result {
    let model = Model::from_assembly(
        &assembly(api::Part::cuboid(1., 2., 3., None)?.retained_part()),
        &Options::default(),
    )?;
    assert_eq!(model.parts.len(), 1);
    let tree = model.assembly;
    assert_eq!(tree.leaves.len(), 2);
    assert_eq!(tree.leaves[0].part, tree.leaves[1].part);
    assert_eq!(tree.leaves[0].owner, tree.leaves[1].owner);
    assert_ne!(tree.leaves[0].id, tree.leaves[1].id);
    Ok(())
}

/// A surface and a free curve keep their own depths, and a curve on a plane the depth it was
/// given, through a transfer file.
#[test]
fn depths_round_trip() -> Result {
    use golf_core::geometry as g;
    use golf_core::geometry::Depth;
    let map = golf_core::nurbs::Spline::new(
        golf_core::nurbs::KnotVector::new(vec![0., 0., 2., 2.], 1, false)?,
        vec![golf_spaces::Vector1::new(0.), golf_spaces::Vector1::new(2.)],
        None,
    )?;
    let mapped = g::Curve::Mapped(g::Mapped::new(g::Curve::Line(g::Line::new(2.)?), map)?);
    let extrusion = g::Surface::from(g::Extrusion::new(
        g::Curve::Circle(g::Circle::full(5.)?),
        golf_spaces::Isometry2::IDENTITY,
    )?);
    assert_eq!((mapped.depth(), extrusion.depth()), (1, 1));
    let pcurve = Arc::new(g::Pcurve::new(
        g::Curve::Line(g::Line::new(1.)?),
        golf_spaces::Rigid::IDENTITY,
    ));
    let mut part = Part::new()?;
    part.edit(|operation| {
        let mut batch = operation.batch()?;
        batch.add_free_curve(Arc::new(mapped))?;
        batch.add_surface(Arc::new(extrusion))?;
        let plane = batch.add_surface(Arc::new(g::Surface::Plane(g::Plane)))?;
        batch.add_surface_curve_at_depth(plane, pcurve, 2)?;
        batch.materialize()
    })?;
    let (written, _) = golf_transfer::Part::from_part(&part, &Options::default())?;
    let File::Model { model } = File::from_bytes(
        &File::Model {
            model: Box::new(Model {
                parts: vec![written],
                ..Model::default()
            }),
        }
        .to_bytes()?,
    )?
    else {
        return Err("not a model".into());
    };
    let (restored, _) = model.parts[0].to_part()?;
    let mut surfaces = restored
        .surfaces()
        .map(|(_, surface)| surface.depth())
        .collect::<Vec<_>>();
    surfaces.sort_unstable();
    assert_eq!(surfaces, [0, 1]);
    let mut curves = restored
        .curves()
        .map(|(_, curve)| match curve {
            g::StoredCurve::Free(curve) => ("free", curve.depth()),
            g::StoredCurve::OnSurface { depth, .. } => ("on surface", *depth),
        })
        .collect::<Vec<_>>();
    curves.sort_unstable();
    assert_eq!(curves, [("free", 1), ("on surface", 2)]);
    Ok(())
}

#[test]
fn registered_geometry_survives_without_any_topology() -> Result {
    let mut part = Part::new()?;
    part.edit(|operation| {
        let mut batch = operation.batch()?;
        batch.add_free_curve(Arc::new(golf_core::geometry::Curve::Line(
            golf_core::geometry::Line::new(2.).expect("positive span"),
        )))?;
        batch.add_surface(Arc::new(golf_core::geometry::Surface::Plane(
            golf_core::geometry::Plane,
        )))?;
        batch.materialize()
    })?;
    let (written, _) = golf_transfer::Part::from_part(&part, &Options::default())?;
    let (restored, _) = written.to_part()?;
    assert_eq!(restored.curves().count(), 1);
    assert_eq!(restored.surfaces().count(), 1);
    assert_eq!(restored.bodies().count(), 0);
    Ok(())
}

#[test]
fn a_spiral_curve_reads_back_equal() -> Result {
    let spiral = golf_core::geometry::Curve::helix_tapered(3., 2., 2., 2.5)?;
    assert!(matches!(spiral, golf_core::geometry::Curve::Spiral(_)));
    let mut part = Part::new()?;
    part.edit(|operation| {
        let mut batch = operation.batch()?;
        batch.add_free_curve(Arc::new(spiral.clone()))?;
        batch.materialize()
    })?;
    let (written, _) = golf_transfer::Part::from_part(&part, &Options::default())?;
    let (restored, _) = written.to_part()?;
    let curves = restored
        .curves()
        .map(|(_, curve)| match curve {
            golf_core::geometry::StoredCurve::Free(curve) => Some(&**curve),
            golf_core::geometry::StoredCurve::OnSurface { .. } => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(curves, [Some(&spiral)]);
    Ok(())
}

/// A part with a spiral reads back equal.
#[test]
fn a_spring_along_a_tapered_helix_round_trips() -> Result {
    let path = api::Path::helix_tapered(2., 5., 3., 2., api::Point3::ZERO, api::Vector3::Z)?;
    let start = path.start().expect("a start");
    let spring = api::Sketch::circle(0.4)?
        .moved(&api::Location::translation(start.x, start.y, start.z)?)?
        .sweep(&path)?
        .retained_part();
    let model = Model::from_assembly(&assembly(spring.clone()), &Options::default())?;
    let bytes = File::Model {
        model: Box::new(model.clone()),
    }
    .to_bytes()?;
    let File::Model { model: read } = File::from_bytes(&bytes)? else {
        return Err("not a model".into());
    };
    assert_eq!(*read, model);
    let (restored, _) = read.parts[0].to_part()?;
    assert_eq!(restored.validate(), []);
    // Points within the profile's and the path's ranges.
    let points = |part: &Part| {
        part.surfaces()
            .flat_map(|(_, s)| {
                [(0.5, 1.), (1., 3.)].map(|(u, v)| s.point(golf_core::geometry::UVmm::new(u, v)))
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(points(&restored), points(&spring));
    Ok(())
}

/// The record of the balls of each canal face of `part`.
fn canals(part: &Part) -> Vec<golf_core::geometry::CanalRecord> {
    part.surfaces()
        .filter_map(|(_, s)| match s {
            golf_core::geometry::Surface::Nurbs(n) => n.canal().cloned(),
            _ => None,
        })
        .collect()
}

/// A part with a fillet whose radius follows a quadratic law keeps its canal's record through a
/// transfer file.
#[test]
fn a_canal_fillet_keeps_its_record_through_a_transfer_file() -> Result {
    let mut cuboid = api::Part::cuboid(20., 20., 20., None)?;
    let edges = cuboid.edges();
    cuboid.fillet_law(&edges[..1], &[0., 0., 0., 1., 1., 1.], &[4., 2., 4.])?;
    let part = cuboid.retained_part();
    let written = canals(&part);
    assert_eq!(written.len(), 1);
    let model = Model::from_assembly(&assembly(part.clone()), &Options::default())?;
    let bytes = File::Model {
        model: Box::new(model),
    }
    .to_bytes()?;
    let File::Model { model: read } = File::from_bytes(&bytes)? else {
        return Err("not a model".into());
    };
    let (restored, _) = read.parts[0].to_part()?;
    assert_eq!(restored.validate(), []);
    assert_eq!(canals(&restored), written);
    Ok(())
}

/// A part with a chamfer whose setback follows a law keeps its ruled face's record, and so that the
/// face is the ruled surface between the balls' contacts, through a transfer file.
#[test]
fn a_law_chamfer_keeps_its_ruled_record_through_a_transfer_file() -> Result {
    let mut cuboid = api::Part::cuboid(20., 20., 20., None)?;
    let edges = cuboid.edges();
    cuboid.chamfer_law(&edges[..1], &[0., 0., 0., 1., 1., 1.], &[4., 2., 4.])?;
    let part = cuboid.retained_part();
    let chords = |part: &Part| {
        part.surfaces()
            .filter_map(|(_, s)| match s {
                golf_core::geometry::Surface::Nurbs(n) => {
                    n.canal().map(|record| (record.clone(), n.chords()))
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let written = chords(&part);
    assert_eq!(written.len(), 1);
    assert!(written[0].1, "the chamfer's face is not ruled");
    let model = Model::from_assembly(&assembly(part.clone()), &Options::default())?;
    let bytes = File::Model {
        model: Box::new(model),
    }
    .to_bytes()?;
    let File::Model { model: read } = File::from_bytes(&bytes)? else {
        return Err("not a model".into());
    };
    let (restored, _) = read.parts[0].to_part()?;
    assert_eq!(restored.validate(), []);
    assert_eq!(chords(&restored), written);
    Ok(())
}

#[test]
fn shared_surface_written_once() -> Result {
    let part = filleted()?;
    let keys = part
        .faces()
        .map(|(_, f)| f.surface.key)
        .collect::<BTreeSet<_>>();
    let (written, _) = golf_transfer::Part::from_part(&part, &Options::default())?;
    assert_eq!(written.surfaces.len(), keys.len());
    Ok(())
}

#[test]
fn ids_match_entity_ids() -> Result {
    let part = filleted()?;
    let (written, _) = golf_transfer::Part::from_part(&part, &Options::default())?;
    let want = part
        .faces()
        .map(|(key, _)| api::EntityId::from(key).to_string())
        .collect::<Vec<_>>();
    let got = written
        .faces
        .iter()
        .map(|f| f.id.text("Face"))
        .collect::<Vec<_>>();
    assert_eq!(got, want);
    Ok(())
}

#[test]
fn meshes_follow_faces_and_edges_have_lines() -> Result {
    let part = filleted()?;
    let (written, warnings) = golf_transfer::Part::from_part(&part, &meshed())?;
    assert_eq!(warnings, Vec::<String>::new());
    for face in &written.faces {
        let mesh = face
            .mesh
            .as_ref()
            .expect("every face of a filleted cuboid meshes");
        assert!(!mesh.triangles.is_empty());
        assert!(mesh.normals.len() == mesh.positions.len() || mesh.normals.len() == 1);
    }
    for edge in &written.edges {
        let line = edge.line.as_ref().expect("every edge has a line");
        assert!(line.points.len() >= 2);
    }
    Ok(())
}

#[test]
fn parts_round_trip() -> Result {
    let parts = [
        api::Part::cuboid(10., 8., 6., None)?.retained_part(),
        api::Part::cylinder(3., 7., None)?.retained_part(),
        api::Part::sphere(4., None)?.retained_part(),
        filleted()?,
    ];
    for part in parts {
        let (read, map) = round_trip(&part)?;
        assert_eq!(read.vertices().count(), part.vertices().count());
        assert_eq!(read.edges().count(), part.edges().count());
        assert_eq!(read.shells().count(), part.shells().count());
        assert_eq!(map.faces.len(), part.faces().count());
        for (key, _) in part.faces() {
            let expected = part.face(key)?.area()?;
            let id = golf_transfer::Id::from(key);
            let area = read.face(map.faces[&id][0])?.area()?;
            assert!((area - expected).abs() <= 1e-9 * expected.max(1.));
        }
    }
    Ok(())
}

#[test]
fn bad_index_is_rejected() -> Result {
    let (mut written, _) = golf_transfer::Part::from_part(
        api::Part::cuboid(1., 1., 1., None)?.part(),
        &Options::default(),
    )?;
    written.edges[0].curve = golf_transfer::Reference::Index(999);
    assert!(matches!(written.to_part(), Err(Error::Reference { .. })));
    Ok(())
}

#[test]
fn duplicate_id_is_rejected() -> Result {
    let (mut written, _) = golf_transfer::Part::from_part(
        api::Part::cuboid(1., 1., 1., None)?.part(),
        &Options::default(),
    )?;
    written.faces[1].id = written.faces[0].id;
    assert!(matches!(
        written.to_part(),
        Err(Error::Records(golf_transfer::RecordError::RepeatedId))
    ));
    Ok(())
}

#[test]
fn lofts_sweep_frames_and_helicoids_keep_their_definitions() -> Result {
    use golf_core::geometry as g;
    use golf_spaces::Isometry3;
    use golf_spaces::Vector3;
    let path = g::Placed::new(
        g::Curve::Line(g::Line::new(4.)?),
        golf_spaces::Rigid::IDENTITY,
    );
    let hermite =
        g::HermiteFrame::new(path, &[(g::Umm(0.), Vector3::Y), (g::Umm(4.), Vector3::Y)])?;
    let offset = g::Pcurve::new(
        g::Curve::Nurbs(g::NurbsCurve::new(golf_core::nurbs::Spline::new(
            golf_core::nurbs::KnotVector::new(vec![0., 0., 0., 4., 4., 4.], 2, false)?,
            vec![
                golf_spaces::Point2::new(0., 0.),
                golf_spaces::Point2::new(1., 0.),
                golf_spaces::Point2::new(2., 1.),
            ],
            None,
        )?)?),
        golf_spaces::Rigid::IDENTITY,
    );
    let shifted = g::SweepFrame::shifted(g::SweepFrame::interpolated(hermite.clone()), offset)?;
    let helix = g::Sinusoid::helix(5., 2., 1.)?;
    let span = helix.span();
    let analytic = g::SweepFrame::analytic(
        g::Placed::new(g::Curve::from(helix), golf_spaces::Rigid::IDENTITY),
        Vector3::X,
        g::FrameMode::RotationMinimizing,
    )?;
    // Through the helix's principal normals, turning with its torsion between them.
    let normals = (0..=64)
        .map(|i| {
            let u = g::Umm(span * f64::from(i) / 64.);
            let [_, d, dd] = helix.derivatives::<3>(u);
            let t = d.normalize();
            (u, dd - t * t.dot(dd))
        })
        .collect::<Vec<_>>();
    let frenet = g::HermiteFrame::frenet(
        g::Placed::new(g::Curve::from(helix), golf_spaces::Rigid::IDENTITY),
        &normals,
    )?;
    let profile = g::Pcurve::new(g::Circle::full(0.1)?.into(), golf_spaces::Rigid::IDENTITY);
    let loft = g::Loft::new(
        vec![
            g::LoftSection {
                curve: g::Line::new(2.)?.into(),
                isometry: golf_spaces::Rigid::IDENTITY,
                range: (0., 2.),
            },
            g::LoftSection {
                curve: g::Line::new(3.)?.into(),
                isometry: golf_spaces::Rigid::new(Isometry3::from_parts(
                    Vector3::Z,
                    golf_spaces::Rotation3::IDENTITY,
                ))
                .expect("finite section placement"),
                range: (0., 3.),
            },
        ],
        vec![0., 1.],
        2.,
        false,
        None,
    )?;
    // A flat flank from 4 to 6 out from the axis, two turns rising 1 a turn and moving in.
    let (flank, placed) = g::Line::between(
        &golf_spaces::Point2::new(4., 0.),
        &golf_spaces::Point2::new(6., 0.),
    )?;
    let helicoid = g::Helicoid::new(
        g::Pcurve::new(flank.into(), golf_spaces::Rigid::new(placed)?),
        1. / core::f64::consts::TAU,
        -0.01,
        [0., 2. * core::f64::consts::TAU],
    )?;
    let surfaces = [
        g::Surface::Loft(Box::new(loft)),
        g::Surface::Helicoid(Box::new(helicoid)),
        g::Surface::Sweep(Box::new(g::Sweep::new(
            profile.clone(),
            Arc::new(analytic),
            [g::Umm(0.), g::Umm(span)],
        )?)),
        g::Surface::Sweep(Box::new(g::Sweep::new(
            profile.clone(),
            Arc::new(g::SweepFrame::interpolated(hermite)),
            [g::Umm(0.), g::Umm(4.)],
        )?)),
        g::Surface::Sweep(Box::new(g::Sweep::new(
            profile.clone(),
            Arc::new(g::SweepFrame::interpolated(frenet)),
            [g::Umm(0.), g::Umm(span)],
        )?)),
        g::Surface::Sweep(Box::new(g::Sweep::new(
            profile,
            Arc::new(shifted),
            [g::Umm(0.), g::Umm(4.)],
        )?)),
    ];
    for surface in surfaces {
        let mut operation = golf_core::part::Operation::construction()?;
        let mut batch = operation.batch()?;
        let shape = batch.add_surface(Arc::new(surface.clone()))?;
        let face = batch.add_face(shape, Isometry3::IDENTITY, true, Vec::new(), 1e-6)?;
        let shell = batch.add_shell(vec![face])?;
        batch.add_sheet(shell, None)?;
        batch.materialize()?;
        let (part, _) = operation.commit()?;
        let (written, _) = golf_transfer::Part::from_part(&part, &Options::default())?;
        let (read, _) = written.to_part()?;
        let face = read.faces().next().expect("one face was written").1;
        for uv in [g::UVmm::new(0.01, 0.1), g::UVmm::new(0.02, 0.5)] {
            assert_eq!(face.surface_local().geometry.point(uv), surface.point(uv));
        }
        let file = File::Model {
            model: Box::new(Model {
                parts: vec![written],
                ..Model::default()
            }),
        };
        assert_eq!(File::from_bytes(&file.to_bytes()?)?, file);
    }
    Ok(())
}

#[test]
fn a_flat_face_has_one_normal_and_meshes_come_back_from_the_bytes() -> Result {
    let model = Model::from_assembly(&assembly(filleted()?), &meshed())?;
    let faces = &model.parts[0].faces;
    let one_normal = faces
        .iter()
        .filter(|f| f.mesh.as_ref().is_some_and(|m| m.normals.len() == 1))
        .count();
    // A cuboid with one edge filleted: six flat faces and one round one.
    assert_eq!((faces.len(), one_normal), (7, 6));
    let bytes = File::Model {
        model: Box::new(model.clone()),
    }
    .to_bytes()?;
    assert_eq!(
        File::from_bytes(&bytes)?,
        File::Model {
            model: Box::new(model)
        }
    );
    Ok(())
}

#[test]
fn spherical_voids_must_have_clearance() -> Result {
    let mut block = api::Part::cuboid(40., 40., 40., None)?;
    block.cut(&api::Part::sphere(2., None)?)?;
    block.cut(&api::Part::sphere(
        2.,
        Some(&api::Location::translation(2.81, 0.7, 5.).expect("finite location")),
    )?)?;
    let original = golf_transfer::Part::from_part(block.part(), &Options::default())?.0;
    let shell = &original.ownership.bodies[0].voids[1];
    let golf_transfer::Members::Faces(ids) = &shell.contents else {
        panic!("sphere faces")
    };
    let tangent = (16_f64 - 2.81_f64.powi(2) - 0.7_f64.powi(2)).sqrt();
    for (z, valid) in [
        (5., true),
        (tangent + 0.01, true),
        (tangent, false),
        (-0.93, false),
    ] {
        let mut row = original.clone();
        let mut edges = BTreeSet::new();
        for face in row.faces.iter_mut().filter(|f| ids.contains(&f.id)) {
            face.placement.translation[2] += z - 5.;
            for coedge in face.loops.iter().flatten() {
                if let golf_transfer::Reference::Index(i) = coedge.edge {
                    edges.insert(i);
                }
            }
        }
        let mut vertices = BTreeSet::new();
        for i in edges {
            let edge = &mut row.edges[i as usize];
            edge.placement.translation[2] += z - 5.;
            for end in edge.ends {
                if let golf_transfer::Reference::Index(i) = end {
                    vertices.insert(i);
                }
            }
        }
        for i in vertices {
            row.vertices[i as usize].point[2] += z - 5.;
        }
        match row.to_part() {
            Ok((p, _)) => {
                assert!(valid, "accepted z={z}");
                assert_eq!(p.validate_with_warnings(), (vec![], vec![]));
            }
            Err(e) => {
                assert!(!valid, "z={z}: {e}");
                assert!(format!("{e:?}").contains("ShellContainment"), "{e:?}");
            }
        }
    }
    Ok(())
}

#[test]
fn a_spherical_cavity_needs_clearance_from_each_box_face() -> Result {
    let mut block = api::Part::cuboid(40., 40., 40., None)?;
    block.cut(&api::Part::sphere(
        2.,
        Some(&api::Location::translation(1.27, 0.82, 0.19).expect("finite location")),
    )?)?;
    let original = golf_transfer::Part::from_part(block.part(), &Options::default())?.0;
    let shell = &original.ownership.bodies[0].voids[0];
    let golf_transfer::Members::Faces(ids) = &shell.contents else {
        panic!("spherical void")
    };
    for axis in 0..3 {
        for side in [-1., 1.] {
            for offset in [-0.0001, 0., 0.0001] {
                let mut row = original.clone();
                let face = row
                    .faces
                    .iter_mut()
                    .find(|f| ids.contains(&f.id))
                    .expect("cavity face");
                face.placement.translation[axis] = 20. + side * (18. + offset);
                match row.to_part() {
                    Ok((p, _)) => {
                        assert!(
                            offset < 0.,
                            "accepted axis {axis}, side {side}, offset {offset}"
                        );
                        assert_eq!(p.validate_with_warnings(), (vec![], vec![]));
                    }
                    Err(error) => {
                        assert!(offset >= 0.);
                        assert!(
                            format!("{error:?}").contains("ShellContainment"),
                            "{error:?}"
                        );
                    }
                }
            }
        }
    }
    Ok(())
}

#[test]
fn unresolved_boundary_distance_warns_with_both_shells() -> Result {
    let mut block = api::Part::cuboid(40., 40., 40., None)?;
    block.cut(&api::Part::cylinder(
        2.,
        8.,
        Some(&api::Location::translation(0., 0., -4.).expect("finite location")),
    )?)?;
    block.cut(&api::Part::sphere(
        1.,
        Some(&api::Location::translation(2.8, 2.8, 0.).expect("finite location")),
    )?)?;
    let p = block.part();
    let body = p.bodies().next().expect("box with two voids").1;
    assert_eq!(
        p.validate_with_warnings(),
        (
            vec![],
            vec![golf_core::part::ValidationWarning::Boundary(
                body.voids[0],
                body.voids[1]
            )]
        )
    );
    Ok(())
}

#[test]
fn shell_bounds_enclose_a_narrow_nurbs_peak() -> Result {
    use golf_transfer::geometry::Knots;
    use golf_transfer::geometry::SurfaceRecord;
    use golf_transfer::geometry::WeightedPoint;
    let mut block = api::Part::cuboid(40., 40., 40., None)?;
    block.cut(&api::Part::cuboid(
        10.,
        10.,
        4.,
        Some(&api::Location::translation(0., 0., 17.).expect("finite location")),
    )?)?;
    let original = golf_transfer::Part::from_part(block.part(), &Options::default())?.0;
    let axis = [0., 4.9, 5., 5.1, 10.];
    let knots = Knots {
        values: vec![0., 0., 4.9, 5., 5.1, 10., 10.],
        degree: 1,
        closed: false,
    };
    for height in [0., 0.75, 1., 1.25] {
        let mut row = original.clone();
        let roof = row.faces.last_mut().expect("cavity roof");
        assert_eq!(roof.placement.translation[2], 39.);
        let golf_transfer::Reference::Index(i) = roof.surface else {
            panic!("surface index")
        };
        roof.mesh = None;
        row.surfaces[i as usize].surface = SurfaceRecord::Nurbs {
            u: knots.clone(),
            v: knots.clone(),
            net: axis
                .iter()
                .flat_map(|&x| {
                    axis.iter().map(move |&y| WeightedPoint {
                        weighted: vec![x, y, if x == 5. && y == 5. { height } else { 0. }],
                        weight: 1.,
                    })
                })
                .collect(),
        };
        match row.to_part() {
            Ok((p, _)) => {
                check_face_certificates(&p)?;
                let (issues, warnings) = p.validate_with_warnings();
                assert!(issues.is_empty());
                assert_eq!(!warnings.is_empty(), height >= 1., "roof height {height}");
            }
            Err(error) => assert!(
                height >= 1. && format!("{error:?}").contains("ShellContainment"),
                "{error}"
            ),
        }
    }
    Ok(())
}

#[test]
fn shell_pruning_respects_cavity_face_tolerances() -> Result {
    for gap in [0.0004, 0.002] {
        let mut block = api::Part::cuboid(40., 40., 40., None)?;
        for x in [-1. - gap / 2., 1. + gap / 2.] {
            block.cut(&api::Part::cuboid(
                2.,
                2.,
                2.,
                Some(&api::Location::translation(x, 0., 0.).expect("finite location")),
            )?)?;
        }
        let mut row = golf_transfer::Part::from_part(block.part(), &Options::default())?.0;
        for face in &mut row.faces[6..] {
            face.tolerance = 0.001;
        }
        match row.to_part() {
            Ok((p, _)) => assert_eq!(!p.validate_with_warnings().1.is_empty(), gap < 0.001),
            Err(error) => assert!(
                gap < 0.001 && format!("{error:?}").contains("ShellContainment"),
                "{error}"
            ),
        }
    }
    Ok(())
}

#[test]
fn planar_trim_enclosure_includes_the_edge_tolerance() -> Result {
    use golf_core::geometry::Circle;
    use golf_core::geometry::Curve;
    use golf_core::geometry::FaceDomain;
    use golf_core::geometry::StoredCurve;
    use golf_core::geometry::Surface;
    let mut plate = api::Part::cuboid(10., 10., 2., None)?;
    let cylinder = api::Part::cylinder(
        2.,
        10.,
        Some(&api::Location::translation(0., 0., -5.).expect("finite location")),
    )?;
    plate.cut(&cylinder)?;
    let mut plane = plate
        .part()
        .faces()
        .find(|(_, f)| f.loops().len() == 2)
        .expect("plane with a hole")
        .1
        .clone();
    let side = cylinder
        .part()
        .faces()
        .find(|(_, f)| matches!(f.surface_local().as_geometry(), Surface::Cylinder(_)))
        .expect("cylindrical wall")
        .1;
    let domain = plane.uncached().domain()?;
    let FaceDomain::Parametric(d) = domain.as_ref() else {
        panic!("planar domain")
    };
    let (index, inner) = plane
        .loops
        .iter_mut()
        .enumerate()
        .find(|(_, l)| l.len() == 1)
        .expect("circular hole");
    let coedge = &mut inner[0];
    coedge.pcurve = Some(Arc::new(d.domain.loops()[index].coedges[0].pcurve.clone()));
    let edge = Arc::make_mut(&mut coedge.edge.pointer);
    let (_, pose) = edge.curve_local().as_free().expect("circular edge");
    edge.placement_local = pose;
    edge.curve.pointer = Arc::new(StoredCurve::Free(Arc::new(Curve::Circle(Circle::full(
        2.0001,
    )?))));
    edge.tolerance = 0.001;
    assert_eq!(
        plane
            .uncached()
            .radially_separated_from_local(&side.uncached(), 1e-7),
        Some(false)
    );
    Ok(())
}

#[test]
fn a_rotated_loopless_torus_has_a_certified_wall_clearance() -> Result {
    let mut block = api::Part::cuboid(40., 40., 40., None)?;
    block.cut(&api::Part::torus(6., 2., None)?)?;
    let mut row = golf_transfer::Part::from_part(block.part(), &Options::default())?.0;
    let torus = row.faces.last_mut().expect("cavity wall");
    assert!(torus.loops.is_empty());
    let angle = 0.8;
    let (sin, cos) = golf_spaces::real::sin_cos(angle / 2.);
    torus.placement.rotation = [0., sin, 0., cos];
    torus.placement.translation[0] = 20. - (6. * golf_spaces::real::cos(angle) + 2.) - 0.0001;
    assert_eq!(row.to_part()?.0.validate_with_warnings(), (vec![], vec![]));
    Ok(())
}

fn id(index: u32, version: u32) -> golf_transfer::Id {
    golf_transfer::Id { index, version }
}

fn translation(translation: [f64; 3]) -> golf_transfer::geometry::Transform {
    golf_transfer::geometry::Transform {
        translation,
        rotation: [0., 0., 0., 1.],
    }
}

/// The rows of a part with one face, on the part's one surface.
struct Rows {
    curves: Vec<golf_transfer::CurveEntry>,
    surface: golf_transfer::geometry::SurfaceRecord,
    vertices: Vec<golf_transfer::Vertex>,
    edges: Vec<golf_transfer::Edge>,
    placement: golf_transfer::geometry::Transform,
    same_sense: bool,
    loops: Vec<Vec<golf_transfer::Coedge>>,
}

impl Rows {
    /// The part, with its face's shell owned by a body when `closed` and by a sheet otherwise.
    fn part(self, closed: bool) -> golf_transfer::Part {
        let face = id(1, 1);
        let shell = golf_transfer::OwnedShell {
            id: id(1, 1),
            contents: golf_transfer::Members::Faces(vec![face]),
            closed,
        };
        let (bodies, sheets_and_wireframes) = if closed {
            let body = golf_transfer::Body {
                id: id(1, 1),
                first_key: id(1, 1),
                placement: translation([0.; 3]),
                colour: None,
                bounding: shell,
                voids: Vec::new(),
            };
            (vec![body], Vec::new())
        } else {
            let sheet = golf_transfer::SheetOrWireframe {
                kind: golf_transfer::ShellOwner::Sheet,
                id: id(1, 1),
                first_key: id(1, 1),
                placement: translation([0.; 3]),
                colour: None,
                shell,
            };
            (Vec::new(), vec![sheet])
        };
        golf_transfer::Part {
            curves: self.curves,
            surfaces: vec![golf_transfer::SurfaceEntry {
                id: id(1, 1),
                surface: self.surface,
            }],
            vertices: self.vertices,
            edges: self.edges,
            faces: vec![golf_transfer::Face {
                id: face,
                surface: golf_transfer::Reference::Index(0),
                placement: self.placement,
                same_sense: self.same_sense,
                loops: self.loops,
                tolerance: 1e-7,
                maximum: false,
                colour: None,
                mesh: None,
                mesh_warning: None,
            }],
            colour: None,
            name: None,
            ownership: golf_transfer::Ownership {
                part: golf_transfer::PartRevision::file_local(1),
                bodies,
                sheets_and_wireframes,
                product: None,
            },
            marks: Vec::new(),
            threads: Vec::new(),
            face_notes: Vec::new(),
            program: None,
        }
    }
}

/// A sheet: a disk on the plane z = -0.5, bounded by one closed edge that starts at `start` and
/// whose curve on the plane is `boundary` over `[0, span]`.
fn disk(
    boundary: golf_transfer::geometry::CurveRecord,
    span: f64,
    start: [f64; 2],
) -> golf_transfer::Part {
    use golf_transfer::Reference::Index;
    Rows {
        curves: vec![golf_transfer::CurveEntry {
            id: id(1, 1),
            curve: golf_transfer::geometry::StoredCurveRecord::OnSurface {
                surface: Index(0),
                pcurve: golf_transfer::geometry::PcurveRecord {
                    curve: boundary,
                    translation: [0., 0.],
                    rotation: [1., 0.],
                    origin: 0.,
                },
                depth: 1,
                free: None,
            },
        }],
        surface: golf_transfer::geometry::SurfaceRecord::Plane,
        vertices: vec![golf_transfer::Vertex {
            id: id(1, 1),
            point: [start[0], start[1], -0.5],
            tolerance: 1e-7,
            maximum: false,
        }],
        edges: vec![golf_transfer::Edge {
            id: id(1, 1),
            curve: Index(0),
            placement: translation([0., 0., -0.5]),
            range: [0., span],
            ends: [Index(0), Index(0)],
            tolerance: 1e-7,
            maximum: false,
            line: None,
        }],
        placement: translation([0., 0., -0.5]),
        same_sense: false,
        loops: vec![vec![golf_transfer::Coedge {
            edge: Index(0),
            reversed: true,
            pcurve: None,
        }]],
    }
    .part(false)
}

/// A unit circle reparametrised by an angle map, as a disk.
fn mapped_disk() -> golf_transfer::Part {
    use golf_transfer::geometry::CurveRecord;
    use golf_transfer::geometry::MapRecord;
    use golf_transfer::geometry::PieceRecord;
    let piece = |a, b, c| PieceRecord {
        offset: 0.,
        a,
        b,
        c,
    };
    let boundary = CurveRecord::Mapped {
        shape: Box::new(CurveRecord::Circle {
            radius: 1.,
            arc: std::f64::consts::TAU,
        }),
        map: MapRecord::Angle {
            scale: 1.,
            breaks: vec![0., 1., 2.],
            pieces: vec![piece(0.5, 0.25, -3.), piece(1., -0.5, 0.)],
        },
    };
    disk(boundary, 2., [1., 0.])
}

/// A unit circle as a sinusoid of frequency 1e-180, a parameter scale the reader refuses, as a
/// disk.
fn sinusoid_disk() -> golf_transfer::Part {
    let (sin, cos) = (0.0980171403295606, 0.9951847266721969);
    let span = 6.283185307179586e180;
    let boundary = golf_transfer::geometry::CurveRecord::Sinusoid {
        d: vec![0., 0.],
        a: vec![cos, sin],
        b: vec![-sin, cos],
        omega: 1e-180,
        span,
    };
    disk(boundary, span, [cos, sin])
}

/// A solid sphere of radius 100 whose face is turned half a turn about z by a quaternion with
/// the length a single precision unit quaternion can have.
fn rounded_sphere() -> golf_transfer::Part {
    Rows {
        curves: Vec::new(),
        surface: golf_transfer::geometry::SurfaceRecord::Sphere { radius: 100. },
        vertices: Vec::new(),
        edges: Vec::new(),
        placement: golf_transfer::geometry::Transform {
            translation: [0.; 3],
            rotation: [0., 0., 1.0000002, 0.],
        },
        same_sense: true,
        loops: Vec::new(),
    }
    .part(true)
}

/// A cylinder of radius 2.5 and height 8 with a cubic cavity of side 2 about the origin. The trim
/// of the cavity's floor along its edge from (-1, -1, -1) to (1, -1, -1) has a spike that reaches
/// past the cylinder's wall.
fn radial_cavity() -> std::result::Result<golf_transfer::Part, Box<dyn std::error::Error>> {
    use golf_transfer::Reference;
    use golf_transfer::geometry::CurveRecord;
    use golf_transfer::geometry::Knots;
    use golf_transfer::geometry::PcurveRecord;
    use golf_transfer::geometry::StoredCurveRecord;
    use golf_transfer::geometry::WeightedPoint;
    let mut solid = api::Part::cylinder(2.5, 8., None)?;
    solid.cut(&api::Part::cuboid(2., 2., 2., None)?)?;
    let (mut row, _) = golf_transfer::Part::from_part(solid.part(), &Options::default())?;
    // The records in the part's frame: the body's placement is a translation, moved onto them.
    let body = &mut row.ownership.bodies[0];
    assert_eq!(body.placement.rotation, [0., 0., 0., 1.]);
    let shift = std::mem::replace(&mut body.placement, translation([0.; 3])).translation;
    let points = row
        .vertices
        .iter_mut()
        .map(|v| &mut v.point)
        .chain(row.edges.iter_mut().map(|e| &mut e.placement.translation))
        .chain(row.faces.iter_mut().map(|f| &mut f.placement.translation));
    for point in points {
        (0..3).for_each(|i| point[i] += shift[i]);
    }
    let index = |r: Reference| match r {
        Reference::Index(i) => i as usize,
        Reference::Id { .. } => panic!("a whole part refers to records by index"),
    };
    let near = |vertex: &golf_transfer::Vertex, point: [f64; 3]| {
        (0..3).all(|i| (vertex.point[i] - point[i]).abs() <= vertex.tolerance)
    };
    let corner = |point: [f64; 3]| {
        row.vertices
            .iter()
            .position(|v| near(v, point))
            .expect("a corner of the cavity")
    };
    let (start, end) = (corner([-1., -1., -1.]), corner([1., -1., -1.]));
    let floor = row
        .faces
        .iter()
        .position(|f| {
            f.loops.iter().flatten().all(|c| {
                row.edges[index(c.edge)]
                    .ends
                    .iter()
                    .map(|&v| &row.vertices[index(v)])
                    .all(|v| (v.point[2] + 1.).abs() <= v.tolerance)
            })
        })
        .expect("the cavity's floor");
    let floor_edges = row.faces[floor]
        .loops
        .iter()
        .flatten()
        .map(|c| index(c.edge))
        .collect::<Vec<_>>();
    // Each edge of the floor on a new free line of length 2 along x or y, the one along y = -1
    // from `start` to `end`, so the floor's trims follow their parameters.
    let mut trims = std::collections::HashMap::new();
    for &edge in &floor_edges {
        let mut ends = row.edges[edge].ends.map(index);
        let flipped = ends == [end, start];
        if flipped {
            ends = [start, end];
        }
        let [from, to] = ends.map(|v| row.vertices[v].point);
        let direction = [(to[0] - from[0]) / 2., (to[1] - from[1]) / 2.];
        let half = std::f64::consts::FRAC_1_SQRT_2;
        let rotation = match direction {
            [1., 0.] => [0., 0., 0., 1.],
            [0., 1.] => [0., 0., half, half],
            [-1., 0.] => [0., 0., 1., 0.],
            [0., -1.] => [0., 0., -half, half],
            _ => panic!("a floor edge of length 2 along x or y"),
        };
        let line = u32::try_from(row.curves.len())?;
        row.curves.push(golf_transfer::CurveEntry {
            id: id(line + 1, 1),
            curve: StoredCurveRecord::Free {
                curve: CurveRecord::Line { length: 2. },
            },
        });
        let row_edge = &mut row.edges[edge];
        row_edge.curve = Reference::Index(line);
        row_edge.placement = golf_transfer::geometry::Transform {
            translation: from,
            rotation,
        };
        row_edge.range = [0., 2.];
        row_edge.ends = ends.map(|v| Reference::Index(v as u32));
        for coedge in row
            .faces
            .iter_mut()
            .flat_map(|f| f.loops.iter_mut().flatten())
        {
            if index(coedge.edge) == edge {
                coedge.reversed ^= flipped;
                coedge.pcurve = None;
            }
        }
        let curve = if ends == [start, end] {
            let point = |u: f64, v: f64| WeightedPoint {
                weighted: vec![u, v],
                weight: 1.,
            };
            CurveRecord::Nurbs {
                knots: Knots {
                    values: vec![0., 0., 0.771, 0.772, 0.773, 2., 2.],
                    degree: 1,
                    closed: false,
                },
                points: vec![
                    point(0., 0.),
                    point(0.771, 0.),
                    point(0.772, -2.),
                    point(0.773, 0.),
                    point(2., 0.),
                ],
            }
        } else {
            CurveRecord::Line { length: 2. }
        };
        let pcurve = PcurveRecord {
            curve,
            translation: [from[0] + 1., from[1] + 1.],
            rotation: direction,
            origin: 0.,
        };
        trims.insert(edge, pcurve);
    }
    // The floor on the plane z = -1 with its origin at (-1, -1, -1), facing the same way.
    let face = &mut row.faces[floor];
    let [x, y, _, _] = face.placement.rotation;
    let normal_z = 1. - 2. * (x * x + y * y);
    face.same_sense = (normal_z > 0.) == face.same_sense;
    face.placement = translation([-1., -1., -1.]);
    for coedge in face.loops.iter_mut().flatten() {
        coedge.pcurve = trims.remove(&index(coedge.edge));
    }
    Ok(row)
}

#[test]
fn mapped_and_coordinate_trims_stay_in_the_face_certificate() -> Result {
    use golf_transfer::geometry::CurveRecord;
    use golf_transfer::geometry::Knots;
    use golf_transfer::geometry::MapRecord;
    use golf_transfer::geometry::StoredCurveRecord;
    use golf_transfer::geometry::WeightedPoint;
    let mut disk = mapped_disk();
    for (u, expected_x) in [(0.8, -15. / 17.), (0.801, 3.)] {
        if u != 0.8 {
            let StoredCurveRecord::OnSurface { pcurve, .. } = &mut disk.curves[0].curve else {
                panic!("on-surface edge")
            };
            // A closed polygon with an outward point between two nearby interior knots.
            let scalar = |values: [f64; 7]| MapRecord::Nurbs {
                knots: Knots {
                    values: vec![0., 0., 0.5, 0.8, 0.801, 0.802, 1.5, 2., 2.],
                    degree: 1,
                    closed: false,
                },
                points: values
                    .into_iter()
                    .map(|v| WeightedPoint {
                        weighted: vec![v],
                        weight: 1.,
                    })
                    .collect(),
            };
            pcurve.curve = CurveRecord::Coordinates {
                maps: vec![
                    scalar([1., 1., 1., 3., 1., -1., 1.]),
                    scalar([0., 1., 2., 2.1, 2.2, 1., 0.]),
                ],
            };
        }
        let (part, _) = disk.to_part()?;
        let face = part.faces().next().expect("sheet face").1;
        let point = face.loops()[0][0]
            .edge
            .curve_local()
            .point(golf_core::geometry::Umm(u));
        if u == 0.8 {
            const TRIG_ROUNDING: f64 = 128. * f64::EPSILON;
            assert!((point.x - expected_x).abs() < TRIG_ROUNDING, "{point:?}");
        } else {
            assert_eq!(point.x, 3.);
        }
        let q = face.uncached();
        let (lo, hi) = q.enclosing_parameter_box().expect("bounded trim");
        let bounds = q.enclosing_bounds_local().expect("bounded support");
        for i in 0..2 {
            assert!(lo[i] <= point[i] && point[i] <= hi[i]);
        }
        for i in 0..3 {
            assert!(bounds.min[i] <= point[i] && point[i] <= bounds.max[i]);
        }
    }
    Ok(())
}

fn in_part_frame(solid: api::Part) -> std::result::Result<Part, golf_core::part::OperationError> {
    let (mut part, _) = solid.part().fork()?;
    part.edit(|op| op.express_in_frame(golf_core::geometry::BodyPlacement::identity()))?;
    Ok(part)
}

#[test]
fn a_plane_containing_the_axis_has_zero_minimum_radius() -> Result {
    let block = in_part_frame(api::Part::cuboid(10., 10., 2., None)?)?;
    let cylinder = in_part_frame(api::Part::cylinder(1., 10., None)?)?;
    let side = cylinder
        .faces()
        .find(|(_, f)| {
            matches!(
                f.surface_local().as_geometry(),
                golf_core::geometry::Surface::Cylinder(_)
            )
        })
        .expect("cylinder wall")
        .1;
    let top = block
        .faces()
        .find(|(_, f)| {
            f.surface_local().isometry.translation().z == 1.
                && f.surface_local()
                    .isometry
                    .transform_vector(golf_spaces::Vector3::Z)
                    .z
                    .abs()
                    == 1.
        })
        .expect("box cap")
        .1;
    assert_eq!(
        top.uncached()
            .radially_separated_from_local(&side.uncached(), 1e-7),
        Some(false)
    );
    Ok(())
}

#[test]
fn certified_boxes_contain_edges_and_surface_points_of_fixture_solids() -> Result {
    let mut plate = api::Part::cuboid(10., 10., 5., None)?;
    plate.cut(&api::Part::cylinder(2., 20., None)?)?;
    check_face_certificates(plate.part())?;
    let mut random = samples();
    for _ in 0..8 {
        let pose = (api::Location::translation(random(), random(), random())
            .expect("finite location")
            * api::Location::rotation(360. * random(), 360. * random(), 360. * random())
                .expect("finite location"))?;
        for solid in [
            api::Part::cuboid(1., 2., 3., Some(&pose))?,
            api::Part::cylinder(2., 5., Some(&pose))?,
            api::Part::cone(2., 1., 5., Some(&pose))?,
            api::Part::sphere(3., Some(&pose))?,
            api::Part::torus(6., 2., Some(&pose))?,
        ] {
            check_face_certificates(solid.part())?;
        }
    }
    Ok(())
}

fn check_face_certificates(part: &golf_core::part::Part) -> Result {
    const EDGE_STEPS: u32 = 32;
    const GRID_STEPS: u32 = 12;
    let mut certified = 0;
    for (_, face) in part.faces() {
        let q = face.uncached();
        let Some(bounds) = q.enclosing_bounds_local() else {
            continue;
        };
        certified += 1;
        let check = |p: golf_spaces::Point3| {
            assert_eq!(bounds.gap(&p), 0., "{p:?} escapes {bounds:?}");
        };
        for edge in face.loops().iter().flatten().map(|c| &c.edge) {
            for i in 0..=EDGE_STEPS {
                check(
                    edge.curve_local()
                        .point_at_share(edge.range(), f64::from(i) / f64::from(EDGE_STEPS)),
                );
            }
        }
        if let golf_core::geometry::FaceDomain::Parametric(d) = q.domain()?.as_ref() {
            for trim in d
                .domain
                .loops()
                .iter()
                .flat_map(|boundary| &boundary.coedges)
            {
                let (lo, hi) = trim.ends();
                for i in 0..=EDGE_STEPS {
                    let u = lo.0 + (hi.0 - lo.0) * f64::from(i) / f64::from(EDGE_STEPS);
                    check(
                        face.surface_local()
                            .point(trim.pcurve.point(golf_core::geometry::Umm(u))),
                    );
                }
            }
        }
        let (lo, hi) = q.parameter_box()?.unwrap_or((
            golf_spaces::Point2::splat(-20.),
            golf_spaces::Point2::splat(20.),
        ));
        // Only points inside the face by more than its tolerance: `holds` also takes the band of that
        // width outside the trim, which is not on the face.
        let domain = q.domain()?;
        let inside = |uv: golf_core::geometry::UVmm| match domain.as_ref() {
            golf_core::geometry::FaceDomain::Parametric(d) => {
                Ok(d.domain.locate(uv, face.tolerance()) == golf_core::geometry::Location::Inside)
            }
            golf_core::geometry::FaceDomain::Facets(_) => q.holds(uv),
        };
        let mut samples = 0;
        for i in 0..=GRID_STEPS {
            for j in 0..=GRID_STEPS {
                let uv = golf_core::geometry::UVmm(golf_spaces::Point2::new(
                    lo.x + (hi.x - lo.x) * f64::from(i) / f64::from(GRID_STEPS),
                    lo.y + (hi.y - lo.y) * f64::from(j) / f64::from(GRID_STEPS),
                ));
                if inside(uv)? {
                    check(face.surface_local().point(uv));
                    samples += 1;
                }
            }
        }
        assert!(samples > 0);
    }
    assert!(certified > 0);
    Ok(())
}

// Repeatable poses and parameter scales for the containment properties.
fn samples() -> impl FnMut() -> f64 {
    let mut state = 0x219bb3cd_u32;
    move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        f64::from(state) / f64::from(u32::MAX)
    }
}

#[test]
fn sinusoid_parameter_scales_preserve_the_disk_certificate() -> Result {
    use std::f64::consts::PI;
    use std::f64::consts::TAU;

    use golf_transfer::geometry::CurveRecord;
    use golf_transfer::geometry::StoredCurveRecord;
    let row = &mut sinusoid_disk();
    assert!(matches!(
        row.to_part(),
        Err(Error::Value(ValueError::SinusoidScale))
    ));
    let mut random = samples();
    for frequency in (0..12).map(|_| golf_spaces::real::powf(10., 24. * random() - 12.)) {
        let StoredCurveRecord::OnSurface { pcurve, .. } = &mut row.curves[0].curve else {
            panic!("on-surface curve")
        };
        pcurve.rotation = [1.0000002, 0.];
        let CurveRecord::Sinusoid { omega, span, .. } = &mut pcurve.curve else {
            panic!("sinusoid")
        };
        *omega = frequency;
        *span = TAU / frequency;
        row.edges[0].range = [0., *span];
        let (part, _) = row.to_part()?;
        let face = part.faces().next().expect("disk").1;
        let bounds = face
            .uncached()
            .enclosing_bounds_local()
            .expect("sinusoid enclosure");
        let edge = &face.loops()[0][0].edge;
        let direction = edge
            .curve_local()
            .point(golf_core::geometry::Umm(0.))
            .truncate();
        const UNIT_ROUNDING: f64 = 4. * f64::EPSILON;
        assert!((direction.length() - 1.).abs() <= UNIT_ROUNDING);
        for theta in (0..=64)
            .map(|i| TAU * f64::from(i) / 64.)
            .chain([TAU - PI / 32.])
        {
            assert_eq!(
                bounds.gap(
                    &edge
                        .curve_local()
                        .point(golf_core::geometry::Umm(theta / frequency))
                ),
                0.
            );
        }
    }
    Ok(())
}

#[test]
fn imported_sphere_rotation_preserves_its_radius() -> Result {
    let (part, _) = rounded_sphere().to_part()?;
    let face = part.faces().next().expect("sphere").1;
    let p = face
        .surface_local()
        .point(golf_core::geometry::UVmm(golf_spaces::Point2::ZERO));
    assert_eq!(p.x, -100.);
    assert_eq!(
        face.uncached()
            .enclosing_bounds_local()
            .expect("sphere support")
            .gap(&p),
        0.
    );
    check_face_certificates(&part)
}

#[test]
fn a_cavity_whose_explicit_trim_reaches_the_outer_wall_is_rejected() -> Result {
    use golf_core::geometry::FaceDomain;
    use golf_core::geometry::Surface;
    use golf_core::geometry::Umm;
    let cavity = radial_cavity()?;
    assert!(matches!(
        cavity.to_part(),
        Err(Error::Issues(issues))
            if matches!(issues.as_slice(), [golf_core::part::Issue::ShellContainment { .. }])
    ));
    // Inspect both shells independently: the cavity crosses its enclosing body's wall.
    let mut separate = cavity.clone();
    let ownership = &mut separate.ownership;
    assert_eq!(ownership.bodies.len(), 1);
    assert_eq!(ownership.bodies[0].voids.len(), 1);
    let mut cavity = ownership.bodies[0].clone();
    cavity.bounding = ownership.bodies[0].voids.remove(0);
    cavity.voids.clear();
    cavity.id.index += 1;
    cavity.first_key = cavity.id;
    let golf_transfer::Members::Faces(faces) = &cavity.bounding.contents else {
        panic!("cavity faces")
    };
    separate
        .faces
        .iter_mut()
        .filter(|f| faces.contains(&f.id))
        .for_each(|f| {
            f.same_sense = !f.same_sense;
        });
    ownership.bodies.push(cavity);
    let (part, _) = separate.to_part()?;
    let cap = part
        .faces()
        .find(|(_, f)| {
            f.loops().iter().flatten().any(|c| {
                c.pcurve
                    .as_deref()
                    .is_some_and(|p| matches!(p.curve(), golf_core::geometry::Curve::Nurbs(_)))
            })
        })
        .expect("cavity floor, with the trim of nurbs")
        .1;
    let wall = part
        .faces()
        .find(|(_, f)| matches!(f.surface_local().as_geometry(), Surface::Cylinder(_)))
        .expect("outer wall")
        .1;
    let q = cap.uncached();
    let domain = q.domain()?;
    let FaceDomain::Parametric(d) = domain.as_ref() else {
        panic!("trim")
    };
    let trim = d.domain.loops()[0]
        .coedges
        .iter()
        .find(|e| matches!(e.pcurve.curve(), golf_core::geometry::Curve::Nurbs(_)))
        .expect("nurbs trim");
    let radius = |t| {
        let xyz = cap.surface_local().point(trim.pcurve.point(Umm(t)));
        (golf_spaces::real::hypot(xyz.x, xyz.y), xyz)
    };
    let (mut a, mut b) = (0.771, 0.772);
    assert!(radius(a).0 < 2.5 && radius(b).0 > 2.5);
    for _ in 0..48 {
        let m = (a + b) / 2.;
        if radius(m).0 < 2.5 { a = m } else { b = m }
    }
    let (r, point) = radius(b);
    let cert = q.radially_separated_from_local(&wall.uncached(), 1e-7);
    let bounds = q.enclosing_bounds_local().expect("planar support");
    assert_eq!(bounds.gap(&point), 0.);
    for i in 0..=64 {
        let u = 0.771 + 0.002 * f64::from(i) / 64.;
        assert_eq!(
            bounds.gap(&cap.surface_local().point(trim.pcurve.point(Umm(u)))),
            0.
        );
    }
    const BISECTION_ROUNDING: f64 = 1e-10;
    assert!((r - 2.5).abs() < BISECTION_ROUNDING);
    let on_wall = wall
        .uncached()
        .foot_local(point)?
        .expect("trim meets the bounded wall");
    assert!(on_wall.distance(point) < BISECTION_ROUNDING);
    assert_ne!(cert, Some(true));
    Ok(())
}

#[test]
fn radial_clearance_accounts_for_the_placement_magnitude() -> Result {
    let side = |solid: api::Part| {
        in_part_frame(solid)
            .expect("finite test frame")
            .faces()
            .find(|(_, face)| {
                matches!(
                    face.surface_local().as_geometry(),
                    golf_core::geometry::Surface::Cylinder(_)
                )
            })
            .expect("cylinder side")
            .1
            .clone()
    };
    for x in [0., 1e11] {
        let pose = api::Location::translation(x, 0., 0.).expect("finite location");
        let first = side(api::Part::cylinder(2., 4., Some(&pose))?);
        let second = side(api::Part::cylinder(2.00001, 4., Some(&pose))?);
        assert_eq!(
            first
                .uncached()
                .radially_separated_from_local(&second.uncached(), golf_core::part::BASE_TOLERANCE),
            Some(x == 0.)
        );
    }
    Ok(())
}

fn single_precision_pose() -> golf_spaces::Isometry3 {
    let (sin, cos) = golf_spaces::real::sin_cos(4_f64.to_radians());
    let q =
        golf_spaces::Rotation3::from_array([0., 0., f64::from(sin as f32), f64::from(cos as f32)]);
    golf_spaces::Isometry3::from_parts(golf_spaces::Vector3::ZERO, q)
}

#[test]
fn sphere_with_single_precision_rotation_stays_inside_its_certificate() -> Result {
    let sphere = api::Part::sphere(
        100.,
        Some(&api::Location::from_pose(single_precision_pose()).expect("finite location")),
    )?;
    let face = sphere.part().faces().next().expect("sphere").1;
    let pole = face
        .surface_local()
        .point(golf_core::geometry::UVmm(golf_spaces::Point2::new(
            0.,
            100. * std::f64::consts::FRAC_PI_2,
        )));
    let bounds = face
        .uncached()
        .enclosing_bounds_local()
        .expect("sphere certificate");
    assert_eq!(bounds.gap(&pole), 0.);
    let moved = face.moved_local(
        golf_spaces::Rigid::new(single_precision_pose())?,
        face.loops.clone(),
    );
    assert_ne!(*moved.placement_local.raw(), single_precision_pose());
    assert_eq!(
        *moved.placement_local.raw(),
        *golf_spaces::Rigid::new(single_precision_pose())?.raw()
    );
    Ok(())
}

#[test]
fn reopened_rename_applies_to_the_original_single_precision_source() -> Result {
    let opts = Options::default();
    let pose = single_precision_pose();
    let mut original = Assembly::new();
    original.set_node_metadata(
        original.root_key(),
        "Frame".into(),
        golf_spaces::typed::Isometry::from_raw(pose).expect("finite fixture placement"),
        None,
    )?;
    let mut saved = Model::from_assembly(&original, &opts)?;
    let node = &mut saved.assembly.nodes[0];
    assert_ne!(node.placement.rotation, pose.rotation.to_array());
    // Files saved before native placements were normalized contain the caller's components.
    node.placement.rotation = pose.rotation.to_array();
    let bytes = File::Model {
        model: Box::new(saved),
    }
    .to_bytes()?;
    let File::Model { mut model } = File::from_bytes(&bytes)? else {
        panic!("assembly")
    };
    let before = model.read_assembly()?.assembly;
    let mut after = before.clone();
    let root = after.root_key();
    after.set_node_metadata(
        root,
        "Renamed frame".into(),
        after.assembly_node(root)?.placement,
        None,
    )?;
    let change = golf_transfer::Change::between_assemblies(&before, &after, &opts)?;
    model.apply(&change)?;
    assert_eq!(model.assembly.nodes[0].name, "Renamed frame");
    assert!(matches!(
        model.apply(&change),
        Err(Error::Change(ChangeError::StaleRow))
    ));
    Ok(())
}

#[test]
fn writer_rejects_an_unrepresentable_native_sinusoid() -> Result {
    let omega = 1e-180;
    let curve = golf_core::geometry::Sinusoid::new(
        golf_spaces::Vector3::ZERO,
        golf_spaces::Vector3::X,
        golf_spaces::Vector3::Y,
        omega,
        std::f64::consts::TAU / omega,
    )?;
    let mut part = Part::new()?;
    part.edit(|operation| {
        let mut batch = operation.batch()?;
        batch.add_free_curve(Arc::new(golf_core::geometry::Curve::Sinusoid(curve)))?;
        batch.materialize()
    })?;
    let mut tree = Assembly::new();
    tree.store_part(Arc::new(part))?;
    assert!(matches!(
        Model::from_assembly(&tree, &Options::default()),
        Err(Error::Value(ValueError::SinusoidScale))
    ));
    Ok(())
}

#[test]
fn single_precision_cylinder_pose_composes_before_centering() -> Result {
    let pose = api::Location::from_pose(single_precision_pose()).expect("finite location");
    let direct = api::Part::cylinder(10., 200., Some(&pose))?;
    let mut moved = api::Part::cylinder(10., 200., None)?;
    moved.move_by(&pose)?;
    let centre = direct.bounding_box()?.centre();
    assert!(
        (centre - moved.bounding_box()?.centre()).length() <= golf_core::geometry::BASE_TOLERANCE
    );
    assert!(centre.z.abs() <= golf_core::geometry::BASE_TOLERANCE);
    Ok(())
}

#[test]
fn registered_circle_reach_agrees_with_its_restored_curve() -> Result {
    use golf_core::geometry::Circle;
    use golf_core::geometry::Curve;
    use golf_core::geometry::Pcurve;
    use golf_core::geometry::StoredCurve;
    use golf_core::geometry::Surface;
    use golf_core::geometry::Umm;
    use golf_spaces::Isometry2;
    use golf_spaces::Rotation2;
    use golf_spaces::Vector2;
    let angle = 4_f64.to_radians();
    let (sin, cos) = golf_spaces::real::sin_cos(angle);
    let rotation = Rotation2::from_cos_sin_unchecked(f64::from(cos as f32), f64::from(sin as f32));
    assert!(rotation.is_normalized());
    let circle = Arc::new(Pcurve::new(
        Curve::Circle(Circle::full(100.)?),
        golf_spaces::Rigid::new(Isometry2::from_parts(Vector2::ZERO, rotation))
            .expect("finite pcurve placement"),
    ));
    let mut part = Part::new()?;
    part.edit(|operation| {
        let mut batch = operation.batch()?;
        let plane = batch.add_surface(Arc::new(Surface::Plane(golf_core::geometry::Plane)))?;
        batch.add_surface_curve(plane, circle.clone())?;
        batch.materialize()
    })?;
    let row = golf_transfer::Part::from_part(&part, &Options::default())?.0;
    let restored = row.to_part()?.0;
    let result = |p: &Part| {
        let StoredCurve::OnSurface { pcurve, .. } = p.curves().next().expect("stored circle").1
        else {
            panic!("on-surface circle")
        };
        (
            pcurve.point(Umm(100. * (std::f64::consts::TAU - angle))).0,
            pcurve.reach_along(0).expect("circle support"),
        )
    };
    let (p, reach) = result(&part);
    let (q, restored_reach) = result(&restored);
    const CIRCLE_ROUNDING: f64 = 32. * f64::EPSILON * 100.;
    assert!((p.x - reach).abs() <= CIRCLE_ROUNDING);
    assert_eq!(p, q);
    assert_eq!(reach, restored_reach);
    Ok(())
}

#[test]
fn reader_rejects_infinite_pcurve_translation() -> Result {
    let infinite =
        golf_spaces::Isometry2::from_translation(golf_spaces::Vector2::new(f64::INFINITY, 0.));
    assert_eq!(
        golf_spaces::Rigid::new(infinite),
        Err(golf_spaces::PlacementError::Invalid)
    );
    let row = &mut sinusoid_disk();
    let golf_transfer::geometry::StoredCurveRecord::OnSurface { pcurve, .. } =
        &mut row.curves[0].curve
    else {
        panic!("on-surface trim")
    };
    pcurve.translation[0] = f64::INFINITY;
    assert!(matches!(
        row.to_part(),
        Err(Error::Value(ValueError::NotFinite))
    ));
    Ok(())
}

#[test]
fn single_precision_disk_trim_cannot_certify_cylinder_clearance() -> Result {
    use golf_core::geometry::Circle;
    use golf_core::geometry::Coedge;
    use golf_core::geometry::Curve;
    use golf_core::geometry::Pcurve;
    use golf_core::geometry::Surface;
    use golf_core::geometry::Umm;
    use golf_spaces::Isometry2;
    use golf_spaces::Isometry3;
    use golf_spaces::Rotation2;
    use golf_spaces::Vector2;
    use golf_spaces::Vector3;
    let angle = 4_f64.to_radians();
    let (sin, cos) = golf_spaces::real::sin_cos(angle);
    let (c, s) = (f64::from(cos as f32), f64::from(sin as f32));
    let rotation = Rotation2::from_cos_sin_unchecked(c, s);
    assert!(rotation.is_normalized());
    let radius = 100.;
    let span = std::f64::consts::TAU * radius;
    let pcurve = Arc::new(Pcurve::new(
        Curve::Circle(Circle::full(radius)?),
        golf_spaces::Rigid::new(Isometry2::from_parts(Vector2::ZERO, rotation))
            .expect("finite pcurve placement"),
    ));
    // The free edge and raw trim use the same single-precision coefficients.
    let a = radius * Vector3::new(c, s, 0.);
    let b = radius * Vector3::new(-s, c, 0.);
    let curve = Arc::new(Curve::Sinusoid(golf_core::geometry::Sinusoid::new(
        Vector3::ZERO,
        a,
        b,
        1. / radius,
        span,
    )?));
    let mut disk = Part::new()?;
    let tol = golf_core::geometry::BASE_TOLERANCE;
    disk.edit(|op| {
        let mut batch = op.batch()?;
        let vertex = batch.add_vertex(a, tol)?;
        let edge_curve = batch.add_free_curve(curve)?;
        let edge = batch.add_edge(
            edge_curve,
            Isometry3::IDENTITY,
            (Umm(0.), Umm(span)),
            [vertex, vertex],
            tol,
        )?;
        let plane = batch.add_surface(Arc::new(Surface::Plane(golf_core::geometry::Plane)))?;
        let coedge = Coedge::new(edge, false).with_pcurve(Some(pcurve.clone()));
        let face = batch.add_face(plane, Isometry3::IDENTITY, true, vec![vec![coedge]], tol)?;
        let shell = batch.add_shell(vec![face])?;
        batch.add_body(shell, vec![], None)?;
        batch.materialize()
    })?;
    let cyl = api::Part::cylinder(
        radius,
        20.,
        Some(&api::Location::translation(200., 0., 0.).expect("finite location")),
    )?;
    let cap = disk.faces().next().expect("disk").1;
    let wall = cyl
        .part()
        .faces()
        .find(|(_, f)| matches!(f.surface_local().as_geometry(), Surface::Cylinder(_)))
        .expect("wall")
        .1;
    let query = cap.uncached();
    let domain = query.domain()?;
    let golf_core::geometry::FaceDomain::Parametric(d) = domain.as_ref() else {
        panic!("planar disk")
    };
    let pc = &d.domain.loops()[0].coedges[0].pcurve;
    let xyz = |u| cap.surface_local().point(pc.point(Umm(u)));
    let u = radius * (std::f64::consts::TAU - golf_spaces::real::atan2(s, c));
    let witness = xyz(u);
    let edge = cap.loops()[0][0].edge.curve_local().point(Umm(u));
    assert!((witness - Vector3::X * radius).length() <= tol);
    let gap = edge.distance(witness);
    assert!(gap > tol);
    let measured = query.precision()?[0][0]
        .pcurve_to_curve
        .expect("measured trim");
    assert!((measured - gap).abs() <= golf_core::geometry::enclosure_rounding(radius));
    assert_eq!(
        query.radially_separated_from_local(&wall.uncached(), tol),
        Some(false)
    );

    let mut copy = cap.clone();
    copy.loops[0][0].set_pcurve(Some(pcurve));
    assert_eq!(
        copy.uncached().enclosing_bounds_local(),
        query.enclosing_bounds_local()
    );
    assert_eq!(
        copy.uncached()
            .radially_separated_from_local(&wall.uncached(), tol),
        Some(false)
    );
    Ok(())
}

fn single_precision_section_pose() -> golf_spaces::Isometry2 {
    let (sin, cos) = golf_spaces::real::sin_cos(4_f64.to_radians());
    let rotation = golf_spaces::Rotation2::from_cos_sin_unchecked(
        f64::from(cos as f32),
        f64::from(sin as f32),
    );
    assert!(rotation.is_normalized());
    golf_spaces::Isometry2::from_parts(golf_spaces::Vector2::ZERO, rotation)
}

#[test]
fn installed_extrusion_respects_its_speed_bound_and_survives_transfer() -> Result {
    use golf_core::geometry::Circle;
    use golf_core::geometry::Curve;
    use golf_core::geometry::Extrusion;
    use golf_core::geometry::Surface;
    use golf_core::geometry::UVmm;
    let surface = Surface::from(Extrusion::new(
        Curve::Circle(Circle::full(100.)?),
        single_precision_section_pose(),
    )?);
    let mut part = Part::new()?;
    part.edit(|op| {
        let mut b = op.batch()?;
        b.add_surface(Arc::new(surface))?;
        b.materialize()
    })?;
    let trip = golf_transfer::Part::from_part(&part, &Options::default())?
        .0
        .to_part()?
        .0;
    let at = UVmm::new(0., 0.);
    let native = part.surfaces().next().expect("registered surface").1;
    let restored = trip.surfaces().next().expect("restored surface").1;
    let p = native.point(at);
    let q = restored.point(at);
    let speed = native.derivatives(at)[0].length();
    let bound = native.speed_bound(at, UVmm::new(1., 1.));
    assert!(speed <= bound.value, "{speed} exceeds {bound:?}");
    assert_eq!(p, q);
    Ok(())
}

#[test]
fn retained_pcurve_reuses_the_installed_curve_key() -> Result {
    use golf_core::geometry::Circle;
    use golf_core::geometry::Curve;
    use golf_core::geometry::Pcurve;
    use golf_core::geometry::Surface;
    let mut part = Part::new()?;
    let plane = Arc::new(Surface::Plane(golf_core::geometry::Plane));
    let circle = Arc::new(Pcurve::new(
        Curve::Circle(Circle::full(100.)?),
        golf_spaces::Rigid::new(single_precision_section_pose()).expect("finite pcurve placement"),
    ));
    let mut register = || {
        part.edit(|op| {
            let mut batch = op.batch()?;
            let surface = batch.add_surface(plane.clone())?;
            let curve = batch.add_surface_curve(surface, circle.clone())?;
            batch.materialize()?.curve(curve)
        })
    };
    let first = register()?.0;
    assert_eq!(register()?.0, first);
    assert_eq!(part.curves().count(), 1);
    Ok(())
}

#[test]
fn locations_reject_nonunit_operands_before_composition() -> Result {
    use golf_spaces::Isometry3;
    use golf_spaces::Rotation3;
    use golf_spaces::Vector3;
    let pose = |shift, scale| {
        api::Location::from_pose(Isometry3::from_parts(
            shift,
            Rotation3::from_array([0., 0., 0., scale]),
        ))
    };
    for (shift, scale) in [(Vector3::ZERO, 2.), (Vector3::X, 0.5)] {
        assert_eq!(
            pose(shift, scale).expect_err("non-unit rotation").kind,
            api::ErrorKind::InvalidArgument
        );
    }
    Ok(())
}

#[test]
fn shifted_loft_sections_keep_their_start_and_direction() -> Result {
    use golf_core::geometry::Circle;
    use golf_core::geometry::Curve;
    use golf_core::geometry::Loft;
    use golf_core::geometry::LoftSection;
    use golf_core::geometry::Surface;
    use golf_spaces::Isometry3;
    let section = |height, range| -> std::result::Result<_, golf_core::geometry::GeometryError> {
        Ok(LoftSection {
            curve: Curve::Circle(Circle::full(10.)?),
            isometry: golf_spaces::Rigid::new(Isometry3::translation(0., 0., height))
                .expect("finite section placement"),
            range,
        })
    };
    let period = 10. * std::f64::consts::TAU;
    let start = 66. * period;
    let end = start + period;
    section(0., (start, end))?.validate_range()?;
    assert!(section(0., (start, end + 1e-8))?.validate_range().is_err());
    let range = (end, start);
    assert!(section(0., (0., period * 1.1))?.validate_range().is_err());
    assert!(section(0., (0., 0.))?.validate_range().is_err());
    let loft = Loft::new(
        vec![section(0., range)?, section(5., range)?],
        vec![0., 5.],
        period,
        true,
        None,
    )?;
    let mut part = Part::new()?;
    part.edit(|op| {
        let mut batch = op.batch()?;
        batch.add_surface(Arc::new(Surface::Loft(Box::new(loft))))?;
        batch.materialize()
    })?;
    let restored = golf_transfer::Part::from_part(&part, &Options::default())?
        .0
        .to_part()?
        .0;
    let Surface::Loft(loft) = restored.surfaces().next().expect("registered loft").1 else {
        panic!("expected a loft")
    };
    assert!(loft.sections().iter().all(|section| section.range == range));
    Ok(())
}

/// A part holding only a loft through three lines at `v` 0, 1 and 3, on its quadratic spline.
fn three_section_loft() -> std::result::Result<Part, Box<dyn std::error::Error>> {
    use golf_core::geometry::Curve;
    use golf_core::geometry::Line;
    use golf_core::geometry::Loft;
    use golf_core::geometry::LoftSection;
    use golf_core::geometry::LoftSpline;
    use golf_core::geometry::Surface;
    use golf_core::nurbs::KnotVector;
    use golf_spaces::Isometry3;
    let v = vec![0., 1., 3.];
    let sections = v
        .iter()
        .map(|&z| {
            Ok(LoftSection {
                curve: Curve::Line(Line::new(2. + z)?),
                isometry: golf_spaces::Rigid::new(Isometry3::translation(0., 0., z))
                    .expect("finite section placement"),
                range: (0., 2.),
            })
        })
        .collect::<std::result::Result<Vec<_>, golf_core::geometry::GeometryError>>()?;
    let knots = KnotVector::new(vec![0., 0., 0., 3., 3., 3.], 2, false)?;
    let inverse = nalgebra::DMatrix::from_fn(3, 3, |j, k| knots.basis_values(v[j])[k])
        .try_inverse()
        .expect("the basis is independent at the sections");
    let spline = LoftSpline { knots, inverse };
    let loft = Loft::new(sections, v, 2., false, Some(spline))?;
    let mut part = Part::new()?;
    part.edit(|op| {
        let mut batch = op.batch()?;
        batch.add_surface(Arc::new(Surface::Loft(Box::new(loft))))?;
        batch.materialize()
    })?;
    Ok(part)
}

/// The spline of the one loft a written part holds.
fn written_spline(
    part: &mut golf_transfer::Part,
) -> &mut golf_transfer::geometry::LoftSplineRecord {
    match &mut part.surfaces[0].surface {
        golf_transfer::geometry::SurfaceRecord::Loft {
            spline: Some(spline),
            ..
        } => spline,
        other => panic!("expected a loft with a spline, not {other:?}"),
    }
}

/// The knots, degree and inverse of the spline of the one loft in `part`.
fn kernel_spline(part: &Part) -> (Vec<f64>, usize, Vec<f64>) {
    let (_, surface) = part.surfaces().next().expect("one surface");
    let golf_core::geometry::Surface::Loft(loft) = surface else {
        panic!("expected a loft")
    };
    let spline = loft.v_spline().expect("three sections take a spline");
    (
        spline.knots.knots().to_vec(),
        spline.knots.degree(),
        spline.inverse.as_slice().to_vec(),
    )
}

#[test]
fn a_three_section_loft_keeps_its_spline() -> Result {
    let part = three_section_loft()?;
    let (mut written, _) = golf_transfer::Part::from_part(&part, &Options::default())?;
    let expected = kernel_spline(&part);
    let wire = written_spline(&mut written).clone();
    assert_eq!((wire.knots, wire.degree, wire.inverse), expected);
    let (read, _) = written.to_part()?;
    assert_eq!(kernel_spline(&read), expected);
    Ok(())
}

#[test]
fn clamped_loft_knots_written_a_rounding_apart_are_read_and_written_back_equal() -> Result {
    let (mut written, _) =
        golf_transfer::Part::from_part(&three_section_loft()?, &Options::default())?;
    written_spline(&mut written).knots = vec![0., 1e-17, 0., 3., 3f64.next_down(), 3.];
    let (read, _) = written.to_part()?;
    let equal = vec![0., 0., 0., 3., 3., 3.];
    assert_eq!(kernel_spline(&read).0, equal);
    let (mut again, _) = golf_transfer::Part::from_part(&read, &Options::default())?;
    assert_eq!(written_spline(&mut again).knots, equal);
    Ok(())
}

#[test]
fn shifted_coedge_pcurves_round_trip() -> Result {
    use golf_core::geometry::Curve;
    use golf_core::geometry::Extrusion;
    use golf_core::geometry::Line;
    use golf_core::geometry::Pcurve;
    use golf_core::geometry::Surface;
    use golf_spaces::Isometry2;
    use golf_spaces::Point2;
    use golf_spaces::Vector2;
    use golf_transfer::File;
    use golf_transfer::Model;

    // Build a part with a shifted coedge pcurve on a planar face, plus a zero-origin OnSurface
    // curve and an Extrusion surface to exercise internally-tagged StoredCurve/Surface Pcurves.
    let cuboid = api::Part::cuboid(4., 3., 2., None)?;
    let mut part = golf_transfer::Part::from_part(cuboid.part(), &Options::default())?
        .0
        .to_part()?
        .0;
    let face_key = part.faces().next().expect("cuboid has faces").0;
    let face = part.face(face_key)?;
    let surface_key = face.record().surface.key;
    let old_loops = face.loops().to_vec();
    let edge0 = part.edge(old_loops[0][0].edge_key())?;
    let (e_lo, e_hi) = edge0.range();
    let surf = face.surface_local();
    let p0 = surf
        .isometry
        .inverse_transform_point(edge0.curve_local().point(e_lo));
    let p1 = surf
        .isometry
        .inverse_transform_point(edge0.curve_local().point(e_hi));
    let (line, iso) = Line::between(&Point2::new(p0.x, p0.y), &Point2::new(p1.x, p1.y))?;
    let shifted_origin = 12.5;
    let shifted_iso = golf_spaces::Rigid::new(Isometry2::from_parts(
        iso.translation - iso.rotation * Vector2::new(e_lo.0 - shifted_origin, 0.),
        iso.rotation,
    ))?;
    let shifted = Arc::new(Pcurve::at_origin(
        Curve::Line(line),
        shifted_iso,
        shifted_origin,
    )?);
    let on_surf_pc = Arc::new(Pcurve::new(
        Curve::Line(Line::new(2.)?),
        golf_spaces::Rigid::IDENTITY,
    ));
    let ext = Arc::new(Surface::Extrusion(Box::new(Extrusion::new(
        Curve::Line(Line::new(2.)?),
        Isometry2::IDENTITY,
    )?)));
    part.edit(|op| {
        let mut batch = op.batch()?;
        let surf_ref = batch.surface(surface_key)?;
        batch.add_surface_curve(surf_ref, on_surf_pc)?;
        batch.add_surface(ext)?;
        let mut new_loops = old_loops
            .iter()
            .map(|l| {
                l.iter()
                    .map(|c| {
                        Ok::<_, golf_core::part::OperationError>(
                            golf_core::part::Coedge::new(batch.edge(c.edge_key())?, c.reversed)
                                .with_pcurve(c.pcurve.clone()),
                        )
                    })
                    .collect::<std::result::Result<Vec<_>, _>>()
            })
            .collect::<std::result::Result<Vec<_>, _>>()?;
        new_loops[0][0].set_pcurve(Some(shifted.clone()));
        let face_ref = batch.face(face_key)?;
        batch.set_face_loops(face_ref, new_loops)?;
        batch.materialize()
    })?;

    let built = assembly(Arc::new(part));
    let model = Model::from_assembly(&built, &Options::default())?;
    let bytes = File::Model {
        model: Box::new(model.clone()),
    }
    .to_bytes()?;
    let File::Model { model: decoded } = File::from_bytes(&bytes)? else {
        panic!("expected model");
    };
    let restored = decoded.read_assembly()?.assembly;
    let (_, restored_part) = restored.parts().next().expect("one part");
    let has_shifted = restored_part
        .faces()
        .flat_map(|(_, f)| f.loops().iter().flatten())
        .any(|c| {
            c.pcurve
                .as_deref()
                .is_some_and(|p| p.origin() == shifted_origin)
        });
    assert!(
        has_shifted,
        "the round trip keeps the shifted coedge origin"
    );
    Ok(())
}

#[test]
fn an_extrusion_offset_round_trips() -> Result {
    use golf_core::geometry as g;
    let base = Arc::new(g::Surface::from(g::Extrusion::new(
        g::Curve::Circle(g::Circle::full(5.)?),
        golf_spaces::Isometry2::IDENTITY,
    )?));
    let range = [g::UVmm::new(0., 0.), g::UVmm::new(2., 2.)];
    let offset = g::Offset::new(
        base,
        0.2,
        range,
        &g::OffsetOptions {
            bases: g::OffsetBases::Every,
            ..Default::default()
        },
    )?;
    for mut part in [Part::new()?, crate::owners::sheet_and_point()?] {
        part.edit(|op| {
            let mut batch = op.batch()?;
            batch.add_surface(Arc::new(g::Surface::Offset(Box::new(offset.clone()))))?;
            batch.materialize()
        })?;
        let (written, _) = golf_transfer::Part::from_part(&part, &Options::default())?;
        let file = File::Model {
            model: Box::new(Model {
                parts: vec![written],
                ..Model::default()
            }),
        };
        let File::Model { model } = File::from_bytes(&file.to_bytes()?)? else {
            panic!("a model")
        };
        model.parts[0].to_part()?;
    }
    Ok(())
}

#[test]
fn export_refuses_an_offset_that_exceeds_the_reader_budget() -> Result {
    use golf_core::geometry as g;
    let base = Arc::new(g::Surface::from(g::Extrusion::new(
        g::Curve::Circle(g::Circle::full(5.)?),
        golf_spaces::Isometry2::IDENTITY,
    )?));
    let range = [
        g::UVmm::new(0., 0.),
        g::UVmm::new(10. * core::f64::consts::PI, 2.),
    ];
    let offset = g::Offset::new(
        base,
        -4.999,
        range,
        &g::OffsetOptions {
            bases: g::OffsetBases::Every,
            max_patches: 1 << 18,
        },
    )?;
    let mut part = Part::new()?;
    part.edit(|op| {
        let mut batch = op.batch()?;
        batch.add_surface(Arc::new(g::Surface::Offset(Box::new(offset))))?;
        batch.materialize()
    })?;
    assert!(matches!(
        golf_transfer::Part::from_part(&part, &Options::default()),
        Err(golf_transfer::Error::Unsupported(
            golf_transfer::Unsupported::OffsetPatches
        ))
    ));
    Ok(())
}

#[test]
fn a_revolution_with_a_small_positive_lobe_round_trips() -> Result {
    let profile = golf_core::geometry::Curve::Circle(golf_core::geometry::Circle::full(2.)?);
    let placement = golf_spaces::Isometry2::from_parts(
        golf_spaces::Vector2::new(-1.999, 0.),
        golf_spaces::real::rotation2(0.049),
    );
    let revolution = golf_core::geometry::Revolution::new(profile, placement)?;
    let mut part = Part::new()?;
    part.edit(|op| {
        let mut batch = op.batch()?;
        batch.add_surface(Arc::new(golf_core::geometry::Surface::Revolution(
            Box::new(revolution),
        )))?;
        batch.materialize()
    })?;
    let (written, _) = golf_transfer::Part::from_part(&part, &Options::default())?;
    let file = File::Model {
        model: Box::new(Model {
            parts: vec![written],
            ..Model::default()
        }),
    };
    let File::Model { model } = File::from_bytes(&file.to_bytes()?)? else {
        panic!("expected a model")
    };
    model.parts[0].to_part()?;
    // The record's parameter scale must be the one the profile gives.
    let mut changed = model.parts[0].clone();
    let golf_transfer::geometry::SurfaceRecord::Revolution { extent_scale, .. } =
        &mut changed.surfaces[0].surface
    else {
        panic!("the part's one surface is a revolution")
    };
    *extent_scale = !*extent_scale;
    assert!(matches!(
        changed.to_part(),
        Err(Error::Value(ValueError::RevolutionScale))
    ));
    Ok(())
}

#[test]
fn kernel_snapshot_restores_hot_and_cold_bounds_from_bytes() -> Result {
    fn restore(part: &Part) -> std::result::Result<Part, Box<dyn std::error::Error>> {
        let bytes = bitcode::serialize(&golf_transfer::PartSnapshot::capture(part)?)?;
        let snapshot: golf_transfer::PartSnapshot = bitcode::deserialize(&bytes)?;
        Ok(snapshot.restore()?)
    }

    let cuboid = api::Part::cuboid(12., 8., 5., None)?;
    let (mut part, _) = cuboid.part().fork()?;
    part.release_bounds();
    let cold = restore(&part)?;
    assert!(!part.holds_bounds());
    assert!(!cold.holds_bounds());
    let face = part.faces().next().expect("cuboid face").0;
    let query = part.face(face)?;
    let domain = &query
        .prepared()?
        .domain()
        .expect("cuboid domain")
        .parametric()
        .expect("plane")
        .domain;
    let _ = domain.interior();
    let _ = domain.ends_box();
    let domain_cache = rmp_serde::to_vec(&domain.snapshot_cache())?;
    let measure = query.measure_local()?;
    let shell = part.shells().next().expect("cuboid shell").0;
    let before_tree = part.shell(shell)?.face_tree_local()?;
    let bounds = part.bounds()?;
    let edge = part.edges().next().expect("cuboid edge").0;
    let expected_edge_bounds = part.edge(edge)?.bounds_local()?;
    let warm = restore(&part)?;
    let restored_query = warm.face(face)?;
    let restored_domain = &restored_query
        .prepared()?
        .domain()
        .expect("restored domain")
        .parametric()
        .expect("plane")
        .domain;
    assert_eq!(
        rmp_serde::to_vec(&restored_domain.snapshot_cache())?,
        domain_cache
    );
    let restored_edge = warm.edge(edge)?;
    assert!(restored_edge.holds_bounds()?);
    assert_eq!(restored_edge.bounds_local()?, expected_edge_bounds);
    assert_eq!(warm.face(face)?.held_measure_local()?, Some(measure));
    let shell = warm.shells().next().expect("restored shell").0;
    let handle = warm.shell(shell)?;
    assert!(handle.holds_face_tree()?);
    assert_eq!(
        rmp_serde::to_vec(&*handle.face_tree_local()?)?,
        rmp_serde::to_vec(&*before_tree)?
    );
    assert!(warm.holds_bounds());
    assert_eq!(warm.bounds()?, bounds);
    assert_eq!(warm.faces().count(), 6);
    for (_, face) in warm.faces() {
        for coedge in face.loops.iter().flatten() {
            assert!(std::ptr::eq(
                coedge.edge.pointer.as_ref(),
                warm.edge_record(coedge.edge.key)?
            ));
        }
    }
    Ok(())
}

#[test]
fn kernel_snapshot_restores_faces_that_kept_the_domains_of_faces_they_replaced() -> Result {
    let at = |x: f64| api::Location::translation(x, 0., 0.);
    let mut part = api::Part::union(&[
        &api::Part::cylinder(2., 20., None)?,
        &api::Part::cylinder(4., 3., Some(&at(10.)?))?,
    ])?;
    // The bar joins the two bodies; faces it does not touch keep their domains, which name the
    // edges they had before the fuse revised them.
    part.fuse(&api::Part::cuboid(10., 1., 1., Some(&at(5.)?))?)?;
    let part = part.part();
    let bytes = bitcode::serialize(&golf_transfer::PartSnapshot::capture(part)?)?;
    let snapshot: golf_transfer::PartSnapshot = bitcode::deserialize(&bytes)?;
    let restored = snapshot.restore()?;
    assert_eq!(
        restored.faces().map(|(key, _)| key).collect::<Vec<_>>(),
        part.faces().map(|(key, _)| key).collect::<Vec<_>>()
    );
    assert_eq!(restored.bounds()?, part.bounds()?);
    Ok(())
}

#[test]
fn snapshot_reuses_both_mesh_tolerances_after_deserialization() -> Result {
    use golf_core::mesh::UvSource;
    use golf_core::mesh::base_tolerance;
    use golf_core::mesh::mesh;
    let cuboid = api::Part::cuboid(2., 3., 4., None)?;
    let part = cuboid.part();
    let body = part.owners().next().expect("the cuboid has one body");
    let base = base_tolerance(part, body)?;
    let refined = golf_core::mesh::Tolerance::new(base.chord / 2., base.angle);
    let tolerances = [base, refined];
    let mut expected = Vec::new();
    for tolerance in &tolerances {
        let result = mesh(part, body, tolerance, UvSource::Pcurve)?;
        result.whole()?;
        assert_eq!(result.made, 6);
        expected.push(result.mesh);
    }
    let bytes = bitcode::serialize(&golf_transfer::PartSnapshot::capture(part)?)?;
    let snapshot: golf_transfer::PartSnapshot = bitcode::deserialize(&bytes)?;
    let restored = snapshot.restore()?;
    // Both plans of every edge are restored as they were, so planning at either tolerance makes
    // none.
    for (edge, _) in restored.edges() {
        let found = restored.edge_plans(edge)?.kept()?;
        let saved = part.edge_plans(edge)?.kept()?;
        for (found, saved) in [(found.base, saved.base), (found.refined, saved.refined)] {
            let found = found.expect("the restored edge holds both plans");
            let saved = saved.expect("the source edge holds both plans");
            assert_eq!(found.tolerance, saved.tolerance);
            assert_eq!(found.range, saved.range);
            assert_eq!(found.params.value, saved.params.value);
            assert_eq!(found.params.error, saved.params.error);
            assert_eq!(found.params.record, saved.params.record);
        }
    }
    let owner = restored.owners().next().expect("the cuboid has one body");
    let members = restored.owner_members(owner)?;
    for tolerance in &tolerances {
        let planned = golf_core::mesh::EdgePlans::plan_all(&restored, &members, tolerance)?;
        assert!(planned.made.is_empty());
    }
    for (tolerance, expected_mesh) in tolerances.iter().zip(expected) {
        let result = mesh(&restored, owner, tolerance, UvSource::Pcurve)?;
        result.whole()?;
        assert_eq!(result.made, 0);
        assert_eq!(result.mesh, expected_mesh);
    }
    Ok(())
}

#[test]
fn snapshot_record_table_restores_shared_events_without_merging_equal_events() -> Result {
    use golf_spaces::Event;
    use golf_spaces::EventKind;
    use golf_spaces::Record;
    use golf_spaces::RecordEventIndex;
    use golf_spaces::RecordEventTable;

    let event = Event {
        kind: EventKind::Approximation,
        what: "edge plan".into(),
        requested: None,
        achieved: golf_spaces::Error::ZERO,
    };
    let shared = Record::of(event.clone());
    let independent = Record::of(event);
    let first = shared.with(Event {
        kind: EventKind::Repair,
        what: "first use".into(),
        requested: None,
        achieved: golf_spaces::Error::ZERO,
    });
    let second = shared.and(&independent);
    let expected = first.and(&second);
    assert_eq!(expected.events().count(), 3);

    let mut index = RecordEventIndex::default();
    let rows = [index.capture(&first), index.capture(&second)];
    let bytes = bitcode::serialize(&(index.into_table(), rows))?;
    let (table, [a, b]): (RecordEventTable, [Vec<usize>; 2]) = bitcode::deserialize(&bytes)?;
    let a = table.restore(&a)?;
    let b = table.restore(&b)?;
    let joined = a.and(&b);
    assert_eq!(joined.events().count(), 3);
    assert_eq!(joined, expected);
    Ok(())
}

#[test]
fn sparse_curved_group_keeps_queries_uses_and_exports_after_pickle() -> Result {
    use api::Member;
    use golf_core::mesh::UvSource;

    const CHORD: f64 = 0.1;
    const ANGLE: f64 = 15.;
    const FACE_COLOUR: api::Colour = api::Colour {
        red: 0.8,
        green: 0.2,
        blue: 0.1,
        alpha: None,
    };
    const USE_COLOUR: api::Colour = api::Colour {
        red: 0.1,
        green: 0.2,
        blue: 0.8,
        alpha: None,
    };
    // The extra slot represents a previously deleted record.
    const VACANT_GENERATION: u32 = 4;

    let mut plate = api::Part::cuboid(
        10.,
        10.,
        10.,
        Some(&api::Location::translation(12., 0., 0.)?),
    )?;
    let at_top = api::Location::translation(12., 0., 5.)?;
    plate.hole(&[at_top], 1., None)?;
    let tops = plate.faces().highest(&plate, &api::Axis::Z)?;
    assert_eq!(tops.len(), 1);
    let top = tops[0];
    let line = api::Chain::polyline(&[api::Point2::new(-3., -2.), api::Point2::new(-2., -2.)])?
        .moved(&at_top)?;
    let marks = plate.add_mark(&top, &line)?;
    assert_eq!(marks.len(), 1);
    let mark_id = marks[0].debug_record_key();
    plate.set_face_colour(&top, Some(FACE_COLOUR))?;

    let (records, _) = golf_transfer::Part::from_part(plate.part(), &Options::default())?;
    let mut slots = plate.part().vacant_topology_slots();
    slots.iter_mut().for_each(|row| row.push(VACANT_GENERATION));
    let plate = api::Part::from_part(records.to_part_with_slots(&slots, &[])?.0)?;
    assert_eq!(plate.part().vacant_topology_slots(), slots);
    let tolerance = golf_core::mesh::Tolerance::new(CHORD, ANGLE.to_radians());
    let body = plate
        .part()
        .owners()
        .next()
        .expect("the plate has one body");
    let warmed = golf_core::mesh::mesh(plate.part(), body, &tolerance, UvSource::Pcurve)?;
    warmed.whole()?;
    let holes = plate.features(CHORD, ANGLE)?.holes;
    assert_eq!(holes.len(), 1);
    assert_eq!(holes[0].kind, api::HoleKind::Through);
    let plate_bounds = plate.bounding_box()?;

    let mut sheet = api::Sketch::rectangle(3., 2.)?.face()?;
    sheet.move_by(&api::Location::translation(-8., 0., 4.)?)?;
    sheet.set_name("template")?;
    let sheet_bounds = sheet.bounding_box()?;
    let use_plate = |name: &str, colour| Member::Shown {
        part: Arc::new(plate.snapshot()),
        name: name.to_string(),
        colour,
    };
    let group = api::Group {
        name: "fixture".into(),
        members: vec![
            use_plate("primary", None),
            Member::Group(api::Group {
                name: "inspection".into(),
                members: vec![use_plate("repeat", Some(USE_COLOUR))],
            }),
            Member::Part(Arc::new(sheet)),
        ],
    };

    let restored = api::Group::from_pickle_bytes(&group.pickle_bytes()?)?;
    let saved = restored.fork_part(0)?;
    assert_eq!(saved.part().vacant_topology_slots(), slots);
    assert_eq!(
        saved.vertices().debug_record_keys(),
        plate.vertices().debug_record_keys()
    );
    assert_eq!(
        saved.edges().debug_record_keys(),
        plate.edges().debug_record_keys()
    );
    assert_eq!(
        saved.faces().debug_record_keys(),
        plate.faces().debug_record_keys()
    );
    assert_eq!(
        saved
            .debug_face_by_record_key(&top.debug_record_key())?
            .colour(&saved)?,
        Some(FACE_COLOUR)
    );
    let marks = saved.marks();
    assert_eq!(marks.len(), 1);
    assert_eq!(marks[0].debug_record_key(), mark_id);
    assert_eq!(marks[0].ends(&saved)?, plate.marks()[0].ends(&plate)?);
    assert_eq!(saved.bounding_box()?, plate_bounds);
    let body = saved
        .part()
        .owners()
        .next()
        .expect("the plate has one body");
    let reused = golf_core::mesh::mesh(saved.part(), body, &tolerance, UvSource::Pcurve)?;
    reused.whole()?;
    assert_eq!(reused.made, 0);
    assert_eq!(reused.mesh, warmed.mesh);
    let Member::Shown { part: frozen, .. } = &restored.members[0] else {
        panic!("primary part");
    };
    assert_eq!(frozen.features(CHORD, ANGLE)?.holes, holes);
    // A new search on the editable fork issues handles on the fork.
    let fresh = saved.features(CHORD, ANGLE)?.holes;
    assert_eq!(fresh.len(), 1);
    assert_ne!(fresh, holes);
    use api::FeatureRow;
    assert_eq!(fresh[0].pack()?.0, holes[0].pack()?.0);
    for (before, after) in holes[0].faces.iter().zip(&fresh[0].faces) {
        assert_eq!(before.resolve(&saved)?.as_slice(), &[*after]);
    }

    let mut bytes = Vec::new();
    restored.write_view_transfer(&mut bytes, CHORD, ANGLE)?;
    let File::Model { model } = File::from_bytes(&bytes)? else {
        panic!("group export must write a model");
    };
    assert_eq!(model.parts.len(), 2);
    let names = model
        .assembly
        .leaves
        .iter()
        .map(|leaf| leaf.name.as_str())
        .collect::<BTreeSet<_>>();
    assert_eq!(names, BTreeSet::from(["primary", "repeat", "template"]));
    let wire = api::import_group_transfer(&bytes)?;
    let [
        Member::Shown { part: first, .. },
        Member::Group(nested),
        Member::Part(sheet),
    ] = wire.members.as_slice()
    else {
        panic!("the plate, nested group and sheet must keep their order");
    };
    let [
        Member::Shown {
            part: repeat,
            name,
            colour,
        },
    ] = nested.members.as_slice()
    else {
        panic!("the nested group must contain the repeated plate");
    };
    assert_eq!(nested.name, "inspection");
    assert_eq!(name, "repeat");
    assert_eq!(*colour, Some(USE_COLOUR));
    assert!(Arc::ptr_eq(first, repeat));
    assert_eq!(first.marks()[0].debug_record_key(), mark_id);
    assert_eq!(
        first
            .debug_face_by_record_key(&top.debug_record_key())?
            .colour(first)?,
        Some(FACE_COLOUR)
    );
    assert_eq!(sheet.num_sheets(), 1);
    assert_eq!(sheet.bounding_box()?, sheet_bounds);

    let step = api::import_step(
        api::export_group(&restored)?.as_bytes(),
        &Default::default(),
    )?;
    assert_eq!(step.parts.len(), 3);
    assert_eq!(
        step.parts
            .iter()
            .map(|part| part.num_sheets())
            .sum::<usize>(),
        1
    );
    for part in step.parts {
        let bounds = part.bounding_box()?;
        let expected = if part.num_sheets() == 1 {
            sheet_bounds
        } else {
            plate_bounds
        };
        let rounding = golf_spaces::rounding::of(golf_spaces::rounding::size_of([
            bounds.min,
            bounds.max,
            expected.min,
            expected.max,
        ]));
        assert!((bounds.min - expected.min).abs().max_element() <= rounding);
        assert!((bounds.max - expected.max).abs().max_element() <= rounding);
    }
    Ok(())
}

/// A snapshot read back, with every record at the key it had and the identities of `part`.
fn assert_restores_as_saved(part: &Part) -> Result {
    let bytes = bitcode::serialize(&golf_transfer::PartSnapshot::capture(part)?)?;
    let snapshot: golf_transfer::PartSnapshot = bitcode::deserialize(&bytes)?;
    let restored = snapshot.restore()?;
    assert!(restored.frozen());
    assert_eq!(restored.key(), part.key());
    assert_eq!(restored.ancestry(), part.ancestry());
    assert_eq!(restored.vacant_slots(), part.vacant_slots());
    let keys = |part: &Part| {
        (
            part.vertices().map(|(key, _)| key).collect::<Vec<_>>(),
            part.edges().map(|(key, _)| key).collect::<Vec<_>>(),
            part.faces().map(|(key, _)| key).collect::<Vec<_>>(),
            part.owners().collect::<Vec<_>>(),
            part.profiles().map(|(key, _)| key).collect::<Vec<_>>(),
            part.threads().map(|(key, _)| key).collect::<Vec<_>>(),
            part.marks()
                .flat_map(|(_, marks)| marks.to_vec())
                .collect::<Vec<_>>(),
        )
    };
    assert_eq!(keys(&restored), keys(part));
    for (face, _) in part.faces() {
        assert_eq!(restored.stable_id(face)?, part.stable_id(face)?);
    }
    for (thread, _) in part.threads() {
        assert_eq!(restored.stable_id(thread)?, part.stable_id(thread)?);
    }
    for (profile, _) in part.profiles() {
        assert_eq!(restored.stable_id(profile)?, part.stable_id(profile)?);
    }
    let (editable, _) = restored.fork_loaded()?;
    assert_ne!(editable.key().stream(), part.key().stream());
    assert!(editable.restored_from(part.key()));
    assert_eq!(keys(&editable), keys(part));
    Ok(())
}

#[test]
fn a_snapshot_restores_the_saved_version_with_sparse_owners_profiles_and_threads() -> Result {
    let at = |x: f64| api::Location::translation(x, 0., 0.);
    let mut part = api::Part::union(&[
        &api::Part::cylinder(2., 20., None)?,
        &api::Part::cylinder(3., 10., Some(&at(20.)?))?,
        &api::Part::cuboid(4., 4., 4., Some(&at(40.)?))?,
    ])?;
    part.bodies()[0].remove(&mut part)?;
    let first = part.add_sketch(&api::Sketch::rectangle(2., 2.)?)?;
    part.add_sketch(&api::Sketch::rectangle(3., 3.)?)?;
    first.remove(&mut part)?;
    let cylinders = part
        .faces()
        .iter()
        .filter(|face| {
            face.kind(&part)
                .is_ok_and(|kind| kind == api::SurfaceKind::Cylinder)
        })
        .copied()
        .collect::<Vec<_>>();
    part.thread(&cylinders, "M6")?;
    let core = part.part();
    assert!(
        core.vacant_slots()
            .bodies
            .iter()
            .any(|&version| version != 0)
    );
    assert!(!core.vacant_slots().profiles.is_empty());
    assert_restores_as_saved(core)?;
    // The source stays readable and editable beside its restored copy.
    let (mut source, _) = core.fork()?;
    let before = source.key();
    let bytes = bitcode::serialize(&golf_transfer::PartSnapshot::capture(&source)?)?;
    let restored = bitcode::deserialize::<golf_transfer::PartSnapshot>(&bytes)?.restore()?;
    source.edit(|op| {
        op.move_by(&golf_spaces::Isometry3::from_translation(
            golf_spaces::Vector3::X,
        ))
    })?;
    assert_eq!(restored.key(), before);
    assert_ne!(source.key(), before);
    Ok(())
}

#[test]
fn a_snapshot_restores_marks_whose_slots_a_split_left_sparse() -> Result {
    let mut sheet = api::Sketch::rectangle(10., 20.)?.face()?;
    let face = sheet.faces()[0];
    let line = |from: [f64; 2], to: [f64; 2]| {
        api::Chain::polyline(&[
            api::Point2::new(from[0], from[1]),
            api::Point2::new(to[0], to[1]),
        ])
    };
    sheet.add_mark(&face, &line([-2., -3.], [3., 4.])?)?;
    // The crossing mark splits the first, which frees its slot.
    sheet.add_mark(&face, &line([-3., 3.], [3., -3.])?)?;
    let core = sheet.part();
    assert!(!core.vacant_slots().marks.is_empty());
    assert_restores_as_saved(core)
}
