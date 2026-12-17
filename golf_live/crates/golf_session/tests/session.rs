/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use golf::modelling_api as api;
use golf::modelling_api::Location;
use golf::modelling_api::Part;
use golf::modelling_api::Point3;
use golf::modelling_api::Vector3;
use golf_live_protocol::Display;
use golf_live_protocol::Phase;
use golf_live_protocol::Render;
use golf_session::Events;
use golf_session::FeatureLookupError;
use golf_session::FeatureRef;
use golf_session::NoEvents;
use golf_session::Renderer;
use golf_session::Run;
use golf_session::Session;
use golf_session::ShowError;
use golf_session::ShowStyle;
use golf_session::mesh_files;
use golf_session::render::feature_view::WallGeometry;
use golf_session::render::feature_view::wall_view;
use serde_json::Value;
use serde_json::json;

/// How far a box's measured volume may be from its closed form, in cubic millimetres.
const VOLUME_ROUNDING: f64 = 1e-6;

/// How far a unit normal written as `f32` may be from its closed form.
const NORMAL_ROUNDING: f32 = 1e-6;

fn named_member(mut part: Part, name: &str) -> api::Member {
    part.set_name(name).expect("name");
    api::Member::Part(std::sync::Arc::new(part.snapshot()))
}

fn cuboid() -> Part {
    Part::cuboid(10., 20., 30., None).expect("a box of positive sizes")
}

fn plate() -> Part {
    let mut plate = Part::cuboid(40., 30., 5., None).expect("a box of positive sizes");
    let corners = [(-12., -8.), (12., -8.), (-12., 8.), (12., 8.)]
        .map(|(x, y)| Location::translation(x, y, 2.5).expect("finite location"));
    plate
        .hole(&corners, 2., None)
        .expect("holes through a plate");
    plate
}

fn rounded() -> Part {
    let mut block = Part::cuboid(20., 20., 10., None).expect("a box of positive sizes");
    let top = block
        .edges()
        .highest(&block, &api::Axis::Z)
        .expect("a box has a highest group of edges");
    block
        .fillet(&top, 2.)
        .expect("fillets smaller than the box");
    block
}

/// The record keys of the entities of `part` with the stable ids `ids`: what images draw.
fn records(part: &Part, ids: &[String]) -> Vec<String> {
    ids.iter()
        .map(|id| {
            part.entity_by_stable_id(&id.parse().expect("a stable id"))
                .expect("an entity of the part")
                .debug_record_key()
                .to_string()
        })
        .collect()
}

/// The stable id of the entity of `part` with the record `record`.
fn stable(part: &Part, record: api::EntityId) -> String {
    part.debug_entity_by_record_key(record)
        .expect("an entity of the part")
        .stable_entity_id()
        .to_string()
}

fn run_of(parts: &[(&str, &Part)]) -> Run {
    let mut run = Run::new();
    for (name, part) in parts {
        run.show(
            part,
            golf_session::ShowOptions {
                name: Some((*name).to_owned()),
                ..Default::default()
            },
        )
        .expect("each part is shown once under its own name");
    }
    run
}

#[test]
fn features_find_a_counterbored_blind_hole_and_resolve_its_faces() {
    const ROUNDING: f64 = 1e-3;
    let block = Part::cuboid(10., 10., 10., None).expect("a block");
    let mut sketch = golf::sketch::Sketch::new(golf::sketch::SketchSurface::XY);
    let p = golf::spaces::Point2::new;
    sketch.polygon(&[p(0., -0.6), p(1., 0.), p(1., 4.), p(0., 4.)]);
    let region = golf::sketch::regions(
        &golf::sketch::wires(&sketch, 1e-9).expect("the drill profile wires"),
    )
    .pop()
    .expect("the drill profile");
    let upright = golf::geometry::isometry_from_axes(Vector3::ZERO, -Vector3::Y, Vector3::X)
        .expect("the drill axes");
    let axis = golf::ops::Axis {
        origin: golf::spaces::Point2::ZERO,
        direction: golf::spaces::Vector2::Y,
    };
    let mut drill = Part::from_part(
        golf::ops::revolve(&region, &upright, axis, std::f64::consts::TAU)
            .expect("the drill revolves")
            .0,
    )
    .expect("committed drill");
    drill
        .move_by(&Location::translation(0., 0., 1.).expect("finite location"))
        .expect("the fixture operation accepts");
    let mut counterbore = Part::cylinder(2., 2., None).expect("a wider entry");
    counterbore
        .move_by(&Location::translation(0., 0., 4.).expect("finite location"))
        .expect("the fixture operation accepts");
    let mut drilled = block;
    drilled.cut(&drill).expect("a drilled hole");
    drilled.cut(&counterbore).expect("a counterbore");
    let mut session = Session::new();
    session
        .commit(&mut run_of(&[("drilled", &drilled)]))
        .expect("commit");
    let first = session.features("drilled", Some(3)).expect("features");
    assert_eq!(first.holes.len(), 1, "{first:?}");
    let hole = &first.holes[0];
    assert_eq!(hole.id, "Hole(1v3)");
    assert_eq!(hole.kind, "BlindCone", "{hole:?}");
    assert!((hole.depth_mm - 4.).abs() <= ROUNDING, "{hole:?}");
    assert!((hole.diameter_mm - 2.).abs() <= ROUNDING);
    assert_eq!(
        hole.steps
            .iter()
            .map(|s| s.kind.as_str())
            .collect::<Vec<_>>(),
        ["Counterbore", "Cylinder", "ConeTip"]
    );
    assert_eq!(hole.steps[0].max_radius_mm, Some(2.));
    let stable = |record: &str| {
        drilled
            .debug_entity_by_record_key(record.parse().expect("a record key"))
            .expect("a face of the part")
            .stable_entity_id()
            .to_string()
    };
    assert_eq!(
        hole.steps[0].faces,
        [stable("Face(9v1)"), stable("Face(10v1)")]
    );
    assert_eq!(hole.steps[1].max_radius_mm, Some(1.));
    for id in &hole.faces {
        let parsed = id.parse().expect("a stable face id");
        drilled
            .entity_by_stable_id(&parsed)
            .expect("a face of the part");
    }
    assert!(matches!(
        session.resolve("drilled", &hole.id),
        Ok(FeatureRef::Hole { .. })
    ));
    assert_eq!(
        first,
        session.features("drilled", None).expect("cached features")
    );
    assert_eq!(
        first,
        golf_session::FeatureAnalysis::build(&drilled, &drilled, "drilled", 3)
            .expect("fresh analysis")
    );
    let encoded = serde_json::to_value(&first).expect("feature JSON");
    assert_eq!(encoded["holes"][0]["id"], "Hole(1v3)");
    assert_eq!(encoded["holes"][0]["entry"], json!([0., 0., 5.]));
    assert_eq!(encoded["holes"][0]["steps"][0]["max_radius_mm"], 2.);
    assert_eq!(hole.axis.origin, [0., 0., 5.]);
    assert_eq!(hole.entry, [0., 0., 5.]);
    let feature = json!({"part": "drilled", "id": hole.id});
    let params = Render {
        show_features: vec![serde_json::from_value(feature.clone()).expect("feature reference")],
        size: [64, 48],
        ..Render::default()
    };
    let reply = session.render(&params, &Renderer::cpu(), &mut NoEvents);
    let resolved = &ok(&reply)["resolved_render"];
    assert!(ok(&reply).get("kernel_only").is_none());
    assert_eq!(resolved["section"], json!([[-1., 0., 0., 0.]]));
    assert_eq!(
        resolved["highlight"]["drilled"],
        json!(records(&drilled, &hole.faces))
    );
    let frame = resolved["frame_box"].as_array().expect("feature frame");
    assert_eq!(
        [&frame[0], &frame[1], &frame[3], &frame[4], &frame[5]],
        [&json!(-4.), &json!(-4.), &json!(4.), &json!(4.), &json!(9.)]
    );
    const TIP_FRAME_ROUNDING: f64 = 1e-12;
    assert!((frame[2].as_f64().expect("bottom") + 3.6).abs() <= TIP_FRAME_ROUNDING);
    assert_eq!(resolved["section_ghost"], false);
    assert_eq!(resolved["views"][0], json!([-1., 0., 0.]));
    let normal = Vector3::new(-1., 0., 0.);
    let (forward, up) = golf_session::render::Direction::Vector(normal).look();
    let right = forward.cross(up).normalize();
    let angled = (normal + right * 0.5 + up * 0.5).normalize();
    assert_eq!(resolved["views"][1], json!(angled.to_array()));
    assert_eq!(
        resolved["views"].as_array().expect("feature views").len(),
        2
    );
    assert_eq!(resolved["parts"], json!(["drilled"]));
    assert_eq!(reply.outputs.len(), 2);
    let image = pixels(&reply.outputs[0].bytes);
    assert!(
        image
            .0
            .chunks_exact(4)
            .any(|pixel| pixel[..3] == [232, 105, 0]),
        "drill faces must be visible in the image"
    );
    let explicit = session.render(
        &Render {
            views: Some(vec![golf_live_protocol::View::Named(
                golf_live_protocol::NamedView::Top,
            )]),
            frame_box: Some([-5., -5., -5., 5., 5., 5.]),
            ..params.clone()
        },
        &Renderer::cpu(),
        &mut NoEvents,
    );
    assert_eq!(ok(&explicit)["resolved_render"]["views"], json!(["top"]));
    assert_eq!(
        ok(&explicit)["resolved_render"]["frame_box"],
        json!([-5., -5., -5., 5., 5., 5.])
    );
    let appended = session.render(
        &Render {
            section: vec![[1., 0., 0., -2.]],
            section_ghost: true,
            ..params.clone()
        },
        &Renderer::cpu(),
        &mut NoEvents,
    );
    assert_eq!(
        ok(&appended)["resolved_render"]["section"],
        json!([[1., 0., 0., -2.], [-1., 0., 0., 0.]])
    );
    assert_eq!(ok(&appended)["resolved_render"]["section_ghost"], true);
    assert_eq!(
        ok(&appended)["resolved_render"]["views"][0],
        json!([-1., 0., 0.])
    );
    let excess = session.render(
        &Render {
            section: vec![[1., 0., 0., 0.]; 3],
            ..params.clone()
        },
        &Renderer::cpu(),
        &mut NoEvents,
    );
    assert_eq!(excess.value["error"]["kind"], "bad_request");
    assert!(
        excess.value["error"]["message"]
            .as_str()
            .expect("error message")
            .contains("three")
    );
    let stale = session.render(
        &Render {
            show_features: vec![
                serde_json::from_value(json!({"part": "drilled", "id": "Hole(1v2)"}))
                    .expect("old id"),
            ],
            ..params
        },
        &Renderer::cpu(),
        &mut NoEvents,
    );
    assert!(
        stale.value["error"]["message"]
            .as_str()
            .expect("error message")
            .contains("rerun features")
    );
    assert!(matches!(
        session.resolve("drilled", "Hole(1v2)"),
        Err(FeatureLookupError::WrongVersion {
            found: 2,
            expected: 3
        })
    ));
    assert!(matches!(
        session.resolve("other", "Hole(1v3)"),
        Err(FeatureLookupError::UnknownPart(_))
    ));
    assert!(matches!(
        session.resolve("drilled", "Wall(999v3)"),
        Err(FeatureLookupError::NoSuchOrdinal(_))
    ));
    assert!(matches!(
        session.resolve("drilled", "Hole(0v3)"),
        Err(FeatureLookupError::Malformed(_))
    ));
}

#[test]
fn features_find_the_thin_floor_of_a_pocket() {
    const ROUNDING: f64 = 1e-3;
    let block = Part::cuboid(10., 10., 5., None).expect("a block");
    let mut pocket = Part::cuboid(2., 2., 4.2, None).expect("a pocket");
    pocket
        .move_by(&Location::translation(0., 0., 0.4).expect("finite location"))
        .expect("the fixture operation accepts");
    let mut part = block;
    part.cut(&pocket).expect("a pocket cut");
    let mut session = Session::new();
    session
        .commit(&mut run_of(&[("pocket", &part)]))
        .expect("commit");
    let found = session.features("pocket", Some(7)).expect("features");
    assert_eq!(found.thin_walls.len(), 1, "{found:?}");
    let wall = &found.thin_walls[0];
    assert_eq!(wall.id, "Wall(1v7)");
    assert!((wall.thickness_mm - 0.8).abs() <= ROUNDING, "{wall:?}");
    let expected = wall_view(&WallGeometry {
        points: wall.nearest_points,
        thickness: wall.thickness_mm,
        face_axes: [None, None],
        faces: records(&part, &wall.faces),
        context_radius: 0.,
    })
    .expect("thin planar wall has a section");
    let reply = session.render(
        &Render {
            show_features: vec![
                serde_json::from_value(json!({"part": "pocket", "id": wall.id}))
                    .expect("wall reference"),
            ],
            size: [64, 48],
            ..Render::default()
        },
        &Renderer::cpu(),
        &mut NoEvents,
    );
    assert_eq!(
        ok(&reply)["resolved_render"]["section"],
        json!([expected.plane])
    );
    assert_eq!(
        ok(&reply)["resolved_render"]["highlight"]["pocket"],
        json!(expected.highlight)
    );
    assert_eq!(
        ok(&reply)["resolved_render"]["frame_box"],
        json!(expected.frame_box)
    );
    let view = &ok(&reply)["resolved_render"]["views"][0];
    assert_ne!(view, &json!(expected.plane[..3]));
    let value = ok(&reply);
    let reflected = value["resolved_render"]["views"]
        .as_array()
        .expect("two views");
    assert_eq!(reflected.len(), 2);
    assert_eq!(reply.outputs.len(), 2);
    assert_ne!(reply.outputs[0].bytes, reply.outputs[1].bytes);
    for (output, colour) in reply.outputs.iter().zip([[240, 108, 0], [117, 53, 0]]) {
        assert!(
            pixels(&output.bytes)
                .0
                .chunks_exact(4)
                .any(|pixel| pixel[..3] == colour),
            "both views must show a highlighted wall face"
        );
    }
    assert_eq!(reflected[0][0], reflected[1][0]);
    assert_eq!(
        reflected[0][2].as_f64(),
        reflected[1][2].as_f64().map(|z| -z)
    );
    assert!(matches!(
        session.resolve("pocket", &wall.id),
        Ok(FeatureRef::Wall { .. })
    ));
    assert_eq!(
        found,
        session.features("pocket", None).expect("cached result")
    );
    session.set_feature_version(8);
    assert!(matches!(
        session.resolve("pocket", "Wall(1v7)"),
        Err(FeatureLookupError::WrongVersion {
            found: 7,
            expected: 8
        })
    ));
    assert!(matches!(
        session.resolve("pocket", "Wall(1v8)"),
        Err(FeatureLookupError::Unavailable(_))
    ));
}

#[test]
fn walls_are_listed_thinnest_first_without_changing_their_ids() {
    let block = Part::cuboid(20., 10., 5., None).expect("a block");
    let pockets = [(-5., 4.2), (5., 3.8)].map(|(x, depth)| {
        let mut part = Part::cuboid(2., 2., depth, None).expect("a pocket");
        part.move_by(&Location::translation(x, 0., (5. - depth) / 2.).expect("finite location"))
            .expect("the fixture operation accepts");
        part
    });
    let part = pockets.into_iter().fold(block, |mut part, pocket| {
        part.cut(&pocket).expect("pocket cut");
        part
    });
    let mut session = Session::new();
    session
        .commit(&mut run_of(&[("pockets", &part)]))
        .expect("commit");
    let features = session.features("pockets", Some(4)).expect("walls");
    let walls = &features.thin_walls;
    assert_eq!(walls.len(), 2, "{walls:?}");
    const WALL_ROUNDING: f64 = 1e-3;
    for (wall, expected) in walls.iter().zip([0.8, 1.2]) {
        assert!(
            (wall.thickness_mm - expected).abs() <= WALL_ROUNDING,
            "{wall:?}"
        );
    }
    for wall in walls {
        assert!(
            matches!(session.resolve("pockets", &wall.id), Ok(FeatureRef::Wall { info, .. }) if info == wall)
        );
    }
}

#[test]
fn features_report_the_face_skipped_by_partial_meshing() {
    let (mut session, front, _) = session_without_a_front();
    let reply = session.handle(
        r#"{"method":"features","params":{"part":"box","version":1}}"#,
        &Renderer::cpu(),
        &mut NoEvents,
    );
    assert_eq!(
        ok(&reply)["skipped"],
        json!([format!(
            "Face(FaceKey({}v{})): face FaceKey({}v{}) could not be triangulated: \
             no boundary encloses the region",
            front.index, front.version, front.index, front.version
        )])
    );
}

#[test]
fn two_features_merge_display_section_and_request_highlight() {
    let part = plate();
    let mut run = run_of(&[("plate", &part)]);
    run.set_display(serde_json::from_value(json!({"section": [[1, 0, 0, 0]]})).expect("display"))
        .expect("valid section");
    let mut session = Session::new();
    session.commit(&mut run).expect("commit");
    let features = session.features("plate", Some(9)).expect("holes");
    let first = &features.holes[0];
    let second = features
        .holes
        .iter()
        .skip(1)
        .find(|hole| hole.entry[0] == first.entry[0])
        .expect("two holes in the same section plane");
    let highlight = first.faces[0].clone();
    let reply = session.render(
        &Render {
            show_features: [first, second]
                .map(|hole| {
                    serde_json::from_value(json!({"part":"plate","id":hole.id})).expect("reference")
                })
                .to_vec(),
            highlight: vec![highlight.clone()],
            size: [64, 48],
            ..Render::default()
        },
        &Renderer::cpu(),
        &mut NoEvents,
    );
    let resolved = &ok(&reply)["resolved_render"];
    assert_eq!(
        resolved["section"],
        json!([[1., 0., 0., 0.], [-1., 0., 0., 12.], [-1., 0., 0., 12.]])
    );
    let faces = resolved["highlight"]["plate"]
        .as_array()
        .expect("highlighted faces");
    let expected = records(&part, std::slice::from_ref(&highlight))
        .into_iter()
        .chain(records(&part, &first.faces))
        .chain(records(&part, &second.faces))
        .fold(Vec::new(), |mut ids, face| {
            if !ids.contains(&face) {
                ids.push(face);
            }
            ids
        });
    assert_eq!(
        faces,
        &expected.into_iter().map(Value::from).collect::<Vec<_>>()
    );
}

#[test]
fn feature_highlights_only_the_named_part_and_reports_lookup_errors() {
    let mut session = Session::new();
    let first = plate();
    session
        .commit(&mut run_of(&[("first", &first), ("second", &plate())]))
        .expect("two matching parts");
    let features = session.features("first", Some(9)).expect("analyze first");
    assert_eq!(
        features
            .holes
            .iter()
            .map(|hole| [hole.entry[0], hole.entry[1]])
            .collect::<Vec<_>>(),
        vec![[-12., -8.], [-12., 8.], [12., -8.], [12., 8.]]
    );
    for hole in &features.holes {
        assert!(
            matches!(session.resolve("first", &hole.id), Ok(FeatureRef::Hole { info, .. }) if info == hole)
        );
    }
    let id = features
        .holes
        .first()
        .expect("plate has a through hole")
        .id
        .clone();
    let params = Render {
        show_features: vec![
            serde_json::from_value(json!({"part": "first", "id": id})).expect("reference"),
        ],
        size: [64, 48],
        ..Render::default()
    };
    let reply = session.render(&params, &Renderer::cpu(), &mut NoEvents);
    assert_eq!(
        ok(&reply)["resolved_render"]["highlight"]["first"],
        json!(records(&first, &features.holes[0].faces))
    );
    assert_eq!(
        ok(&reply)["resolved_render"]["highlight"]["second"],
        json!([])
    );

    let unknown = session.render(
        &Render {
            show_features: vec![
                serde_json::from_value(json!({"part": "missing", "id": id})).expect("reference"),
            ],
            ..params.clone()
        },
        &Renderer::cpu(),
        &mut NoEvents,
    );
    assert_eq!(unknown.value["error"]["kind"], "not_found");
    let not_drawn = session.render(
        &Render {
            parts: Some(vec!["second".into()]),
            ..params.clone()
        },
        &Renderer::cpu(),
        &mut NoEvents,
    );
    assert!(
        not_drawn.value["error"]["message"]
            .as_str()
            .expect("error")
            .contains("not drawn")
    );
    let unknown_id = session.render(
        &Render {
            show_features: vec![
                serde_json::from_value(json!({"part": "first", "id": "Hole(999v9)"}))
                    .expect("reference"),
            ],
            ..params
        },
        &Renderer::cpu(),
        &mut NoEvents,
    );
    assert_eq!(unknown_id.value["error"]["kind"], "not_found");
}

#[test]
fn show_with_a_highlight_id_the_part_lacks_is_an_error() {
    let mut run = Run::new();
    assert_eq!(
        run.show(
            &cuboid(),
            golf_session::ShowOptions {
                name: Some("box".into()),
                style: ShowStyle {
                    highlight: vec!["Face(999v1)".parse().expect("an id")],
                    ..ShowStyle::default()
                },
                ..Default::default()
            }
        ),
        Err(ShowError::NoSuchId {
            part: "box".into(),
            id: "Face(999v1)".into()
        })
    );
}

#[test]
fn show_with_a_vertex_highlight_is_an_error() {
    let part = cuboid();
    let id = part.vertices()[0].debug_record_key();
    let mut run = Run::new();
    assert_eq!(
        run.show(
            &part,
            golf_session::ShowOptions {
                style: ShowStyle {
                    highlight: vec![id],
                    ..ShowStyle::default()
                },
                ..Default::default()
            }
        ),
        Err(ShowError::VertexHighlight(id.to_string()))
    );
}

#[test]
fn show_faint_and_hidden_is_an_error() {
    let mut run = Run::new();
    assert_eq!(
        run.show(
            &cuboid(),
            golf_session::ShowOptions {
                name: Some("box".into()),
                style: ShowStyle {
                    faint: true,
                    hidden: true,
                    ..ShowStyle::default()
                },
                ..Default::default()
            }
        ),
        Err(ShowError::FaintAndHidden("box".into()))
    );
}

#[test]
fn styles_do_not_change_step_or_metrics() {
    let session = Session::new();
    let mut plain = run_of(&[("box", &cuboid())]);
    let before = session.check_run(&mut plain, &Renderer::cpu(), false, &mut NoEvents);
    let part = cuboid();
    let face = part.faces()[0].debug_record_key();
    let mut styled = Run::new();
    styled
        .show(
            &part,
            golf_session::ShowOptions {
                name: Some("box".into()),
                style: ShowStyle {
                    faint: true,
                    highlight: vec![face],
                    ..ShowStyle::default()
                },
                ..Default::default()
            },
        )
        .expect("a styled part");
    styled
        .set_display(serde_json::from_value(json!({"view": "top"})).expect("display"))
        .expect("a display");
    let after = session.check_run(&mut styled, &Renderer::cpu(), false, &mut NoEvents);
    let file = |reply: &golf_session::Reply| {
        reply
            .outputs
            .iter()
            .find(|o| o.name == "parts/box.step")
            .expect("STEP file")
            .bytes
            .clone()
    };
    assert_eq!(file(&before), file(&after));
    assert_eq!(ok(&before)["parts"], ok(&after)["parts"]);
    let mut hidden = Run::new();
    hidden
        .show(
            &cuboid(),
            golf_session::ShowOptions {
                name: Some("box".into()),
                style: ShowStyle {
                    hidden: true,
                    ..ShowStyle::default()
                },
                ..Default::default()
            },
        )
        .expect("a hidden part");
    let checked = session.check_run(&mut hidden, &Renderer::cpu(), false, &mut NoEvents);
    assert_eq!(file(&before), file(&checked));
    assert_eq!(ok(&before)["parts"], ok(&checked)["parts"]);
}

#[test]
fn render_uses_the_shown_styles() {
    let mut run = Run::new();
    run.show(
        &cuboid(),
        golf_session::ShowOptions {
            name: Some("a".into()),
            ..Default::default()
        },
    )
    .expect("a");
    run.show(
        &plate(),
        golf_session::ShowOptions {
            name: Some("b".into()),
            style: ShowStyle {
                hidden: true,
                ..ShowStyle::default()
            },
            ..Default::default()
        },
    )
    .expect("b");
    let draw = |shown: &[golf_session::Shown], params: &Render| {
        golf_session::render_parts(
            shown,
            &Display::default(),
            params,
            &Renderer::cpu(),
            &mut NoEvents,
        )
        .expect("render")
        .views[0]
            .png
            .clone()
    };
    let plain = run_of(&[("a", &cuboid()), ("b", &plate())]);
    assert_eq!(
        draw(run.shown(), &Render::default()),
        draw(
            plain.shown(),
            &Render {
                hidden: vec!["b".into()],
                ..Render::default()
            }
        )
    );
}

#[test]
fn render_uses_the_display_record() {
    let mut run = run_of(&[("box", &cuboid())]);
    run.set_display(
        serde_json::from_value(json!({
            "view": "top", "section": [[0, 0, -1, 0]]
        }))
        .expect("display"),
    )
    .expect("valid display");
    let rendered = golf_session::render_parts(
        run.shown(),
        run.display(),
        &Render::default(),
        &Renderer::cpu(),
        &mut NoEvents,
    )
    .expect("render");
    assert_eq!(rendered.views[0].label, "top");
    assert_eq!(
        at(&pixels(&rendered.views[0].png), 400, 300),
        section_fill()
    );
}

#[test]
fn request_values_replace_the_display_record() {
    let mut run = run_of(&[("box", &cuboid())]);
    run.set_display(serde_json::from_value(json!({"view": "top"})).expect("display"))
        .expect("valid display");
    let rendered = golf_session::render_parts(
        run.shown(),
        run.display(),
        &Render {
            views: Some(vec![golf_live_protocol::View::Named(
                golf_live_protocol::NamedView::Front,
            )]),
            ..Render::default()
        },
        &Renderer::cpu(),
        &mut NoEvents,
    )
    .expect("render");
    assert_eq!(rendered.views[0].label, "front");
}

#[test]
fn a_render_with_no_renderer_names_its_images_and_resolves_the_request_without_drawing() {
    let mut session = Session::new();
    session
        .commit(&mut run_of(&[("box", &cuboid())]))
        .expect("a run with parts");
    let views = |names: &[&str]| {
        Some(
            names
                .iter()
                .map(|name| serde_json::from_value(json!(name)).expect("a named view"))
                .collect(),
        )
    };
    let each = session.render(
        &Render {
            views: views(&["top", "iso"]),
            ..Render::default()
        },
        &Renderer::unavailable(),
        &mut NoEvents,
    );
    assert_eq!(
        ok(&each)["images"],
        json!([{"file": "view_1_top.png", "view": "top"}, {"file": "view_2_iso.png", "view": "iso"}])
    );
    assert_eq!(ok(&each)["renderer"], json!({"name": "none"}));
    assert_eq!(ok(&each)["resolved_render"]["views"], json!(["top", "iso"]));
    assert_eq!(ok(&each)["resolved_render"]["parts"], json!(["box"]));
    assert!(each.outputs.is_empty());
    let sheet = session.render(
        &Render {
            sheet: true,
            ..Render::default()
        },
        &Renderer::unavailable(),
        &mut NoEvents,
    );
    assert_eq!(
        ok(&sheet)["images"],
        json!([{"file": "sheet.png", "views": ["top", "front", "right", "iso"]}])
    );
    assert_eq!(ok(&sheet)["resolved_render"]["sheet"], true);
    assert!(sheet.outputs.is_empty());
}

#[test]
fn committed_render_keeps_the_display_record() {
    let mut run = run_of(&[("box", &cuboid())]);
    run.set_display(
        serde_json::from_value(json!({
            "view": "top", "section": [[0, 0, -1, 0]]
        }))
        .expect("display"),
    )
    .expect("valid display");
    let mut session = Session::new();
    session.commit(&mut run).expect("a run with parts");
    let reply = session.render(&Render::default(), &Renderer::cpu(), &mut NoEvents);
    assert_eq!(ok(&reply)["images"][0]["view"], "top");
    assert_eq!(ok(&reply)["resolved_render"]["views"], json!(["top"]));
    assert_eq!(
        ok(&reply)["resolved_render"]["section"],
        json!([[0., 0., -1., 0.]])
    );
    assert_eq!(ok(&reply)["resolved_render"]["parts"], json!(["box"]));
    assert_eq!(reply.outputs.len(), 1);
    let whole = run_of(&[("box", &cuboid())]);
    let whole = golf_session::render_parts(
        whole.shown(),
        whole.display(),
        &Render {
            views: Some(vec![golf_live_protocol::View::Named(
                golf_live_protocol::NamedView::Top,
            )]),
            ..Render::default()
        },
        &Renderer::cpu(),
        &mut NoEvents,
    )
    .expect("whole box");
    assert_ne!(reply.outputs[0].bytes, whole.views[0].png);
}

#[test]
fn display_cuts_reach_stage_render_results_and_keep_the_same_png() {
    for ghost in [false, true] {
        let mut run = run_of(&[("box", &cuboid())]);
        let section = json!([[1., 0., 0., 0.], [0., 0., 1., 0.]]);
        run.set_display(
            serde_json::from_value(json!({
                "view":"front", "section":section, "section_ghost":ghost
            }))
            .expect("script display with two cuts"),
        )
        .expect("valid display");
        let params = Render {
            size: [100, 100],
            ..Render::default()
        };
        let displayed = golf_session::render_parts(
            run.shown(),
            run.display(),
            &params,
            &Renderer::cpu(),
            &mut NoEvents,
        )
        .expect("display cuts render a PNG");
        let explicit: Render = serde_json::from_value(json!({
            "views":["front"], "section":section, "section_ghost":ghost, "size":[100, 100]
        }))
        .expect("equivalent explicit PNG request");
        let requested = golf_session::render_parts(
            run.shown(),
            &Display::default(),
            &explicit,
            &Renderer::cpu(),
            &mut NoEvents,
        )
        .expect("explicit cuts render a PNG");
        assert_eq!(displayed.views[0].png, requested.views[0].png);
        let mut session = Session::new();
        session.commit(&mut run).expect("commit the script display");
        let reply = session.render(&params, &Renderer::unavailable(), &mut NoEvents);
        let resolved = &ok(&reply)["resolved_render"];
        assert_eq!(resolved["section"], section);
        assert_eq!(resolved["section_ghost"], ghost);
        assert_eq!(resolved["parts"], json!(["box"]));
        assert_eq!(resolved["views"], json!(["front"]));
        assert!(resolved.get("sections").is_none());
        assert!(resolved.get("feature_section").is_none());
        assert!(
            reply.outputs.is_empty(),
            "the stage result needs no PNG renderer"
        );
    }
}

#[test]
fn display_replaces_earlier_display_and_rejects_bad_planes() {
    let mut run = Run::new();
    run.set_display(serde_json::from_value(json!({"view": "top"})).expect("display"))
        .expect("valid display");
    assert!(matches!(
        run.set_display(
            serde_json::from_value(json!({
                "section": [[0, 0, 0, 0]]
            }))
            .expect("display")
        ),
        Err(ShowError::BadDisplay(_))
    ));
    assert_eq!(
        run.display().view,
        Some(golf_live_protocol::View::Named(
            golf_live_protocol::NamedView::Top
        ))
    );
    run.set_display(Display::default()).expect("empty display");
    assert_eq!(run.display(), &Display::default());
}

#[test]
fn request_frame_replaces_the_display_frame_box() {
    let run = run_of(&[("box", &cuboid())]);
    let display: Display = serde_json::from_value(json!({
        "frame_box": [-1, -1, -1, 1, 1, 1]
    }))
    .expect("display");
    let params = Render {
        frame: vec!["box".into()],
        ..Render::default()
    };
    let result = golf_session::render_parts(
        run.shown(),
        &display,
        &params,
        &Renderer::cpu(),
        &mut NoEvents,
    );
    assert!(result.is_ok(), "request frame replaces the display box");
}

#[test]
fn the_preview_uses_the_display_section() {
    let session = Session::new();
    let mut plain = run_of(&[("box", &cuboid())]);
    let before = session.check_run(&mut plain, &Renderer::cpu(), true, &mut NoEvents);
    let mut cut = run_of(&[("box", &cuboid())]);
    cut.set_display(serde_json::from_value(json!({"section": [[0, 0, 1, 0]]})).expect("display"))
        .expect("valid display");
    let after = session.check_run(&mut cut, &Renderer::cpu(), true, &mut NoEvents);
    let png = |reply: &golf_session::Reply| {
        reply
            .outputs
            .iter()
            .find(|o| o.name == "preview.png")
            .expect("preview")
            .bytes
            .clone()
    };
    assert_ne!(png(&before), png(&after));
}

#[test]
fn two_parts_with_the_same_highlight_id_through_show_keep_their_own_highlights() {
    for both in [false, true] {
        let mut run = Run::new();
        for (name, x) in [("a", -10.), ("b", 10.)] {
            let mut part = Part::cuboid(10., 10., 10., None).expect("cube");
            part.move_by(&Location::translation(x, 0., 0.).expect("finite location"))
                .expect("the movement is rigid");
            let face = part.faces()[0].debug_record_key();
            run.show(
                &part,
                golf_session::ShowOptions {
                    name: Some(name.into()),
                    style: ShowStyle {
                        highlight: if name == "a" || both {
                            vec![face]
                        } else {
                            Vec::new()
                        },
                        ..ShowStyle::default()
                    },
                    ..Default::default()
                },
            )
            .expect("a part with its own highlight");
        }
        let params = serde_json::from_value(json!({
            "views": ["front"], "size": [200, 200], "frame_box": [-20, -10, -10, 20, 10, 10]
        }))
        .expect("render request");
        let rendered = golf_session::render_parts(
            run.shown(),
            run.display(),
            &params,
            &Renderer::cpu(),
            &mut NoEvents,
        )
        .expect("two parts render");
        let image = pixels(&rendered.views[0].png);
        assert_eq!(at(&image, 55, 100), [221, 100, 0]);
        assert_eq!(at(&image, 145, 100) == [221, 100, 0], both);
    }
}

fn ok(reply: &golf_session::Reply) -> Value {
    assert!(reply.is_ok(), "{}", reply.value);
    reply.value["ok"].clone()
}

struct Phases(Vec<Phase>);

impl Events for Phases {
    fn progress(&mut self, phase: Phase) {
        self.0.push(phase);
    }
}

#[test]
fn a_checked_run_gives_metrics_a_report_step_files_and_a_preview() {
    let session = Session::new();
    let mut run = run_of(&[
        ("plate", &plate()),
        ("rounded", &rounded()),
        ("box", &cuboid()),
    ]);
    let mut phases = Phases(Vec::new());
    let reply = session.check_run(&mut run, &Renderer::cpu(), true, &mut phases);
    let value = ok(&reply);
    assert_eq!(value["status"], "ok");
    let parts = value["parts"].as_array().expect("a list of parts");
    assert_eq!(
        parts.iter().map(|p| p["name"].clone()).collect::<Vec<_>>(),
        vec![json!("plate"), json!("rounded"), json!("box")]
    );
    for part in parts {
        assert_eq!(part["validation"]["valid"], true, "{part}");
        assert_eq!(
            part["validation"]["layers"].as_array().map(Vec::len),
            Some(4)
        );
    }
    let volume = parts[2]["metrics"]["volume"]
        .as_f64()
        .expect("a box has a volume");
    assert!((volume - 6000.).abs() < VOLUME_ROUNDING, "{volume}");
    let names = reply
        .outputs
        .iter()
        .map(|o| o.name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        vec![
            "parts/plate.step",
            "parts/rounded.step",
            "parts/box.step",
            "parts/assembly.step",
            "model.golf-transfer",
            "preview.png"
        ]
    );
    assert_eq!(value["preview"]["file"], "preview.png");
    assert_eq!(value["preview"]["renderer"]["name"], "golf_render");
    let each_part = [Phase::Measure, Phase::Mesh, Phase::Validate, Phase::Step];
    assert_eq!(
        phases.0,
        [each_part; 3]
            .concat()
            .into_iter()
            .chain([Phase::Step, Phase::Step, Phase::Render])
            .collect::<Vec<_>>()
    );
}

#[test]
fn a_checked_run_writes_a_transfer_file_of_its_parts() {
    let session = Session::new();
    let mut run = run_of(&[("plate", &plate()), ("box", &cuboid())]);
    let reply = session.check_run(&mut run, &Renderer::cpu(), false, &mut NoEvents);
    assert_eq!(
        ok(&reply)["transfer"],
        json!({ "file": "model.golf-transfer" })
    );
    let file = reply
        .outputs
        .iter()
        .find(|o| o.name == "model.golf-transfer")
        .expect("the run writes a transfer file");
    let read = api::import_transfer(&file.bytes).expect("the file reads back");
    assert_eq!(
        read.parts
            .iter()
            .map(|p| p.name().map(str::to_owned))
            .collect::<Vec<_>>(),
        [Some("plate".to_owned()), Some("box".to_owned())]
    );
}

fn transfer_tree(bytes: &[u8]) -> String {
    use golf::transfer::Assembly;
    use golf::transfer::Child;
    use golf::transfer::File;
    fn tree(assembly: &Assembly, child: Child) -> String {
        match child {
            Child::Leaf(id) => assembly
                .leaves
                .iter()
                .find(|leaf| leaf.id == id)
                .expect("known leaf")
                .name
                .clone(),
            Child::Node(id) => {
                let node = assembly
                    .nodes
                    .iter()
                    .find(|node| node.id == id)
                    .expect("known node");
                format!(
                    "{}({})",
                    node.name,
                    node.children
                        .iter()
                        .map(|&c| tree(assembly, c))
                        .collect::<Vec<_>>()
                        .join(",")
                )
            }
        }
    }
    let File::Model { model } = File::from_bytes(bytes).expect("a transfer file") else {
        panic!("expected a model");
    };
    let assembly = model.assembly;
    tree(&assembly, Child::Node(assembly.root))
}

#[test]
fn a_shown_group_keeps_its_nesting_in_the_transfer_file() {
    let session = Session::new();
    let mut run = Run::new();
    let pencil = api::Group {
        name: "pencil".into(),
        members: vec![
            named_member(plate(), "barrel"),
            api::Member::Group(api::Group {
                name: "tip".into(),
                members: vec![named_member(cuboid(), "lead")],
            }),
        ],
    };
    run.show_group(&pencil, None, None)
        .expect("a group of new parts");
    run.show(
        &rounded(),
        golf_session::ShowOptions {
            name: Some("loose".into()),
            ..Default::default()
        },
    )
    .expect("a part");
    assert_eq!(run.names(), ["barrel", "lead", "loose"]);
    let reply = session.check_run(&mut run, &Renderer::cpu(), false, &mut NoEvents);
    let value = ok(&reply);
    assert_eq!(value["parts"][0]["groups"], json!(["pencil"]));
    assert_eq!(value["parts"][1]["groups"], json!(["pencil", "tip"]));
    assert_eq!(value["parts"][2]["groups"], json!([]));
    let file = reply
        .outputs
        .iter()
        .find(|o| o.name == "model.golf-transfer")
        .expect("the run writes a transfer file");
    assert_eq!(
        transfer_tree(&file.bytes),
        "assembly(loose,pencil(barrel,tip(lead)))"
    );
}

#[test]
fn same_named_group_occurrences_stay_separate_but_named_part_groups_combine() {
    let mut run = Run::new();
    let group = api::Group {
        name: "root".into(),
        members: vec![
            api::Member::Group(api::Group {
                name: "same".into(),
                members: vec![named_member(cuboid(), "one")],
            }),
            api::Member::Group(api::Group {
                name: "same".into(),
                members: vec![named_member(plate(), "two")],
            }),
        ],
    };
    let source = api::export_group(&group).expect("an assembly of two groups");
    let imported =
        api::import_step(source.as_bytes(), &Default::default()).expect("the assembly reads back");
    run.show_group(&imported.group, None, None)
        .expect("distinct parts");
    run.show_group(
        &api::Group {
            name: "root".into(),
            members: vec![named_member(cuboid(), "three")],
        },
        None,
        None,
    )
    .expect("another group with the same name");
    for name in ["four", "five"] {
        run.show(
            &cuboid(),
            golf_session::ShowOptions {
                name: Some(name.into()),
                group: Some("named".into()),
                ..Default::default()
            },
        )
        .expect("ordinary parts share a named group");
    }
    let mut session = Session::new();
    let checked = session.check_run(&mut run, &Renderer::cpu(), false, &mut NoEvents);
    ok(&checked);
    const EXPECTED: &str = "assembly(named(four,five),root(same(one),same(two)),root(three))";
    let transfer = checked
        .outputs
        .iter()
        .find(|o| o.name == "model.golf-transfer")
        .expect("the run writes a transfer");
    assert_eq!(transfer_tree(&transfer.bytes), EXPECTED);
    let step = checked
        .outputs
        .iter()
        .find(|o| o.name == "parts/assembly.step")
        .expect("the run writes the assembly STEP");
    let imported =
        api::import_step(&step.bytes, &Default::default()).expect("the assembly STEP reads back");
    let step_transfer =
        api::export_transfer(&imported.group, 0.1, 15.).expect("the imported STEP exports");
    assert_eq!(transfer_tree(&step_transfer), EXPECTED);
    session.commit(&mut run).expect("a checked run commits");
    let exported = session.export(
        &golf_live_protocol::Export {
            format: golf_live_protocol::Format::Transfer,
            parts: None,
            threads: None,
        },
        &mut NoEvents,
    );
    ok(&exported);
    assert_eq!(transfer_tree(&exported.outputs[0].bytes), EXPECTED);
}

#[test]
fn a_failed_group_returns_its_names_and_empty_part_names_use_the_normal_fallback() {
    let mut run = Run::new();
    let products = api::Group {
        name: "file".into(),
        members: vec![named_member(plate(), ""), named_member(cuboid(), "")],
    };
    // A group that fails gives back the names it took.
    let shown = cuboid();
    run.show(
        &shown,
        golf_session::ShowOptions {
            name: Some("kept".into()),
            ..Default::default()
        },
    )
    .expect("a part");
    let failing = api::Group {
        name: "failing".into(),
        members: vec![
            named_member(plate(), ""),
            api::Member::Part(std::sync::Arc::new(shown.snapshot())),
        ],
    };
    assert!(matches!(
        run.show_group(&failing, None, None),
        Err(ShowError::ShownTwice(_))
    ));
    run.show_group(&products, None, None)
        .expect("parts without names take `part`");
    assert_eq!(run.names()[..], ["kept", "part", "part_2"]);
}

#[test]
fn a_group_with_a_part_already_shown_shows_none_of_its_parts() {
    let mut run = Run::new();
    let shared = cuboid();
    run.show(
        &shared,
        golf_session::ShowOptions {
            name: Some("first".into()),
            ..Default::default()
        },
    )
    .expect("a part");
    let group = api::Group {
        name: "again".into(),
        members: vec![
            named_member(plate(), "new"),
            api::Member::Part(std::sync::Arc::new(shared.snapshot())),
        ],
    };
    assert!(matches!(
        run.show_group(&group, None, None),
        Err(ShowError::ShownTwice(_))
    ));
    assert_eq!(run.names(), ["first"]);
}

#[test]
fn a_run_without_styles_writes_no_display() {
    let session = Session::new();
    let mut part = cuboid();
    let mut run = run_of(&[("box", &part)]);
    let reply = session.check_run(&mut run, &Renderer::cpu(), false, &mut NoEvents);
    let file = reply
        .outputs
        .iter()
        .find(|output| output.name == "model.golf-transfer")
        .expect("the run writes a transfer file");
    let chord = (10_f64.powi(2) + 20_f64.powi(2) + 30_f64.powi(2)).sqrt() * 1e-3;
    let group = api::Group {
        name: "assembly".to_owned(),
        members: vec![api::Member::Shown {
            part: part.snapshot().into(),
            name: "box".into(),
            colour: None,
        }],
    };
    let expected = api::export_transfer(&group, chord, 15.).expect("the plain transfer exports");

    assert_eq!(transfer_tree(&file.bytes), transfer_tree(&expected));
    let read = |bytes| {
        let golf::transfer::File::Model { model } =
            golf::transfer::File::from_bytes(bytes).expect("transfer decodes")
        else {
            panic!("expected a complete model");
        };
        model
    };
    assert_eq!(read(&file.bytes).parts, read(&expected).parts);
    assert_eq!(
        api::import_transfer(&file.bytes)
            .expect("the file reads back")
            .display,
        None
    );
    let before = part.snapshot();
    part.set_name("edited source").expect("rename source part");
    let delta = api::transfer_change(&before, &part, chord, 15.).expect("source change");
    let golf::transfer::File::Change { change } =
        golf::transfer::File::from_bytes(&delta).expect("change file")
    else {
        panic!("expected change");
    };
    let mut model = read(&file.bytes);
    let source_root = model.assembly.nodes[0].occurrence_id;
    let source_use = model.script_uses.as_ref().expect("script uses")[0].occurrence_id;
    model
        .apply(&change)
        .expect("the shown source version is present");
    assert_eq!(model.assembly.nodes[0].occurrence_id, source_root);
    assert_eq!(model.assembly.leaves[0].occurrence_id, source_use);
    assert_eq!(
        model.script_uses.as_ref().expect("script uses")[0].occurrence_id,
        source_use
    );
    let fresh = session.check_run_without_preview(&mut run_of(&[("box", &part)]), &mut NoEvents);
    let bytes = &fresh
        .outputs
        .iter()
        .find(|out| out.name == "model.golf-transfer")
        .expect("fresh run file")
        .bytes;
    let replayed = golf::transfer::File::Model { model }
        .to_bytes()
        .expect("replayed file");
    assert_eq!(transfer_tree(&replayed), transfer_tree(bytes));
    assert_eq!(read(&replayed).parts, read(bytes).parts);
    assert_ne!(read(bytes).assembly.nodes[0].occurrence_id, source_root);
}

#[test]
fn the_run_transfer_file_holds_the_display_record() {
    let session = Session::new();
    let mut run = Run::new();
    run.show(
        &cuboid(),
        golf_session::ShowOptions {
            name: Some("a".into()),
            ..Default::default()
        },
    )
    .expect("a part");
    run.show(
        &plate(),
        golf_session::ShowOptions {
            name: Some("b".into()),
            style: ShowStyle {
                faint: true,
                ..ShowStyle::default()
            },
            ..Default::default()
        },
    )
    .expect("a faint part");
    run.set_display(serde_json::from_value(json!({"section": [[0, 0, 1, 0]]})).expect("a display"))
        .expect("a valid display");
    let reply = session.check_run(&mut run, &Renderer::cpu(), false, &mut NoEvents);
    let file = reply
        .outputs
        .iter()
        .find(|o| o.name == "model.golf-transfer")
        .expect("the run writes a transfer file");
    let read = api::import_transfer(&file.bytes).expect("the file reads back");
    let display = read.display.expect("a display record");
    assert_eq!(display.parts.len(), 1);
    assert_eq!(display.parts[0].name, "b");
    assert!(display.parts[0].faint);
    assert!(!display.parts[0].hidden);
    assert_eq!(display.parts[0].highlight, Vec::<String>::new());
    assert_eq!(display.section, vec![[0., 0., 1., 0.]]);
}

#[test]
fn the_transfer_export_writes_one_file_of_the_chosen_parts() {
    let mut session = Session::new();
    let mut run = run_of(&[("plate", &plate()), ("box", &cuboid())]);
    let _ = ok(&session.check_run(&mut run, &Renderer::cpu(), false, &mut NoEvents));
    session.commit(&mut run).expect("the run has parts");
    let params = serde_json::from_value(json!({ "format": "transfer" })).expect("an export");
    let reply = session.export(&params, &mut NoEvents);
    assert_eq!(
        ok(&reply)["files"],
        json!([{ "file": "assembly.golf-transfer", "parts": ["plate", "box"] }])
    );
    assert_eq!(reply.outputs.len(), 1);
}

#[test]
fn showing_a_part_twice_or_a_name_twice_is_an_error() {
    let mut run = Run::new();
    let part = cuboid();
    run.show(
        &part,
        golf_session::ShowOptions {
            name: Some("a".into()),
            ..Default::default()
        },
    )
    .expect("the first show");
    assert_eq!(
        run.show(
            &part,
            golf_session::ShowOptions {
                name: Some("b".into()),
                ..Default::default()
            }
        ),
        Err(ShowError::ShownTwice("a".into()))
    );
    assert_eq!(
        run.show(
            &plate(),
            golf_session::ShowOptions {
                name: Some("a".into()),
                ..Default::default()
            }
        ),
        Err(ShowError::NameTaken("a".into()))
    );
    assert_eq!(
        run.show(
            &plate(),
            golf_session::ShowOptions {
                name: Some("assembly".into()),
                ..Default::default()
            }
        ),
        Err(ShowError::Assembly)
    );
    let mut files = Run::new();
    files
        .show(
            &plate(),
            golf_session::ShowOptions {
                name: Some("a b".into()),
                ..Default::default()
            },
        )
        .expect("a name with a space");
    assert_eq!(
        files.show(
            &rounded(),
            golf_session::ShowOptions {
                name: Some("a_b".into()),
                ..Default::default()
            }
        ),
        Err(ShowError::SameFile("a_b".into(), "a b".into()))
    );
    run.show(&plate(), Default::default())
        .expect("an unnamed part");
    run.show(&rounded(), Default::default()).expect("another");
    assert_eq!(run.names(), vec!["a", "part", "part_2"]);
}

#[test]
fn parts_shown_by_their_own_names_are_numbered_where_a_name_is_taken() {
    // As a STEP file's two instances of one part, and a part named as the assembly's file.
    let mut run = Run::new();
    for part in [
        {
            let mut part = cuboid();
            part.set_name("cover").expect("the part can be named");
            part
        },
        {
            let mut part = plate();
            part.set_name("cover").expect("the part can be named");
            part
        },
        {
            let mut part = rounded();
            part.set_name("Cover").expect("the part can be named");
            part
        },
        {
            let mut part = cuboid();
            part.set_name("assembly").expect("the part can be named");
            part
        },
    ] {
        run.show(&part, Default::default())
            .expect("a part with its own name");
    }
    assert_eq!(
        run.names(),
        vec!["cover", "cover_2", "Cover_3", "assembly_2"]
    );
    assert_eq!(
        run.show(
            &plate(),
            golf_session::ShowOptions {
                name: Some("cover".into()),
                ..Default::default()
            }
        ),
        Err(ShowError::NameTaken("cover".into()))
    );
}

#[test]
fn commit_makes_the_run_the_sessions_parts_and_leaves_it_empty() {
    let mut session = Session::new();
    let mut run = run_of(&[("box", &cuboid())]);
    session.commit(&mut run).expect("a run with a part");
    assert_eq!(session.names(), vec!["box"]);
    assert!(run.is_empty());
    assert_eq!(session.commit(&mut run), Err(golf_session::NothingToCommit));
    assert_eq!(session.names(), vec!["box"]);
}

#[test]
fn checking_a_run_leaves_the_sessions_parts_unchanged() {
    let mut session = Session::new();
    session
        .commit(&mut run_of(&[("box", &cuboid())]))
        .expect("a run with a part");
    let before = session.names();
    let mut run = run_of(&[("plate", &plate())]);
    let reply = session.check_run(&mut run, &Renderer::unavailable(), true, &mut NoEvents);
    let value = ok(&reply);
    assert!(value["preview"]["unavailable"].is_string(), "{value}");
    assert_eq!(value["status"], "ok");
    assert_eq!(session.names(), before);
}

#[test]
fn an_empty_run_is_an_error() {
    let session = Session::new();
    let reply = session.check_run(
        &mut Run::new(),
        &Renderer::unavailable(),
        false,
        &mut NoEvents,
    );
    assert_eq!(reply.value["error"]["kind"], "no_show");
}

#[test]
fn the_listing_gives_the_axis_of_each_hole_and_of_its_rims() {
    let mut session = Session::new();
    session
        .commit(&mut run_of(&[("plate", &plate())]))
        .expect("a run with a part");
    let listing = ok(&session.inspect("plate", None, false));
    let axes = |list: &str, kind: &str| {
        listing["entities"][list]
            .as_array()
            .expect("a list")
            .iter()
            .filter(|e| e["kind"] == kind)
            .map(|e| {
                let origin = e["axis"]["origin"].as_array().expect("an origin");
                let along = e["axis"]["direction"][2].as_f64().expect("a direction");
                let [x, y, z] = [0, 1, 2].map(|i| origin[i].as_f64().expect("a number"));
                // Rounded, to compare places within rounding.
                [x, y, z, along.abs()].map(|v| (v * 1e6).round() / 1e6)
            })
            .collect::<Vec<_>>()
    };
    let mut holes = axes("faces", "Cylinder");
    holes.sort_by(|a, b| a.partial_cmp(b).expect("finite"));
    assert_eq!(
        holes,
        [
            [-12., -8., 0., 1.],
            [-12., 8., 0., 1.],
            [12., -8., 0., 1.],
            [12., 8., 0., 1.]
        ]
    );
    let mut rims = axes("edges", "Circle");
    rims.sort_by(|a, b| a.partial_cmp(b).expect("finite"));
    assert_eq!(rims.len(), 8);
    assert_eq!(rims[0], [-12., -8., -2.5, 1.]);
    assert_eq!(rims[7], [12., 8., 2.5, 1.]);
    let flat = listing["entities"]["faces"]
        .as_array()
        .expect("faces")
        .iter()
        .find(|f| f["kind"] == "Plane")
        .expect("a flat face");
    assert_eq!(flat["axis"], Value::Null);
}

#[test]
fn the_listing_gives_the_ends_of_a_face_s_marks() {
    let mut part = cuboid();
    let top = part
        .faces()
        .highest(&part, &api::Axis::Z)
        .expect("a box has a top")[0];
    let chain = api::Chain::polyline(&[api::Point2::new(-2., -3.), api::Point2::new(3., 4.)])
        .and_then(|c| c.moved(&Location::translation(0., 0., 15.)?))
        .expect("a line on the top");
    part.add_mark(&top, &chain).expect("the line marks the top");
    let mut session = Session::new();
    session
        .commit(&mut run_of(&[("box", &part)]))
        .expect("a run with a part");
    let listing = ok(&session.inspect("box", None, false));
    let faces = listing["entities"]["faces"].as_array().expect("faces");
    let marked = faces
        .iter()
        .filter(|f| f.get("marks").is_some())
        .collect::<Vec<_>>();
    assert_eq!(marked.len(), 1);
    assert_eq!(marked[0]["id"], top.stable_entity_id().to_string());
    assert_eq!(
        marked[0]["debug_record"],
        top.debug_record_key().to_string()
    );
    let ends = marked[0]["marks"][0]
        .as_array()
        .expect("a mark's ends")
        .iter()
        .map(|p| [0, 1, 2].map(|i| (p[i].as_f64().expect("a number") * 1e6).round() / 1e6))
        .collect::<Vec<_>>();
    assert_eq!(ends, [[-2., -3., 15.], [3., 4., 15.]]);
}

#[test]
fn ids_in_the_listing_are_found_again_in_the_part() {
    let mut session = Session::new();
    let part = plate();
    session
        .commit(&mut run_of(&[("plate", &part)]))
        .expect("a run with a part");
    let listing = ok(&session.inspect("plate", None, false));
    let faces = listing["entities"]["faces"].as_array().expect("faces");
    let edges = listing["entities"]["edges"].as_array().expect("edges");
    assert_eq!(faces.len(), part.faces().len());
    // Each entity's stable id and exact record name the same entity of the part.
    for entity in faces.iter().chain(edges) {
        let id: api::StableEntityId = entity["id"]
            .as_str()
            .expect("an id")
            .parse()
            .expect("a stable id");
        let record: api::EntityId = entity["debug_record"]
            .as_str()
            .expect("a record")
            .parse()
            .expect("a record key");
        assert_eq!(
            part.entity_by_stable_id(&id)
                .expect("the listed entity is in the part")
                .debug_record_key(),
            record
        );
    }
    let first = faces[0]["id"].as_str().expect("an id").to_owned();
    let only = ok(&session.inspect("plate", Some(std::slice::from_ref(&first)), false));
    assert_eq!(only["entities"]["faces"][0]["id"], json!(first));
    let summary = ok(&session.inspect("plate", None, true));
    assert_eq!(summary["entities"]["faces"]["Plane"], 6);
    assert_eq!(summary["entities"]["faces"]["Cylinder"], 4);
    // A record key is not a public id: refused, with the diagnostic route, in a list too.
    let record = faces[0]["debug_record"]
        .as_str()
        .expect("a record")
        .to_owned();
    let refused = session.inspect("plate", Some(&[first.clone(), record.clone()]), false);
    assert_eq!(refused.value["error"]["kind"], "bad_request");
    let message = refused.value["error"]["message"]
        .as_str()
        .expect("a message");
    assert!(
        message.contains(&format!("--debug-record-key '{record}'")),
        "{message}"
    );
    // The diagnostic route reads the record and gives its stable id.
    let mut debug = |keys: &[&str]| {
        session.handle_without_render(
            &json!({"method": "inspect", "params": {"part": "plate", "debug_record_keys": keys}})
                .to_string(),
            &mut golf_session::NoEvents,
        )
    };
    let by_record = ok(&debug(&[&record]));
    assert_eq!(by_record["entities"]["faces"][0]["id"], json!(first));
    assert_eq!(debug(&["Face(999v1)"]).value["error"]["kind"], "not_found");
    assert_eq!(debug(&[&first]).value["error"]["kind"], "bad_request");
    let missing = format!(
        "Face#999999@{}",
        first.split_once('@').expect("a history").1
    );
    assert_eq!(
        session.inspect("plate", Some(&[missing]), false).value["error"]["kind"],
        "not_found"
    );
    assert_eq!(
        session.inspect("lid", None, false).value["error"]["kind"],
        "not_found"
    );
}

/// A part read from an STL file of these triangles, so its edges are those of the mesh.
fn from_triangles(points: &[[f64; 3]], triangles: &[[u32; 3]]) -> Part {
    let mesh = api::Mesh {
        points: points.iter().map(|&p| Point3::from_array(p)).collect(),
        triangles: triangles.to_vec(),
        unique_faces: Vec::new(),
        triangle_face_indices: Vec::new(),
        deviation: None,
        open_edges: Vec::new(),
        issues: Vec::new(),
    };
    api::import_stl(&mesh_files::write_stl(&[&mesh]), 1.).expect("an STL file of triangles")
}

const TETRAHEDRON: [[f64; 3]; 4] = [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];

fn layer(report: &Value) -> (Value, Vec<Value>) {
    let failed = report["layers"]
        .as_array()
        .and_then(|l| l.last())
        .expect("at least one layer");
    (
        report["failed"].clone(),
        failed["findings"]
            .as_array()
            .expect("findings")
            .iter()
            .map(|f| f["kind"].clone())
            .collect(),
    )
}

fn validation(part: Part) -> Value {
    let mut session = Session::new();
    session
        .commit(&mut run_of(&[("part", &part)]))
        .expect("a run with a part");
    ok(&session.validate("part", None, &mut NoEvents))["validation"].clone()
}

#[test]
fn an_open_mesh_is_a_sheet_whose_free_edges_are_not_findings() {
    // A tetrahedron without its bottom face.
    let open = from_triangles(&TETRAHEDRON, &[[0, 1, 3], [0, 3, 2], [1, 2, 3]]);
    let report = validation(open);
    assert_eq!(report["valid"], true, "{report}");
    assert_eq!(report["layers"][1]["findings"], json!([]));
    assert_eq!(report["counts"]["sheets"], 1);
}

#[test]
fn a_closed_part_with_a_seam_passes_the_shells_layer() {
    // A cylinder whose side is one face, which uses its seam edge twice.
    let read = api::import_step(include_bytes!("data/cylinder.step"), &Default::default())
        .expect("the file reads");
    let [part] = read.parts.as_slice() else {
        panic!("one part, not {}", read.parts.len());
    };
    let seam = part
        .edges()
        .iter()
        .find(|e| e.faces(part).is_ok_and(|f| f.len() == 1))
        .cloned()
        .expect("the side's seam, the one edge of a single face");
    assert_eq!(seam.uses(part), Ok(2));
    let report = validation(part.snapshot());
    assert_eq!(report["valid"], true, "{report}");
}

/// Three triangular faces on one edge, from the origin along x, built with the kernel's records
/// directly, as no operation makes such a part.
fn three_faces_on_one_edge() -> Part {
    use std::sync::Arc;

    use golf::geometry::Curve;
    use golf::geometry::Line;
    use golf::geometry::Placed;
    use golf::geometry::Plane;
    use golf::geometry::SpaceCurve;
    use golf::geometry::Surface;
    use golf::geometry::Umm;
    use golf::part::BASE_TOLERANCE;
    use golf::part::Coedge;
    use golf::part::Operation;

    let mut operation = Operation::construction().expect("a new part stream is available");
    let mut batch = operation.batch().expect("construction can be staged");
    let mut vertex = |p: Point3| {
        batch
            .add_vertex(p, BASE_TOLERANCE)
            .expect("the tolerance is a length")
    };
    let (a, b) = (Point3::ZERO, Point3::X);
    let shared = [vertex(a), vertex(b)];
    let tips = [Point3::Y, -Point3::Y, Point3::Z].map(|p| (p, vertex(p)));
    let edge = |batch: &mut golf::part::Batch<'_>, from: (Point3, _), to: (Point3, _)| {
        let (line, isometry) = Line::between(&from.0, &to.0).expect("the points differ");
        let curve = Arc::new(SpaceCurve::free(
            Curve::Line(line),
            golf::spaces::Rigid::new(isometry).expect("finite fixture placement"),
        ));
        batch
            .add_placed_edge(
                &curve,
                (Umm(0.), Umm((to.0 - from.0).length())),
                [from.1, to.1],
                BASE_TOLERANCE,
            )
            .expect("the vertices exist")
    };
    let along = edge(&mut batch, (a, shared[0]), (b, shared[1]));
    let mut faces = Vec::new();
    for (i, tip) in tips.into_iter().enumerate() {
        let to_tip = edge(&mut batch, (b, shared[1]), tip);
        let back = edge(&mut batch, tip, (a, shared[0]));
        let coedge = |edge, reversed| Coedge::new(edge, reversed);
        // Every other face runs the shared edge the other way.
        let reversed = i % 2 == 1;
        let loop_ = match reversed {
            false => vec![
                coedge(along, false),
                coedge(to_tip, false),
                coedge(back, false),
            ],
            true => vec![
                coedge(back, true),
                coedge(to_tip, true),
                coedge(along, true),
            ],
        };
        let normal = (b - a).cross(tip.0 - a).normalize();
        let normal = if reversed { -normal } else { normal };
        let (plane, isometry) = Plane::about(a, normal, b - a).expect("the corners make a plane");
        let surface = Arc::new(Placed::new(
            Surface::Plane(plane),
            golf::spaces::Rigid::new(isometry).expect("finite fixture placement"),
        ));
        faces.push(
            batch
                .add_placed_face(&surface, true, vec![loop_], BASE_TOLERANCE)
                .expect("the loop joins up"),
        );
    }
    let shell = batch.add_shell(faces).expect("three faces in one shell");
    batch
        .add_body(shell, Vec::new(), None)
        .expect("owned shell");
    batch
        .materialize()
        .expect("the nonmanifold topology has valid references");
    let (committed, _) = operation
        .commit()
        .expect("nonmanifold faces are structurally permitted");
    Part::from_part(committed).expect("committed part")
}

#[test]
fn an_edge_of_three_faces_fails_the_shells_layer() {
    let report = validation(three_faces_on_one_edge());
    let (failed, kinds) = layer(&report);
    assert_eq!(failed, "shells");
    assert_eq!(
        kinds
            .iter()
            .filter(|k| **k == json!("NonManifoldEdge"))
            .count(),
        1,
        "{kinds:?}"
    );
    assert_eq!(kinds.iter().filter(|k| **k == json!("FreeEdge")).count(), 6);
}

/// A box's faces as a sheet missing its top: an open surface with no inside.
fn open_box_sheet() -> Part {
    let mut part = golf::ops::cuboid(2., 2., 2.).expect("the box is valid").0;
    part.edit(|op| {
        let (key, body) = op.part()?.bodies().next().expect("the box's body");
        let bounding = body.bounding;
        let faces = op.part()?.shell(bounding)?.face_keys().collect::<Vec<_>>();
        let mut batch = op.batch()?;
        let body = batch.body(key)?;
        batch.remove_body(body)?;
        let shell = batch.shell(bounding)?;
        batch.remove_shell(shell)?;
        let kept = faces[..5]
            .iter()
            .map(|&face| batch.face(face))
            .collect::<Result<Vec<_>, _>>()?;
        let top = batch.face(faces[5])?;
        batch.remove_face(top)?;
        let shell = batch.add_shell(kept)?;
        batch.add_sheet(shell, None)?;
        batch.materialize()?;
        op.remove_unused()
    })
    .expect("the box becomes an open sheet");
    Part::from_part(part).expect("a part of a sheet")
}

#[test]
fn a_sheet_passes_the_shells_layer_and_is_counted_and_checked_as_expected() {
    let sheet = open_box_sheet();
    let report = validation(open_box_sheet());
    assert_eq!(report["valid"], true, "{report}");
    // The mesh's open sides are the sheet's free edges, so the mesh layer has nothing to warn of.
    assert_eq!(report["warning"], Value::Null, "{report}");
    assert_eq!(report["counts"]["solids"], 0);
    assert_eq!(report["counts"]["sheets"], 1);
    let expect = |sheets| {
        let mut session = Session::new();
        let mut run = Run::new();
        run.show(
            &sheet,
            golf_session::ShowOptions {
                name: Some("sheet".into()),
                sheets: Some(sheets),
                ..Default::default()
            },
        )
        .expect("a part");
        session.commit(&mut run).expect("a run with a part");
        ok(&session.validate("sheet", None, &mut NoEvents))["validation"].clone()
    };
    assert_eq!(expect(1)["valid"], true);
    let wrong = expect(2);
    assert_eq!(wrong["failed"], "structure");
    assert_eq!(
        wrong["layers"][3]["findings"][0]["message"],
        "the part has 1 sheets, where the script expected 2"
    );
}

#[test]
fn two_separate_solids_fail_the_structure_layer_when_one_was_expected() {
    let mut two = cuboid();
    two.fuse(&{
        let mut part = cuboid();
        part.move_by(&Location::translation(50., 0., 0.).expect("finite location"))
            .expect("the fixture operation accepts");
        part
    })
    .expect("a fuse of two boxes apart");
    let mut session = Session::new();
    let mut run = Run::new();
    run.show(
        &two,
        golf_session::ShowOptions {
            name: Some("two".into()),
            solids: Some(1),
            ..Default::default()
        },
    )
    .expect("a part");
    session.commit(&mut run).expect("a run with a part");
    let report = ok(&session.validate("two", None, &mut NoEvents))["validation"].clone();
    assert_eq!(report["failed"], "structure");
    assert_eq!(report["counts"]["solids"], 2);
}

#[test]
fn every_export_reads_back_closed() {
    let mut session = Session::new();
    session
        .commit(&mut run_of(&[
            ("plate", &plate()),
            ("rounded", &rounded()),
            ("box", &cuboid()),
        ]))
        .expect("a run with parts");
    // GLB also writes assembly.glb, of every part.
    for (format, count) in [("step", 3), ("stl", 3), ("glb", 4)] {
        let params = serde_json::from_value(json!({"format": format})).expect("an export");
        let reply = session.export(&params, &mut NoEvents);
        let value = ok(&reply);
        let files = value["files"].as_array().expect("files");
        assert_eq!(files.len(), count);
        for f in files {
            assert_eq!(f["check"]["ok"], true, "{format}: {f}");
        }
        assert_eq!(reply.outputs.len(), count);
    }
}

#[test]
fn an_export_notes_threads_in_step_and_cuts_them_only_where_asked() {
    let rod = Part::threaded_rod("M6", 10., None, None).expect("an M6 rod");
    let mut session = Session::new();
    session
        .commit(&mut run_of(&[("rod", &rod)]))
        .expect("a run with a rod");
    let export = |format: &str, threads: Option<&str>| {
        let params = serde_json::from_value(json!({"format": format, "threads": threads}))
            .expect("an export");
        session.export(&params, &mut NoEvents)
    };
    let noted = |reply: &golf_session::Reply| {
        let value = ok(reply);
        assert_eq!(value["files"][0]["check"]["ok"], true, "{value}");
        String::from_utf8(reply.outputs[0].bytes.clone())
            .expect("STEP is text")
            .contains("SHAPE_ASPECT(")
    };
    assert!(noted(&export("step", None)));
    assert!(noted(&export("step", Some("cosmetic"))));
    assert!(!noted(&export("step", Some("modelled"))));
    // A mesh's volume is within a hundredth of the part's at the run's chord.
    let meshed = |threads, part: &Part| {
        let reply = export("stl", threads);
        let value = ok(&reply);
        assert_eq!(value["files"][0]["check"]["ok"], true, "{value}");
        let volume = golf::facets::read_stl(&reply.outputs[0].bytes)
            .expect("the STL reads back")
            .volume()
            .expect("a closed mesh has a volume");
        let expected = part.volume().expect("the part has a volume");
        assert!(
            (volume - expected).abs() < expected / 100.,
            "{volume} for {expected}"
        );
    };
    let cut = rod
        .with_threads_modelled()
        .expect("the rod's thread is cut");
    meshed(None, &rod);
    meshed(Some("cosmetic"), &rod);
    meshed(Some("modelled"), &cut);
    let [plain, grooved] = [&rod, &cut].map(|p| p.volume().expect("a volume"));
    assert!(grooved < plain - 1., "{grooved} is not below {plain}");
    let refused = export("transfer", Some("modelled"));
    assert!(!refused.is_ok());
    assert_eq!(
        refused.value["error"]["kind"], "bad_request",
        "{}",
        refused.value
    );
}

#[test]
fn the_assembly_glb_holds_every_part_by_group() {
    let mut session = Session::new();
    let mut run = Run::new();
    run.show(
        &cuboid(),
        golf_session::ShowOptions {
            name: Some("Gantry beam 20x60".into()),
            group: Some("context".into()),
            ..Default::default()
        },
    )
    .expect("a part");
    run.show(
        &plate(),
        golf_session::ShowOptions {
            name: Some("plate".into()),
            ..Default::default()
        },
    )
    .expect("a part");
    session.commit(&mut run).expect("a run with parts");
    let params = serde_json::from_value(json!({"format": "glb"})).expect("an export");
    let reply = session.export(&params, &mut NoEvents);
    let value = ok(&reply);
    assert_eq!(
        value["files"][2],
        json!({
            "file": "assembly.glb",
            "parts": ["Gantry beam 20x60", "plate"],
            "check": {"ok": true, "parts": 2, "open": []},
        })
    );
    let assembly = reply
        .outputs
        .iter()
        .find(|o| o.name == "assembly.glb")
        .expect("assembly.glb");
    let (document, _) = glb_chunks(&assembly.bytes);
    assert_eq!(document["scenes"][0]["nodes"], json!([1, 2]));
    assert_eq!(
        document["nodes"],
        json!([
            {"name": "Gantry beam 20x60", "mesh": 0, "extras": {"name": "Gantry beam 20x60", "group": "context"}},
            {"name": "plate", "mesh": 1, "extras": {"name": "plate"}},
            {"name": "context", "children": [0], "extras": {"name": "context"}},
        ])
    );
}

/// A GLB file's JSON and binary chunks.
fn glb_chunks(bytes: &[u8]) -> (Value, &[u8]) {
    let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().expect("four bytes"));
    let text = word(12) as usize;
    let document = serde_json::from_slice(&bytes[20..20 + text]).expect("the JSON chunk");
    let bin = 20 + text + 8;
    (document, &bytes[bin..bin + word(bin - 8) as usize])
}

#[test]
fn a_glb_file_names_its_nodes_and_holds_their_triangles() {
    let mesh = cuboid().mesh(0.1, 15.).expect("a box meshes");
    let glb = mesh_files::write_glb(&[
        mesh_files::GlbPart {
            name: "one",
            mesh: &mesh,
            colour: None,
            group: None,
        },
        mesh_files::GlbPart {
            name: "two",
            mesh: &mesh,
            colour: Some(api::Colour {
                red: 1.,
                green: 0.,
                blue: 0.,
                alpha: None,
            }),
            group: None,
        },
    ]);
    let nodes = mesh_files::read_glb(&glb).expect("the file reads back");
    assert_eq!(
        nodes.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(),
        vec!["one", "two"]
    );
    for (_, m) in &nodes {
        assert_eq!(m.triangles().len(), mesh.triangles.len());
        assert!(m.is_closed());
    }
    // Each point has a copy for each of its faces, whose normal is that face's: a box's corner
    // has three, each along an axis.
    let (document, bin) = glb_chunks(&glb);
    assert_eq!(
        document["meshes"][0]["primitives"][0]["extras"]["golf_faces"],
        json!(
            mesh.triangle_record_keys()
                .map(|id| id.to_string())
                .collect::<Vec<_>>()
        )
    );
    let attributes = &document["meshes"][0]["primitives"][0]["attributes"];
    let accessor = &document["accessors"][attributes["NORMAL"].as_u64().expect("normals") as usize];
    let count = accessor["count"].as_u64().expect("a count") as usize;
    assert_eq!(
        document["accessors"][attributes["POSITION"].as_u64().expect("positions") as usize]["count"],
        count
    );
    let view = &document["bufferViews"][accessor["bufferView"].as_u64().expect("a view") as usize];
    let at = view["byteOffset"].as_u64().expect("an offset") as usize;
    let normals = bin[at..at + 12 * count]
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes(b.try_into().expect("four bytes")))
        .collect::<Vec<_>>();
    for normal in normals.chunks_exact(3) {
        let along = normal
            .iter()
            .filter(|x| (x.abs() - 1.).abs() < NORMAL_ROUNDING)
            .count();
        let across = normal.iter().filter(|x| x.abs() < NORMAL_ROUNDING).count();
        assert_eq!((along, across), (1, 2), "{normal:?}");
    }
    let stl = golf::facets::read_stl(&mesh_files::write_stl(&[&mesh])).expect("an STL file");
    assert_eq!(stl.triangles().len(), mesh.triangles.len());
    assert!(stl.is_closed());
}

/// The image's pixels as RGBA, and its width.
/// The look's section fill as 8-bit RGB.
fn section_fill() -> [u8; 3] {
    golf_render::look::look()
        .section_fill
        .map(|c| (c.clamp(0., 1.) * 255.).round() as u8)
}

fn pixels(png_bytes: &[u8]) -> (Vec<u8>, usize) {
    let (width, _, buffer) = golf_session::render::decode_png(png_bytes).expect("an RGBA PNG");
    (buffer, width as usize)
}

fn at((pixels, width): &(Vec<u8>, usize), x: usize, y: usize) -> [u8; 3] {
    let i = (y * width + x) * 4;
    [pixels[i], pixels[i + 1], pixels[i + 2]]
}

fn front(session: &mut Session, extra: Value) -> golf_session::Reply {
    let mut params = json!({"views": ["front"], "size": [200, 200]});
    params
        .as_object_mut()
        .expect("an object")
        .extend(extra.as_object().cloned().unwrap_or_default());
    let params = serde_json::from_value(params).expect("a render");
    session.render(&params, &Renderer::cpu(), &mut NoEvents)
}

#[test]
fn render_replies_resolve_the_display_record_and_part_styles_for_the_page() {
    let face = cuboid().faces()[0].debug_record_key().to_string();
    let mut run = Run::new();
    for (name, style) in [
        (
            "ghost",
            ShowStyle {
                faint: true,
                ..ShowStyle::default()
            },
        ),
        (
            "gone",
            ShowStyle {
                hidden: true,
                ..ShowStyle::default()
            },
        ),
        (
            "marked",
            ShowStyle {
                highlight: vec![cuboid().faces()[0].debug_record_key()],
                ..ShowStyle::default()
            },
        ),
        (
            "solid",
            ShowStyle {
                highlight: vec![cuboid().faces()[0].debug_record_key()],
                opaque: true,
                ..ShowStyle::default()
            },
        ),
    ] {
        run.show(
            &cuboid(),
            golf_session::ShowOptions {
                name: Some(name.into()),
                style,
                ..Default::default()
            },
        )
        .expect("shown cube");
    }
    run.set_display(
        serde_json::from_value(json!({"view":"top","section":[[0, 0, 1, 0]],
            "section_ghost":true,"show_hidden_edges":true,"frame":["ghost"]}))
        .expect("display"),
    )
    .expect("valid display");
    let mut session = Session::new();
    session.commit(&mut run).expect("run");
    let reply = session.render(
        &Render {
            size: [64, 48],
            ..Render::default()
        },
        &Renderer::cpu(),
        &mut NoEvents,
    );
    assert!(ok(&reply).get("kernel_only").is_none());
    let resolved = &ok(&reply)["resolved_render"];
    assert_eq!(resolved["views"], json!(["top"]));
    assert_eq!(resolved["section"], json!([[0., 0., 1., 0.]]));
    assert_eq!(resolved["section_ghost"], true);
    assert_eq!(resolved["show_hidden_edges"], true);
    assert_eq!(resolved["frame"], json!(["ghost"]));
    assert_eq!(resolved["faint"], json!(["ghost"]));
    assert_eq!(resolved["hidden"], json!(["gone"]));
    assert_eq!(resolved["opaque"], json!(["solid"]));
    assert_eq!(
        resolved["highlight"],
        json!({"ghost": [], "gone": [], "marked": [face], "solid": [face]})
    );
    // The section cuts every cube that is drawn, so the page need not decide it from a box.
    assert_eq!(resolved["cut"], json!(["ghost", "marked", "solid"]));
}

#[test]
fn render_parts_draws_a_run_before_it_is_committed() {
    let mut run = run_of(&[("box", &cuboid())]);
    let rendered = golf_session::render_parts(
        run.shown(),
        run.display(),
        &Render::default(),
        &Renderer::cpu(),
        &mut NoEvents,
    )
    .expect("the shown box renders");
    let [view] = rendered.views.as_slice() else {
        panic!("one view, not {}", rendered.views.len());
    };
    assert_eq!(view.label, "iso");
    let (width, height, _) = golf_session::render::decode_png(&view.png).expect("an RGBA PNG");
    assert_eq!((width, height), (800, 600));
    assert_eq!(rendered.warnings, Vec::<String>::new());

    let mut session = Session::new();
    session.commit(&mut run).expect("the run has a part");
    let reply = session.render(&Render::default(), &Renderer::cpu(), &mut NoEvents);
    assert_eq!(reply.outputs.len(), 1);
    assert_eq!(reply.outputs[0].bytes, view.png);
}

#[test]
fn a_section_keeps_the_side_its_normal_points_to() {
    let run = run_of(&[("cube", &Part::cuboid(10., 10., 10., None).expect("cube"))]);
    let params = serde_json::from_value(json!({
        "section": [[0, 0, 1, 0]], "views": ["front"], "size": [200, 200]
    }))
    .expect("a section request");
    let rendered = golf_session::render_parts(
        run.shown(),
        run.display(),
        &params,
        &Renderer::cpu(),
        &mut NoEvents,
    )
    .expect("the section renders");
    // The cube fills the middle 90% of the image; its lower half is removed.
    let image = pixels(&rendered.views[0].png);
    assert_eq!(at(&image, 100, 150), [255, 255, 255]);
    assert_ne!(at(&image, 100, 50), [255, 255, 255]);
}

#[test]
fn a_section_view_caps_a_closed_part_in_the_section_fill() {
    let run = run_of(&[("cube", &Part::cuboid(10., 10., 10., None).expect("cube"))]);
    // Looking up at the cube from below, at the cap where the plane keeps z >= 0.
    let params = Render {
        views: Some(vec![golf_live_protocol::View::Direction([0., 0., 1.])]),
        section: vec![[0., 0., 1., 0.]],
        size: [200, 200],
        ..Render::default()
    };
    let rendered = golf_session::render_parts(
        run.shown(),
        run.display(),
        &params,
        &Renderer::cpu(),
        &mut NoEvents,
    )
    .expect("the section renders");
    assert_eq!(
        at(&pixels(&rendered.views[0].png), 100, 100),
        section_fill()
    );
}

#[test]
fn a_section_view_of_a_part_the_kernel_cannot_split_is_capped() {
    // A cylinder about z whose side is one face with its seam at y = 0: the plane through the seam
    // is one that splitting the part in the kernel does not handle.
    let read = api::import_step(include_bytes!("data/cylinder.step"), &Default::default())
        .expect("the file reads");
    let [part] = read.parts.as_slice() else {
        panic!("one part, not {}", read.parts.len());
    };
    let run = run_of(&[("cylinder", part)]);
    let params = Render {
        views: Some(vec![golf_live_protocol::View::Named(
            golf_live_protocol::NamedView::Front,
        )]),
        section: vec![[0., 1., 0., 0.]],
        size: [200, 200],
        ..Render::default()
    };
    let rendered = golf_session::render_parts(
        run.shown(),
        run.display(),
        &params,
        &Renderer::cpu(),
        &mut NoEvents,
    )
    .expect("the section renders");
    assert!(rendered.warnings.is_empty(), "{:?}", rendered.warnings);
    assert_eq!(
        at(&pixels(&rendered.views[0].png), 100, 100),
        section_fill()
    );
}

#[test]
fn section_highlights_follow_surviving_faces_from_requests_and_show() {
    let cube = Part::cuboid(10., 10., 10., None).expect("cube");
    let front = cube.faces()[0].debug_record_key();
    for section in [
        vec![[0., 0., 1., 0.]],
        vec![[0., 0., 1., 0.], [1., 0., 0., 0.]],
    ] {
        for shown_highlight in [false, true] {
            let mut run = Run::new();
            run.show(
                &cube,
                golf_session::ShowOptions {
                    name: Some("cube".into()),
                    style: ShowStyle {
                        highlight: if shown_highlight {
                            vec![front]
                        } else {
                            Vec::new()
                        },
                        ..ShowStyle::default()
                    },
                    ..Default::default()
                },
            )
            .expect("show cube");
            let params = serde_json::from_value(json!({
                "views": ["front"], "size": [200, 200], "section": section,
                "frame_box": [-5, -5, -5, 5, 5, 5],
                "highlight": if shown_highlight { vec![] } else { vec![stable(&cube, front)] }
            }))
            .expect("request");
            let rendered = golf_session::render_parts(
                run.shown(),
                run.display(),
                &params,
                &Renderer::cpu(),
                &mut NoEvents,
            )
            .expect("trimmed front face renders with a highlight");
            assert_eq!(at(&pixels(&rendered.views[0].png), 100, 55), [221, 100, 0]);
            assert!(rendered.warnings.is_empty(), "{:?}", rendered.warnings);
        }
    }
}

#[test]
fn section_highlights_follow_trimmed_edges() {
    let cube = Part::cuboid(10., 10., 10., None).expect("cube");
    let edge = cube
        .edges()
        .iter()
        .find(|edge| {
            edge.ends(&cube)
                .expect("edge endpoints")
                .iter()
                .all(|p| p.x == -5. && p.y == -5.)
        })
        .expect("front left vertical edge")
        .debug_record_key();
    for section in [
        vec![[0., 0., 1., 0.]],
        vec![[0., 0., 1., 0.], [1., 0., 0., 0.]],
    ] {
        for shown_highlight in [false, true] {
            let mut run = Run::new();
            run.show(
                &cube,
                golf_session::ShowOptions {
                    name: Some("cube".into()),
                    style: ShowStyle {
                        highlight: if shown_highlight {
                            vec![edge]
                        } else {
                            Vec::new()
                        },
                        ..ShowStyle::default()
                    },
                    ..Default::default()
                },
            )
            .expect("cube with edge highlight");
            let params = serde_json::from_value(json!({
                "views": ["front"], "size": [200, 200], "section": section,
                "frame_box": [-5, -5, -5, 5, 5, 5],
                "highlight": if shown_highlight { vec![] } else { vec![stable(&cube, edge)] }
            }))
            .expect("request");
            let image = golf_session::render_parts(
                run.shown(),
                run.display(),
                &params,
                &Renderer::cpu(),
                &mut NoEvents,
            )
            .expect("highlighted edge");
            assert_eq!(at(&pixels(&image.views[0].png), 10, 55), [255, 115, 0]);
        }
    }
}

#[test]
fn a_section_drops_fully_removed_highlights_but_rejects_unknown_ids() {
    let cube = Part::cuboid(10., 10., 10., None).expect("cube");
    let bottom = cube
        .faces()
        .iter()
        .find(|face| face.normal(&cube).expect("plane normal") == -Vector3::Z)
        .expect("bottom face")
        .debug_record_key();
    let run = run_of(&[("cube", &cube)]);
    let params = Render {
        section: vec![[0., 0., 1., 0.]],
        size: [64, 48],
        ..Render::default()
    };
    let draw = |params: &Render| {
        golf_session::render_parts(
            run.shown(),
            run.display(),
            params,
            &Renderer::cpu(),
            &mut NoEvents,
        )
    };
    let plain = draw(&params).expect("section");
    let removed = draw(&Render {
        highlight: vec![stable(&cube, bottom)],
        ..params.clone()
    })
    .expect("removed face is dropped");
    assert_eq!(plain.views[0].png, removed.views[0].png);
    let missing = format!("Face#999999@{}", cube.faces()[0].stable_entity_id().history);
    assert!(
        draw(&Render {
            highlight: vec![missing],
            ..params
        })
        .is_err()
    );
}

#[test]
fn multiple_section_planes_stop_when_the_removed_region_is_empty() {
    let run = run_of(&[("cube", &cuboid())]);
    let params = Render {
        views: Some(vec![golf_live_protocol::View::Named(
            golf_live_protocol::NamedView::Front,
        )]),
        size: [64, 48],
        ..Render::default()
    };
    let draw = |params: &Render| {
        golf_session::render_parts(
            run.shown(),
            run.display(),
            params,
            &Renderer::cpu(),
            &mut NoEvents,
        )
        .expect("section renders")
    };
    let plain = draw(&params);
    for section in [
        vec![[0., 0., 1., -100.], [1., 0., 0., 0.]],
        vec![[1., 0., 0., 0.], [0., 0., 1., -100.]],
    ] {
        let cut = draw(&Render {
            section,
            ..params.clone()
        });
        assert!(cut.warnings.is_empty(), "{:?}", cut.warnings);
        assert_eq!(cut.views[0].png, plain.views[0].png);
    }
}

#[test]
fn a_mesh_part_is_drawn_in_a_section_view_without_warnings() {
    let mesh = from_triangles(&TETRAHEDRON, &[[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]]);
    let run = run_of(&[("mesh", &mesh)]);
    let draw = |section| {
        golf_session::render_parts(
            run.shown(),
            run.display(),
            &Render {
                section,
                ..Render::default()
            },
            &Renderer::cpu(),
            &mut NoEvents,
        )
        .expect("the mesh draws")
    };
    let sectioned = draw(vec![[0., 0., 1., 0.5]]);
    assert!(sectioned.warnings.is_empty(), "{:?}", sectioned.warnings);
    assert_ne!(sectioned.views[0].png, draw(Vec::new()).views[0].png);
}

#[test]
fn a_plane_that_misses_draws_the_part_whole() {
    let run = run_of(&[("cube", &cuboid())]);
    let params = serde_json::from_value(json!({"section": [[0, 0, 1, -100]]})).expect("request");
    let rendered = golf_session::render_parts(
        run.shown(),
        run.display(),
        &params,
        &Renderer::cpu(),
        &mut NoEvents,
    )
    .expect("the whole part renders");
    assert!(rendered.warnings.is_empty(), "{:?}", rendered.warnings);
}

#[test]
fn a_section_view_passes_the_whole_part_its_planes_and_ghost_to_the_renderer() {
    struct CheckGhost;
    impl golf_render::RenderBackend for CheckGhost {
        fn describe(&self) -> golf_render::RendererInfo {
            golf_render::Renderer::cpu().describe()
        }
        fn render(
            &self,
            scene: &golf_render::Scene,
            views: &[golf_render::View],
        ) -> Result<Vec<golf_render::Image>, golf_render::RenderError> {
            // The whole cube goes to the renderer, solid, with the planes.
            let [body] = scene.bodies.as_slice() else {
                panic!("one body, not {}", scene.bodies.len());
            };
            assert_eq!(body.name, "cube");
            assert_eq!(body.style, golf_render::Style::Normal);
            assert_eq!(body.highlighted_faces.len(), 1);
            assert!(scene.section_ghost);
            assert_eq!(scene.section.len(), 1);
            golf_render::Renderer::cpu().render(scene, views)
        }
    }
    let cube = cuboid();
    let bottom = cube
        .faces()
        .iter()
        .find(|face| face.normal(&cube).expect("plane normal") == -Vector3::Z)
        .expect("bottom face")
        .debug_record_key();
    for (height, frame) in [(0., vec![]), (100., vec![]), (100., vec!["cube".into()])] {
        let mut run = Run::new();
        run.show(
            &cube,
            golf_session::ShowOptions {
                name: Some("cube".into()),
                style: ShowStyle {
                    highlight: vec![bottom],
                    ..ShowStyle::default()
                },
                ..Default::default()
            },
        )
        .expect("highlight bottom face");
        let params = Render {
            section: vec![[0., 0., 1., height]],
            section_ghost: true,
            frame,
            size: [200, 200],
            ..Render::default()
        };
        let rendered = golf_session::render_parts(
            run.shown(),
            run.display(),
            &params,
            &Renderer::new(golf_render::Renderer::new(CheckGhost)),
            &mut NoEvents,
        )
        .expect("ghost renders");
        assert!(rendered.warnings.is_empty(), "{:?}", rendered.warnings);
        let plain_run = run_of(&[("cube", &cube)]);
        let plain = golf_session::render_parts(
            plain_run.shown(),
            plain_run.display(),
            &params,
            &Renderer::cpu(),
            &mut NoEvents,
        )
        .expect("unhighlighted ghost");
        assert_eq!(rendered.views[0].png, plain.views[0].png);
        let no_ghost = golf_session::render_parts(
            plain_run.shown(),
            plain_run.display(),
            &Render {
                section_ghost: false,
                ..params
            },
            &Renderer::cpu(),
            &mut NoEvents,
        )
        .expect("no ghost");
        assert_ne!(rendered.views[1].png, no_ghost.views[1].png);
    }
}

#[test]
fn a_wholly_removed_part_has_the_pixels_of_a_faint_ghost() {
    let run = run_of(&[("cube", &cuboid())]);
    let params = serde_json::from_value(json!({
        "views": ["front"], "size": [200, 200], "section": [[0, 0, 1, 100]],
        "section_ghost": true, "frame_box": [-5, -10, -15, 5, 10, 15]
    }))
    .expect("request");
    let draw = |params: &Render| {
        golf_session::render_parts(
            run.shown(),
            run.display(),
            params,
            &Renderer::cpu(),
            &mut NoEvents,
        )
        .expect("render")
        .views[0]
            .png
            .clone()
    };
    let ghost = draw(&params);
    let faint = draw(&Render {
        section: Vec::new(),
        section_ghost: false,
        faint: vec!["cube".into()],
        ..params.clone()
    });
    let normal = draw(&Render {
        section: Vec::new(),
        section_ghost: false,
        ..params
    });
    assert_eq!(ghost, faint);
    assert_ne!(ghost, normal);
}

#[test]
fn the_default_views_of_a_section_look_at_the_section_plane() {
    let run = run_of(&[("cube", &cuboid())]);
    let params = serde_json::from_value(json!({"section": [[0, 0, 1, 0]]})).expect("request");
    let rendered = golf_session::render_parts(
        run.shown(),
        run.display(),
        &params,
        &Renderer::cpu(),
        &mut NoEvents,
    )
    .expect("the section renders");
    assert_eq!(rendered.views[0].label, "[0.0, 0.0, 1.0]");
    let (forward, up) = golf_session::render::Direction::Vector(Vector3::Z).look();
    let right = forward.cross(up).normalize();
    let angled = (Vector3::Z + right * 0.5 + up * 0.5).normalize();
    assert_eq!(rendered.views[1].label, format!("{:?}", angled.to_array()));
    assert_eq!(rendered.views.len(), 2);
}

#[test]
fn a_section_with_a_zero_normal_is_a_bad_request() {
    let run = run_of(&[("cube", &cuboid())]);
    let params =
        serde_json::from_value(json!({"section": [[0, 0, 0, 0]]})).expect("a section request");
    let error = golf_session::render_parts(
        run.shown(),
        run.display(),
        &params,
        &Renderer::cpu(),
        &mut NoEvents,
    )
    .err()
    .expect("zero normal is refused");
    assert_eq!(error.kind, golf_live_protocol::ErrorKind::BadRequest);
}

#[test]
fn a_box_seen_from_the_front_fills_its_rectangle_with_lines_along_its_outline() {
    let mut session = Session::new();
    session
        .commit(&mut run_of(&[("box", &cuboid())]))
        .expect("a run with a part");
    let reply = front(&mut session, json!({}));
    ok(&reply);
    let image = pixels(&reply.outputs[0].bytes);
    // 10 by 30 mm fills 90 % of 200 pixels' height: 6 pixels a millimetre, so x from 70 to 130
    // and y from 10 to 190.
    let white = [255, 255, 255];
    let edge = [26, 26, 31];
    // The default colour lit at 0.3 + 0.7 * 0.811, the light being 0.6 up and 0.4 left of the
    // view.
    let face = [137, 150, 166];
    assert_eq!(at(&image, 100, 100), face);
    assert_eq!(at(&image, 60, 100), white);
    assert_eq!(at(&image, 140, 100), white);
    assert_eq!(at(&image, 100, 5), white);
    assert_eq!(at(&image, 70, 100), edge);
    assert_eq!(at(&image, 130, 100), edge);
    assert_eq!(at(&image, 100, 10), edge);
    assert_eq!(at(&image, 100, 190), edge);
}

#[test]
fn a_face_colour_from_the_part_is_drawn() {
    let mut part = cuboid();
    let front_face = *part
        .faces()
        .iter()
        .find(|f| f.normal(&part).is_ok_and(|n| n.dot(Vector3::Y) < -0.99))
        .expect("a box has a face towards -y");
    part.set_face_colour(
        &front_face,
        Some(api::Colour {
            red: 1.,
            green: 0.,
            blue: 0.,
            alpha: None,
        }),
    )
    .expect("a face of the part");
    let mut session = Session::new();
    session
        .commit(&mut run_of(&[("box", &part)]))
        .expect("a run with a part");
    let image = pixels(&front(&mut session, json!({})).outputs[0].bytes);
    let [red, green, blue] = at(&image, 100, 100);
    assert!(red > 127);
    assert!(green < 51);
    assert!(blue < 51);
}

#[test]
fn a_highlighted_face_is_drawn_in_the_highlight_colour() {
    let mut session = Session::new();
    let part = cuboid();
    let front_face = part
        .faces()
        .iter()
        .find(|f| f.normal(&part).is_ok_and(|n| n.dot(Vector3::Y) < -0.99))
        .expect("a box has a face towards -y")
        .debug_record_key();
    session
        .commit(&mut run_of(&[("box", &part)]))
        .expect("a run with a part");
    let reply = front(
        &mut session,
        json!({"highlight": [stable(&part, front_face)]}),
    );
    let image = pixels(&reply.outputs[0].bytes);
    // The highlight colour, lit as the front face is.
    assert_eq!(at(&image, 100, 100), [221, 100, 0]);
    let missing = format!("Face#999999@{}", part.faces()[0].stable_entity_id().history);
    let missing = front(&mut session, json!({"highlight": [missing]}));
    assert_eq!(missing.value["error"]["kind"], "not_found");
    let record = front(&mut session, json!({"highlight": [front_face.to_string()]}));
    assert_eq!(record.value["error"]["kind"], "bad_request");
}

#[test]
fn edges_behind_a_face_are_dashed_only_when_asked_for() {
    let mut session = Session::new();
    let big = Part::cuboid(40., 40., 40., None).expect("a box of positive sizes");
    let mut small = Part::cuboid(10., 10., 10., None).expect("a box of positive sizes");
    small
        .move_by(&Location::translation(0., 40., 0.).expect("finite location"))
        .expect("the fixture operation accepts");
    session
        .commit(&mut run_of(&[("big", &big), ("small", &small)]))
        .expect("a run with parts");
    let plain = front(&mut session, json!({}));
    let dashed = front(&mut session, json!({"show_hidden_edges": true}));
    ok(&dashed);
    let (plain, dashed) = (
        pixels(&plain.outputs[0].bytes),
        pixels(&dashed.outputs[0].bytes),
    );
    // 40 mm fills 90 % of 200 pixels: 4.5 pixels a millimetre, so the small box, behind the big
    // one's front face, is outlined from 77.5 to 122.5 pixels each way.
    let face = [137, 150, 166];
    // The edge colour (#1a1a1f) mixed halfway to white: 140.5 in red and green, which the line's
    // coverage of the pixel rounds either way.
    let hidden = |c: [u8; 3]| {
        c.iter()
            .zip([140, 140, 143])
            .all(|(&c, h)| c.abs_diff(h) <= 1)
    };
    let column = (80..120)
        .map(|y| (at(&plain, 77, y), at(&dashed, 77, y)))
        .collect::<Vec<_>>();
    assert!(column.iter().all(|&(p, _)| p == face));
    assert!(column.iter().all(|&(_, d)| d == face || hidden(d)));
    assert!(column.iter().any(|&(_, d)| d == face));
    assert!(column.iter().any(|&(_, d)| hidden(d)));
    // Only pixels within one of the outlines change: the small box's, and the big box's, where its
    // back edges round to the pixels beside its front ones.
    let outline = |(lo, hi): (usize, usize), x: usize, y: usize| {
        let on = |v: usize| v.abs_diff(lo) <= 1 || v.abs_diff(hi) <= 1;
        let within = |v: usize| (lo - 1..=hi + 1).contains(&v);
        (on(x) && within(y)) || (on(y) && within(x))
    };
    let changed = (0..200)
        .flat_map(|y| (0..200).map(move |x| (x, y)))
        .filter(|&(x, y)| at(&plain, x, y) != at(&dashed, x, y))
        .filter(|&(x, y)| !outline((77, 122), x, y) && !outline((10, 190), x, y))
        .collect::<Vec<_>>();
    assert_eq!(changed, Vec::new());
}

#[test]
fn a_sheet_without_views_draws_the_four_views_of_the_preview() {
    let mut session = Session::new();
    session
        .commit(&mut run_of(&[("plate", &plate())]))
        .expect("a run with parts");
    let params = serde_json::from_value(json!({"sheet": true})).expect("a render");
    let reply = session.render(&params, &Renderer::cpu(), &mut NoEvents);
    assert_eq!(
        ok(&reply)["images"],
        json!([{"file": "sheet.png", "views": ["top", "front", "right", "iso"]}])
    );
}

#[test]
fn the_same_scene_gives_the_same_bytes() {
    let mut session = Session::new();
    session
        .commit(&mut run_of(&[("plate", &plate()), ("rounded", &rounded())]))
        .expect("a run with parts");
    let params =
        serde_json::from_value(json!({"views": ["iso", "top", [1, 2, -3]], "sheet": true}))
            .expect("a render");
    let first = session.render(&params, &Renderer::cpu(), &mut NoEvents);
    let second = session.render(&params, &Renderer::cpu(), &mut NoEvents);
    assert_eq!(first.outputs.len(), 1);
    assert_eq!(first, second);
}

#[test]
fn a_frame_fills_the_image_with_those_parts_and_still_draws_the_others() {
    let mut session = Session::new();
    session
        .commit(&mut run_of(&[("plate", &plate()), ("box", &cuboid())]))
        .expect("a run with parts");
    let reply = front(&mut session, json!({"frame": ["box"]}));
    ok(&reply);
    let image = pixels(&reply.outputs[0].bytes);
    // As when the box is alone: 6 pixels a millimetre, so the box's top and bottom edges are at
    // y 10 and 190. The plate, 40 mm wide, is drawn beyond the image's sides.
    let edge = [26, 26, 31];
    assert_eq!(at(&image, 100, 10), edge);
    assert_eq!(at(&image, 100, 190), edge);
    let plate_face = at(&image, 5, 100);
    assert_ne!(plate_face, [255, 255, 255]);
}

#[test]
fn a_frame_box_a_millimetre_wide_in_a_large_part_fills_the_image() {
    let mut session = Session::new();
    session
        .commit(&mut run_of(&[("box", &cuboid())]))
        .expect("a run with a part");
    let reply = front(
        &mut session,
        json!({"frame_box": [-0.5, -0.5, -0.5, 0.5, 0.5, 0.5]}),
    );
    ok(&reply);
    let image = pixels(&reply.outputs[0].bytes);
    let face = [137, 150, 166];
    [(5, 5), (195, 5), (100, 100), (5, 195), (195, 195)]
        .into_iter()
        .for_each(|(x, y)| assert_eq!(at(&image, x, y), face, "at {x} {y}"));
}

#[test]
fn a_frame_names_drawn_parts_only_and_not_with_a_frame_box() {
    let mut session = Session::new();
    session
        .commit(&mut run_of(&[("box", &cuboid())]))
        .expect("a run with a part");
    let mut kind = |extra: Value| front(&mut session, extra).value["error"]["kind"].clone();
    assert_eq!(kind(json!({"frame": ["nothing"]})), "not_found");
    let both = json!({"frame": ["box"], "frame_box": [0, 0, 0, 1, 1, 1]});
    assert_eq!(kind(both), "bad_request");
    assert_eq!(kind(json!({"frame_box": [0, 0, 0, 1, 1, 1]})), Value::Null);
}

#[test]
fn a_view_vector_is_the_direction_the_camera_looks_along() {
    let mut session = Session::new();
    session
        .commit(&mut run_of(&[("plate", &plate())]))
        .expect("a run with a part");
    let mut image = |view: Value| {
        front(&mut session, json!({"views": [view]})).outputs[0]
            .bytes
            .clone()
    };
    assert_eq!(image(json!([0, 0, -1])), image(json!("top")));
    assert_eq!(image(json!([-1, 1, -1])), image(json!("iso")));
    assert_eq!(image(json!([0, 0, 1])), image(json!("bottom")));
    assert_ne!(image(json!([0, 0, -1])), image(json!([0, 0, 1])));
}

#[test]
fn restoring_accepts_the_runs_parts_and_refuses_an_empty_run() {
    let mut session = Session::new();
    let mut run = run_of(&[("plate", &plate())]);
    assert_eq!(
        ok(&session.restore(&mut run, &mut NoEvents))["restored"],
        json!(["plate"])
    );
    assert!(run.is_empty());
    let mut changed = run_of(&[("lid", &cuboid())]);
    assert_eq!(
        ok(&session.restore(&mut changed, &mut NoEvents))["restored"],
        json!(["lid"])
    );
    assert_eq!(session.names(), ["lid"]);
    let reply = session.restore(&mut changed, &mut NoEvents);
    assert_eq!(reply.value["error"]["kind"], "no_show");
    assert_eq!(session.names(), ["lid"]);
}

#[test]
fn a_chord_or_image_size_out_of_range_is_a_bad_request() {
    let mut session = Session::new();
    session
        .commit(&mut run_of(&[("box", &cuboid())]))
        .expect("a run with a part");
    for chord in [0., -0.1, f64::NAN, 1e-4] {
        let reply = session.validate("box", Some(chord), &mut NoEvents);
        assert_eq!(reply.value["error"]["kind"], "bad_request", "{chord}");
    }
    for size in [[8, 600], [800, 5000]] {
        let reply = front(&mut session, json!({ "size": size }));
        assert_eq!(reply.value["error"]["kind"], "bad_request", "{size:?}");
    }
    let too_many = vec!["front"; golf_live_protocol::MAX_VIEWS + 1];
    let mut render = |params: Value| {
        let params = serde_json::from_value(params).expect("a render");
        session.render(&params, &Renderer::cpu(), &mut NoEvents)
    };
    for params in [
        json!({"views": []}),
        json!({"views": too_many}),
        json!({"views": ["front", "back", "top", "iso", "left"], "size": [4096, 4096]}),
        json!({"views": [[0, 0, 0]]}),
        json!({"views": ["front"], "highlight": ["a face"]}),
    ] {
        assert_eq!(
            render(params.clone()).value["error"]["kind"],
            "bad_request",
            "{params}"
        );
    }
}

#[test]
fn an_id_two_drawn_parts_have_is_refused() {
    // Two placements of one saved definition share its stable ids.
    let (model, mut session) = placed_twice();
    let face = model.parts[0].faces()[0].stable_entity_id().to_string();
    let reply = front(&mut session, json!({ "highlight": [face] }));
    assert_eq!(reply.value["error"]["kind"], "bad_request");
    let one = front(&mut session, json!({ "highlight": [face], "parts": ["a"] }));
    ok(&one);
}

#[test]
fn part_names_that_differ_only_in_case_are_refused() {
    let mut run = Run::new();
    run.show(
        &cuboid(),
        golf_session::ShowOptions {
            name: Some("Bracket".into()),
            ..Default::default()
        },
    )
    .expect("the first show");
    assert_eq!(
        run.show(
            &plate(),
            golf_session::ShowOptions {
                name: Some("bracket".into()),
                ..Default::default()
            }
        ),
        Err(ShowError::SameFile("bracket".into(), "Bracket".into()))
    );
    assert_eq!(
        run.show(
            &plate(),
            golf_session::ShowOptions {
                name: Some("Assembly".into()),
                ..Default::default()
            }
        ),
        Err(ShowError::Assembly)
    );
}

#[test]
fn step_files_have_the_colour_the_part_was_shown_with() {
    let red = api::Colour {
        red: 1.,
        green: 0.,
        blue: 0.,
        alpha: None,
    };
    let mut run = Run::new();
    run.show(
        &cuboid(),
        golf_session::ShowOptions {
            name: Some("box".to_owned()),
            colour: Some(red),
            ..Default::default()
        },
    )
    .expect("a part shown once");
    let reply = Session::new().check_run(&mut run, &Renderer::unavailable(), false, &mut NoEvents);
    ok(&reply);
    let mut session = Session::new();
    session.commit(&mut run).expect("a run with a part");
    let params = serde_json::from_value(json!({"format": "step"})).expect("an export");
    let exported = session.export(&params, &mut NoEvents);
    ok(&exported);
    let steps = reply.outputs.iter().filter(|o| o.name.ends_with(".step"));
    for output in steps.chain(&exported.outputs) {
        let read =
            api::import_step(&output.bytes, &Default::default()).expect("the STEP file reads back");
        assert_eq!(read.parts[0].colour(), Some(red), "{}", output.name);
    }
}

#[test]
fn a_glb_index_past_its_positions_is_refused() {
    let mesh = cuboid().mesh(0.1, 15.).expect("a box meshes");
    let mut glb = mesh_files::write_glb(&[mesh_files::GlbPart {
        name: "box",
        mesh: &mesh,
        colour: None,
        group: None,
    }]);
    // The file ends with the triangles' indices: make the last one past the positions, of which
    // there is one for each face a point is on.
    let points = mesh
        .triangles
        .iter()
        .zip(mesh.triangle_record_keys())
        .flat_map(|(t, face)| t.map(|i| (face, i)))
        .collect::<std::collections::HashSet<_>>()
        .len() as u32;
    let end = glb.len();
    glb[end - 4..].copy_from_slice(&points.to_le_bytes());
    let error = mesh_files::read_glb(&glb).expect_err("an index past the positions");
    assert_eq!(
        error.to_string(),
        format!("an index is {points}, past the primitive's {points} positions")
    );
}

#[test]
fn handle_answers_requests_as_the_worker_sends_them() {
    let mut session = Session::new();
    session
        .commit(&mut run_of(&[("box", &cuboid())]))
        .expect("a run with a part");
    let renderer = Renderer::cpu();
    let reply = session.handle(
        r#"{"id": 3, "method": "inspect", "params": {"part": "box", "summary": true}}"#,
        &renderer,
        &mut NoEvents,
    );
    assert_eq!(ok(&reply)["entities"]["faces"]["Plane"], 6);
    let reply = session.handle(
        r#"{"method": "render", "params": {"views": ["top"], "folder": "renders"}}"#,
        &renderer,
        &mut NoEvents,
    );
    assert_eq!(reply.outputs.len(), 1);
    let reply = session.handle(r#"{"method": "describe"}"#, &renderer, &mut NoEvents);
    assert_eq!(ok(&reply)["parts"], json!(["box"]));
    let reply = session.handle(r#"{"method": "explode"}"#, &renderer, &mut NoEvents);
    assert_eq!(reply.value["error"]["kind"], "bad_request");
}

#[test]
fn the_calls_without_a_renderer_draw_nothing() {
    let session = Session::new();
    let mut run = run_of(&[("box", &cuboid())]);
    let checked = session.check_run_without_preview(&mut run, &mut NoEvents);
    let with_renderer = session.check_run(&mut run, &Renderer::cpu(), false, &mut NoEvents);
    assert_eq!(checked, with_renderer);
    assert_eq!(ok(&checked)["preview"], json!({"skipped": true}));

    let mut session = Session::new();
    session.commit(&mut run).expect("a run with a part");
    let reply = session.handle_without_render(
        r#"{"method": "inspect", "params": {"part": "box", "summary": true}}"#,
        &mut NoEvents,
    );
    assert_eq!(ok(&reply)["entities"]["faces"]["Plane"], 6);
    let reply = session.handle_without_render(
        r#"{"method": "render", "params": {"views": ["top"]}}"#,
        &mut NoEvents,
    );
    assert_eq!(reply.value["error"]["kind"], "bad_request");
    assert_eq!(reply.outputs, Vec::new());
    let reply = session.handle_without_render(r#"{"method": "describe"}"#, &mut NoEvents);
    let mut described =
        ok(&session.handle(r#"{"method": "describe"}"#, &Renderer::cpu(), &mut NoEvents));
    let renderer = described
        .as_object_mut()
        .and_then(|reply| reply.remove("renderer"));
    assert!(renderer.is_some(), "describe with a renderer names it");
    assert_eq!(ok(&reply), described);
}

#[test]
fn a_highlighted_vertex_is_refused_with_why() {
    let mut session = Session::new();
    let part = cuboid();
    let vertex = part.vertices()[0].debug_record_key();
    session
        .commit(&mut run_of(&[("box", &part)]))
        .expect("a run with a part");
    let reply = front(&mut session, json!({"highlight": [stable(&part, vertex)]}));
    let error = &reply.value["error"];
    assert_eq!(error["kind"], "bad_request");
    assert!(
        error["message"]
            .as_str()
            .is_some_and(|m| m.starts_with("vertices cannot be highlighted")),
        "{error}"
    );
}

/// The 10 by 20 by 30 box with its face towards -y turned against its loop, so that face bounds
/// nothing and cannot be meshed, and that face's id.
fn box_without_its_front() -> (Part, api::EntityId) {
    let part = cuboid();
    let front = part
        .faces()
        .iter()
        .find(|f| f.normal(&part).is_ok_and(|n| n.dot(Vector3::Y) < -0.99))
        .expect("a box has a face towards -y")
        .debug_record_key();
    let mut edited = part
        .into_edit()
        .expect("start kernel edit")
        .commit()
        .expect("accepted version")
        .0;
    let key = edited
        .faces()
        .map(|(f, _)| f)
        .find(|&f| api::EntityId::from(f) == front)
        .expect("the face is in the part");
    let rec = edited.face(key).expect("the face is in the part");
    let same_sense = rec.same_sense();
    let surface_key = rec.surface.key;
    let placement = rec.placement_local;
    let (key, _) = edited
        .edit(|operation| {
            let mut batch = operation.batch()?;
            let face = batch.face(key)?;
            let surface = batch.surface(surface_key)?;
            batch.set_face_surface(face, surface, placement, !same_sense)?;
            batch.materialize()?.face(face)
        })
        .expect("the reversed surface has valid structure");
    (
        Part::from_part(edited).expect("committed part"),
        api::EntityId::from(key),
    )
}

/// The session with the box without its front committed as `box`, that face's record and its
/// stable id.
fn session_without_a_front() -> (Session, api::EntityId, String) {
    let (part, front) = box_without_its_front();
    let mut session = Session::new();
    session
        .commit(&mut run_of(&[("box", &part)]))
        .expect("a run with a part");
    (session, front, stable(&part, front))
}

#[test]
fn a_part_with_a_face_that_cannot_be_meshed_is_valid_and_drawn_without_it() {
    let (part, front) = box_without_its_front();
    let mut run = run_of(&[("box", &part)]);
    let reply = Session::new().check_run(&mut run, &Renderer::cpu(), true, &mut NoEvents);
    let value = ok(&reply);
    assert_eq!(value["status"], "ok", "{}", value["parts"][0]["validation"]);
    let validation = &value["parts"][0]["validation"];
    assert_eq!(validation["valid"], true);
    assert_eq!(validation["failed"], Value::Null);
    let mesh = &validation["layers"][2];
    assert_eq!(mesh["kinds"], json!({"FaceNotMeshed": 1, "Side": 4}));
    assert_eq!(
        mesh["findings"][0]["entities"],
        json!([stable(&part, front)])
    );
    assert_eq!(
        mesh["findings"][0]["debug_record_keys"],
        json!([front.to_string()])
    );
    assert!(
        validation["warning"]
            .as_str()
            .is_some_and(|w| w.starts_with(
                "golf could not mesh all of this part (1 FaceNotMeshed, 4 Side). The part is still \
             valid"
            )),
        "{validation}"
    );
    assert!(
        validation["warning"].as_str().is_some_and(
            |w| w.contains("orientation of Shell") && w.contains("could not be checked")
        )
    );
    assert_eq!(value["preview"]["file"], "preview.png");
    assert_eq!(
        value["preview"]["warnings"],
        json!([format!(
            "box is drawn without 1 face(s) that could not be meshed ({front}); validate gives \
             where"
        )])
    );
}

#[test]
fn a_face_with_no_triangles_is_highlighted_by_its_edges() {
    let (mut session, _, front_face) = session_without_a_front();
    let plain = front(&mut session, json!({}));
    let reply = front(&mut session, json!({"highlight": [front_face]}));
    assert_eq!(ok(&reply)["warnings"], ok(&plain)["warnings"]);
    // The front face's outline, 10 by 30 mm at 6 pixels a millimetre, in the highlight colour
    // where the plain view has the edge colour.
    let (plain, image) = (
        pixels(&plain.outputs[0].bytes),
        pixels(&reply.outputs[0].bytes),
    );
    let edge = [26, 26, 31];
    let highlight = [255, 115, 0];
    for (x, y) in [(70, 100), (100, 10)] {
        assert_eq!((at(&plain, x, y), at(&image, x, y)), (edge, highlight));
    }
}

#[test]
fn a_mesh_that_is_not_closed_is_not_written_as_stl_and_is_written_as_glb_with_a_warning() {
    let (session, _, _) = session_without_a_front();
    let export = |format| {
        let params = serde_json::from_value(json!({ "format": format })).expect("an export");
        session.export(&params, &mut NoEvents)
    };
    let stl = export("stl");
    assert_eq!(
        ok(&stl)["files"],
        json!([{
            "part": "box",
            "error": "the mesh is not a closed surface (1 FaceNotMeshed, 4 Side), so it is not \
                      written as STL; validate gives where, and STEP or GLB can be written",
        }])
    );
    assert_eq!(stl.outputs.len(), 0);
    let glb = export("glb");
    assert_eq!(
        ok(&glb)["files"][0]["warning"],
        "the mesh is not a closed surface (1 FaceNotMeshed, 4 Side); validate gives where"
    );
    assert_eq!(
        ok(&glb)["files"][1],
        json!({
            "file": "assembly.glb",
            "parts": ["box"],
            "check": {"ok": false, "parts": 1, "open": ["box"]},
        })
    );
    assert_eq!(glb.outputs.len(), 2);
}

/// The plate, a pin a tenth narrower than its holes in one of them, a block on its top, and a
/// box far from them all.
fn assembly() -> Session {
    let plate = plate();
    let hole = plate
        .faces()
        .iter()
        .find_map(|f| f.radius(&plate).ok().flatten())
        .expect("the plate has holes");
    let mut pin = Part::cylinder(hole - 0.1, 5., None).expect("a pin");
    pin.move_by(&Location::translation(-12., -8., 0.).expect("finite location"))
        .expect("the fixture operation accepts");
    let mut block = Part::cuboid(10., 10., 10., None).expect("a block");
    block
        .move_by(&Location::translation(0., 0., 7.5).expect("finite location"))
        .expect("the fixture operation accepts");
    let mut far = cuboid();
    far.move_by(&Location::translation(100., 0., 0.).expect("finite location"))
        .expect("the fixture operation accepts");
    let mut session = Session::new();
    session
        .commit(&mut run_of(&[
            ("plate", &plate),
            ("pin", &pin),
            ("block", &block),
            ("far", &far),
        ]))
        .expect("a run with parts");
    session
}

fn contacts(session: &mut Session, params: Value) -> golf_session::Reply {
    let request = json!({"method": "contacts", "params": params}).to_string();
    session.handle(&request, &Renderer::unavailable(), &mut NoEvents)
}

#[test]
fn contacts_lists_the_parts_that_touch_and_those_within_the_distance_asked() {
    let mut session = assembly();
    let touching = ok(&contacts(&mut session, json!({})));
    assert_eq!(
        touching["counts"],
        json!({"overlap": 0, "unclear": 0, "touch": 1, "gap": 0})
    );
    let pair = &touching["pairs"][0];
    assert_eq!(pair["parts"], json!(["plate", "block"]));
    assert_eq!(pair["state"], "touch");
    assert_eq!(pair["points"], Value::Null);
    assert_eq!(
        pair["contacts"],
        json!([{
            "faces": [pair["contacts"][0]["faces"][0], pair["contacts"][0]["faces"][1]],
            "debug_records": pair["contacts"][0]["debug_records"],
            "kinds": ["Plane", "Plane"],
            "distance": 0.0,
            "how": "facing",
            "normal": [0.0, 0.0, 1.0],
            "gap": 0.0,
        }])
    );

    let near = ok(&contacts(&mut session, json!({"within": 0.2})));
    assert_eq!(
        near["counts"],
        json!({"overlap": 0, "unclear": 0, "touch": 1, "gap": 1})
    );
    let pin = &near["pairs"][1];
    assert_eq!(pin["parts"], json!(["plate", "pin"]));
    assert_eq!(pin["state"], "gap");
    assert_eq!(pin["distance"], 0.1);
    assert!(pin["points"].is_array(), "{pin}");
    let coaxial = &pin["contacts"][0];
    assert_eq!(coaxial["how"], "coaxial");
    assert_eq!(coaxial["radial_gap"], 0.1);
}

#[test]
fn contacts_with_all_lists_every_pair_of_faces_and_the_nearest_points() {
    // A comb whose nine teeth stand on the plate: nine pairs of faces facing each other, one more
    // than are listed by default.
    let comb = (0..8)
        .map(|i| {
            let mut part = Part::cuboid(1., 8., 4., None).expect("a slot");
            part.move_by(
                &Location::translation(f64::from(2 * i) - 7., 0., 3.5).expect("finite location"),
            )
            .expect("the fixture operation accepts");
            part
        })
        .try_fold(
            {
                let mut part = Part::cuboid(17., 6., 4., None).expect("a comb");
                part.move_by(&Location::translation(0., 0., 4.5).expect("finite location"))
                    .expect("the fixture operation accepts");
                part
            },
            |mut comb, slot| {
                comb.cut(&slot)?;
                Ok::<_, api::ModelError>(comb)
            },
        )
        .expect("slots cut from the comb");
    let mut session = Session::new();
    session
        .commit(&mut run_of(&[("plate", &plate()), ("comb", &comb)]))
        .expect("a run with parts");

    let some = ok(&contacts(&mut session, json!({})));
    let pair = &some["pairs"][0];
    assert_eq!(
        (&pair["parts"], &pair["state"]),
        (&json!(["plate", "comb"]), &json!("touch"))
    );
    assert_eq!(pair["points"], Value::Null);
    let listed = pair["contacts"].as_array().expect("pairs of faces");
    assert_eq!(listed.len(), 8, "{pair}");
    assert!(listed.iter().all(|f| f["how"] == "facing"), "{pair}");
    assert_eq!(pair["more_contacts"], 1);
    assert_eq!(pair["edge_contacts"], 20);

    let all = ok(&contacts(&mut session, json!({"all": true})));
    let pair = &all["pairs"][0];
    assert_eq!(pair["parts"], json!(["plate", "comb"]));
    assert!(pair["points"].is_array(), "{pair}");
    assert_eq!(
        (&pair["more_contacts"], &pair["edge_contacts"]),
        (&Value::Null, &Value::Null)
    );
    let faces = pair["contacts"].as_array().expect("pairs of faces");
    assert!(faces.iter().all(|f| f["points"].is_array()), "{pair}");
    let count = |how: &str| faces.iter().filter(|f| f["how"] == how).count();
    assert_eq!(
        (faces.len(), count("facing"), count("edge")),
        (8 + 1 + 20, 9, 20),
        "{pair}"
    );
}

#[test]
fn contacts_between_two_parts_gives_their_distance_however_far_and_every_detail() {
    let mut session = assembly();
    let far = ok(&contacts(
        &mut session,
        json!({"between": [{"part": "block"}, {"part": "far"}]}),
    ));
    assert_eq!(far["state"], "gap");
    // The far box's near side is at x = 95 and the block's at x = 5.
    assert_eq!(far["distance"], 90.0);
    assert_eq!(far["contacts"], json!([]));

    let block = ok(&contacts(
        &mut session,
        json!({"between": [{"part": "plate"}, {"part": "block"}]}),
    ));
    let faces = block["contacts"].as_array().expect("pairs of faces");
    assert!(faces.iter().all(|f| f["points"].is_array()), "{block}");
    assert!(faces.iter().any(|f| f["how"] == "edge"), "{block}");
    let seat = faces
        .iter()
        .find(|f| f["how"] == "facing")
        .expect("the block is seated on the plate");
    let top = seat["faces"][0].as_str().expect("an id").to_owned();

    let faces_only = ok(&contacts(
        &mut session,
        json!({"between": [{"part": "plate", "faces": [top]}, {"part": "pin"}]}),
    ));
    assert_eq!(faces_only["state"], "gap");
    assert_eq!(faces_only["faces"][0], top.as_str());
}

#[test]
fn contacts_refuses_what_it_cannot_measure() {
    let mut session = assembly();
    let kind = |reply: golf_session::Reply| reply.value["error"]["kind"].clone();
    assert_eq!(
        kind(contacts(&mut session, json!({"within": -1}))),
        "bad_request"
    );
    let both = json!({"parts": ["plate"], "between": [{"part": "plate"}, {"part": "pin"}]});
    assert_eq!(kind(contacts(&mut session, both)), "bad_request");
    let itself = json!({"between": [{"part": "plate"}, {"part": "plate"}]});
    assert_eq!(kind(contacts(&mut session, itself)), "bad_request");
    let listed = ok(&session.inspect("plate", None, false));
    let face = listed["entities"]["faces"][0]["id"]
        .as_str()
        .expect("a stable id")
        .to_owned();
    let history = face.split_once('@').expect("a history").1;
    let missing = json!({"between": [
        {"part": "plate", "faces": [format!("Face#999999@{history}")]}, {"part": "pin"}]});
    assert_eq!(kind(contacts(&mut session, missing)), "not_found");
    // A record key is refused before either side is resolved, also after a stable id.
    let record = json!({"between": [
        {"part": "plate"}, {"part": "nothing", "faces": [face, "Face(1v1)"]}]});
    let refused = contacts(&mut session, record);
    assert_eq!(kind(refused.clone()), "bad_request");
    assert!(
        refused.value["error"]["message"]
            .as_str()
            .is_some_and(|m| m.contains("--debug-record-key 'Face(1v1)'")),
        "{}",
        refused.value
    );
    let unknown = json!({"between": [{"part": "plate"}, {"part": "nothing"}]});
    assert_eq!(kind(contacts(&mut session, unknown)), "not_found");
}

/// A 50 by 50 by 4 plate with a post of `radius` on top at x = -12 and a hole of `radius`
/// through it at x = 12.
fn post_and_hole(radius: f64) -> Part {
    let mut plate = Part::cuboid(50., 50., 4., None).expect("a box of positive sizes");
    let mut post = Part::cylinder(radius, 5., None).expect("a cylinder of positive sizes");
    post.move_by(&Location::translation(-12., 0., 4.5).expect("finite location"))
        .expect("the fixture operation accepts");
    plate.fuse(&post).expect("a post on the plate");
    plate
        .hole(
            &[Location::translation(12., 0., 2.).expect("finite location")],
            radius,
            None,
        )
        .expect("a hole through the plate");
    plate
}

fn plates_diff() -> api::Diff {
    post_and_hole(3.)
        .diff(&post_and_hole(10.), &api::DiffOptions::default())
        .expect("a diff of two plates")
}

fn shown_diff() -> Run {
    let mut run = Run::new();
    run.show_diff(&plates_diff(), None)
        .expect("a diff with regions");
    run
}

#[test]
fn shown_diff_reply_preserves_metadata() {
    let exact = plates_diff();
    let mesh = post_and_hole(3.)
        .diff(
            &post_and_hole(10.),
            &api::DiffOptions {
                method: api::DiffMethod::Mesh,
                ..api::DiffOptions::default()
            },
        )
        .expect("mesh difference");
    let mut ignored = mesh.clone();
    ignored.ignored = 1;
    for (name, diff) in [("exact", exact), ("mesh", mesh), ("ignored", ignored)] {
        let mut run = Run::new();
        run.show_diff(&diff, Some(name.to_owned()))
            .expect("a diff with regions");
        let checked =
            ok(&Session::new().check_run(&mut run, &Renderer::cpu(), false, &mut NoEvents));
        let shown = &checked["diffs"][0];
        let totals = diff.totals();
        assert_eq!(
            shown["totals"],
            json!({
                "added": totals.added, "removed": totals.removed,
                "common": totals.common, "net": totals.net,
            })
        );
        assert_eq!(shown["chord"], json!(diff.chord));
        assert_eq!(shown["deviation"], json!(diff.deviation));
        assert_eq!(shown["ignored"], json!(diff.ignored));
        assert_eq!(shown["name"], name);
        assert_eq!(shown["method"], diff.method.name());
        assert_eq!(shown["fallback"], json!(diff.fallback));
        assert_eq!(shown["same"], diff.is_same());
        assert_eq!(shown["summary"], diff.summary());
        assert_eq!(shown["parts"], json!(run.names()));
        assert_eq!(shown.get("faces"), None);
    }
}

#[test]
fn show_diff_keeps_existing_atomic_errors() {
    let exact = plates_diff();
    let mut mesh = post_and_hole(3.)
        .diff(
            &post_and_hole(10.),
            &api::DiffOptions {
                method: api::DiffMethod::Mesh,
                ..api::DiffOptions::default()
            },
        )
        .expect("mesh difference");
    let mut run = Run::new();
    run.show_diff(&exact, Some("exact".to_owned()))
        .expect("exact regions");
    run.show_diff(&mesh, Some("mesh".to_owned()))
        .expect("mesh regions");
    let before = run.names();
    assert_eq!(
        run.show_diff(&exact, Some("exact".to_owned())),
        Err(ShowError::DiffNameTaken("exact".to_owned()))
    );
    assert_eq!(run.names(), before);
    assert_eq!(run.diffs().len(), 2);
    mesh.common[0].triangles[0] = [u32::MAX; 3];
    assert!(matches!(
        run.show_diff(&mesh, Some("broken".to_owned())),
        Err(ShowError::Region { .. })
    ));
    assert_eq!(run.names(), before);
    assert_eq!(run.diffs().len(), 2);
}

#[test]
fn a_shown_diff_is_its_regions_in_red_green_and_the_usual_colour() {
    let mut run = shown_diff();
    assert_eq!(
        run.names(),
        vec!["diff/removed[0]", "diff/added[0]", "diff/common[0]"]
    );
    let checked = ok(&Session::new().check_run(&mut run, &Renderer::cpu(), false, &mut NoEvents));
    assert_eq!(checked["status"], "ok");
    let colours = checked["parts"]
        .as_array()
        .expect("a list of parts")
        .iter()
        .map(|p| (p["diff"]["role"].clone(), p["colour"].clone()))
        .collect::<Vec<_>>();
    assert_eq!(
        colours,
        vec![
            (json!("removed"), json!([0.86, 0.16, 0.14])),
            (json!("added"), json!([0.18, 0.72, 0.26])),
            (json!("common"), json!([0.62, 0.68, 0.75])),
        ]
    );
    let [diff] = checked["diffs"]
        .as_array()
        .expect("a list of diffs")
        .as_slice()
    else {
        panic!("one diff, not {}", checked["diffs"]);
    };
    assert_eq!(diff["name"], "diff");
    assert_eq!(diff["method"], "exact");
    assert_eq!(diff["same"], false);
    assert_eq!(
        diff["parts"],
        json!(["diff/removed[0]", "diff/added[0]", "diff/common[0]"])
    );
}

#[test]
fn a_shown_clash_is_its_regions_in_its_group_and_the_reply_lists_it() {
    let block = Part::cuboid(10., 10., 10., None).expect("a box of positive sizes");
    let mut corner = block;
    let block = corner.snapshot();
    corner
        .move_by(&Location::translation(5., 5., 0.).expect("finite location"))
        .expect("the fixture operation accepts");
    let clash = block
        .overlap(&corner, None)
        .expect("an overlap of two boxes");
    let mut run = Run::new();
    run.show_clash(&clash, Some("clash-corner".into()), None)
        .expect("a clash with a region");
    assert_eq!(
        run.show_clash(&clash, Some("clash-corner".into()), None),
        Err(ShowError::ClashNameTaken("clash-corner".into()))
    );
    let mut beside = shown_diff();
    assert_eq!(
        beside.show_clash(&clash, Some("diff".into()), None),
        Err(ShowError::ClashNameTaken("diff".into()))
    );
    // A part or a part's group may not take the clash's name, and an unnamed diff passes it by.
    assert_eq!(
        run.show(
            &cuboid(),
            golf_session::ShowOptions {
                name: Some("clash-corner".into()),
                ..Default::default()
            }
        ),
        Err(ShowError::NameTaken("clash-corner".into()))
    );
    assert_eq!(
        run.show(
            &cuboid(),
            golf_session::ShowOptions {
                group: Some("clash-corner".into()),
                ..Default::default()
            }
        ),
        Err(ShowError::GroupNameTaken("clash-corner".into()))
    );
    let mut first = Run::new();
    first
        .show_clash(&clash, Some("diff".into()), None)
        .expect("a clash with a region");
    first
        .show_diff(&plates_diff(), None)
        .expect("an unnamed diff takes a free name");
    assert_eq!(first.diffs()[0].name, "diff_2");
    let checked = ok(&Session::new().check_run(&mut run, &Renderer::cpu(), false, &mut NoEvents));
    assert_eq!(run.names(), vec!["clash-corner[0]"]);
    let mut reply = checked["clashes"].clone();
    let volume = reply[0]["volume"].take().as_f64().expect("a volume");
    assert!((volume - 250.).abs() <= VOLUME_ROUNDING, "{volume}");
    assert_eq!(
        reply,
        json!([{
            "name": "clash-corner",
            "method": "exact",
            "volume": null,
            "uncertainty": 0.,
            "parts": ["clash-corner[0]"],
            "thread_fits": [],
        }])
    );
}

#[test]
fn a_shown_clash_lists_a_bolt_in_its_tapped_hole_as_a_thread_fit_and_shows_no_part() {
    let mut plate = Part::cuboid(20., 20., 10., None).expect("a plate");
    plate
        .tapped_hole(
            &[Location::translation(0., 0., 5.).expect("finite location")],
            "M6",
            None,
            None,
            None,
        )
        .expect("an M6 tapped hole");
    let bolt = Part::threaded_rod("M6", 30., None, None).expect("an M6 rod");
    let clash = plate.overlap(&bolt, None).expect("an overlap");
    let mut run = Run::new();
    for (part, name) in [(&plate, "plate"), (&bolt, "bolt")] {
        run.show(
            part,
            golf_session::ShowOptions {
                name: Some(name.into()),
                ..Default::default()
            },
        )
        .expect("a named part");
    }
    run.show_clash(&clash, Some("fit".into()), None)
        .expect("a clash with only a thread fit");
    let checked = ok(&Session::new().check_run(&mut run, &Renderer::cpu(), false, &mut NoEvents));
    assert_eq!(run.names(), ["plate", "bolt"]);
    let ids = [&plate, &bolt].map(|part| part.threads()[0].stable_entity_id().to_string());
    assert_eq!(
        checked["clashes"],
        json!([{
            "name": "fit",
            "method": "exact",
            "volume": 0.,
            "uncertainty": 0.,
            "parts": [],
            "thread_fits": [{"threads": ids, "volume": clash.thread_fits[0].volume}],
        }])
    );
}

#[test]
fn a_failed_clash_returns_its_parts_and_name() {
    let part = cuboid();
    let mut clash = part.overlap(&part, None).expect("a box overlaps itself");
    let other = Part::cuboid(2., 3., 4., None).expect("a second box");
    let second = other.overlap(&other, None).expect("a second overlap");
    clash.regions.push(second.regions[0].clone());
    let mut run = run_of(&[("clash[1]", &rounded())]);
    let before = run.names();
    assert_eq!(
        run.show_clash(&clash, Some("clash".into()), None),
        Err(ShowError::NameTaken("clash[1]".into()))
    );
    assert_eq!(run.names(), before);
    assert!(run.clashes().is_empty());
    clash.regions.pop();
    run.show_clash(&clash, Some("clash".into()), None)
        .expect("the name was returned");
    assert_eq!(run.names(), ["clash[1]", "clash[0]"]);
    let group = api::Group {
        name: "clash".into(),
        members: vec![api::Member::Part(std::sync::Arc::new(cuboid().snapshot()))],
    };
    assert_eq!(
        run.show_group(&group, None, None),
        Err(ShowError::GroupNameTaken("clash".into()))
    );
}

#[test]
fn a_render_draws_a_diffs_regions_and_takes_its_name_for_them() {
    let mut session = Session::new();
    session.commit(&mut shown_diff()).expect("a run with parts");
    let mut top = |extra: Value| {
        let mut params = json!({"views": ["top"], "size": [200, 200]});
        params
            .as_object_mut()
            .expect("an object")
            .extend(extra.as_object().cloned().unwrap_or_default());
        let params = serde_json::from_value(params).expect("a render");
        session.render(&params, &Renderer::cpu(), &mut NoEvents)
    };
    let reply = top(json!({}));
    ok(&reply);
    let image = pixels(&reply.outputs[0].bytes);
    // 50 mm fills 90 % of 200 pixels: 3.6 pixels a millimetre about the centre. The removed ring
    // of the hole is about x = 12 and the added ring of the post about x = -12, each from 3 to 10
    // mm out; the plate is common.
    assert_eq!(at(&image, 100 + 67, 100), [190, 35, 31], "removed");
    assert_eq!(at(&image, 100 - 67, 100), [40, 159, 58], "added");
    assert_eq!(at(&image, 100, 100 + 60), [137, 150, 166], "common");
    ok(&top(
        json!({"faint": ["diff/common"], "hidden": ["diff/added"]}),
    ));
    ok(&top(json!({"parts": ["diff"]})));
    let missing = top(json!({"faint": ["diff/moved"]}));
    assert_eq!(missing.value["error"]["kind"], "not_found");
    let inspected = ok(&session.inspect("diff", None, true));
    assert_eq!(inspected["diff"]["method"], "exact");
    let region = ok(&session.inspect("diff/removed[0]", None, true));
    assert_eq!(region["part"], "diff/removed[0]");
}

#[test]
fn a_diff_without_a_name_takes_a_free_one_and_each_name_once() {
    let diff = plates_diff();
    let mut run = Run::new();
    run.show(
        &cuboid(),
        golf_session::ShowOptions {
            name: Some("diff".to_owned()),
            ..Default::default()
        },
    )
    .expect("a part");
    run.show_diff(&diff, None).expect("a diff with regions");
    assert_eq!(run.diffs()[0].name, "diff_2");
    assert_eq!(
        run.show_diff(&diff, Some("diff_2".to_owned())),
        Err(ShowError::DiffNameTaken("diff_2".to_owned()))
    );
    assert_eq!(
        run.show(
            &cuboid(),
            golf_session::ShowOptions {
                name: Some("diff_2".to_owned()),
                ..Default::default()
            }
        ),
        Err(ShowError::NameTaken("diff_2".to_owned()))
    );
    assert_eq!(run.names().len(), 4);
}

#[test]
fn a_diff_name_with_a_slash_is_refused() {
    let mut run = Run::new();
    assert_eq!(
        run.show_diff(&plates_diff(), Some("a/added".to_owned())),
        Err(ShowError::DiffNameSlash("a/added".to_owned()))
    );
    assert!(run.names().is_empty());
}

#[test]
fn a_render_of_a_role_with_no_regions_is_an_error() {
    let same = cuboid()
        .diff(&cuboid(), &api::DiffOptions::default())
        .expect("a diff of a part with itself");
    let mut run = Run::new();
    run.show_diff(&same, None)
        .expect("a diff with a common region");
    let mut session = Session::new();
    session.commit(&mut run).expect("a run with parts");
    let reply = front(&mut session, json!({"parts": ["diff/added"]}));
    assert_eq!(reply.value["error"]["kind"], "not_found");
    assert_eq!(
        reply.value["error"]["message"],
        "no parts named [\"diff/added\"] are drawn"
    );
}

#[test]
fn a_diff_of_the_mesh_booleans_has_regions_that_pass_the_checks_and_draws_without_warnings() {
    let options = api::DiffOptions {
        method: api::DiffMethod::Mesh,
        ..api::DiffOptions::default()
    };
    let diff = post_and_hole(3.)
        .diff(&post_and_hole(10.), &options)
        .expect("a diff of two plates");
    let mut run = Run::new();
    run.show_diff(&diff, Some("change".to_owned()))
        .expect("a diff with regions");
    let checked = ok(&Session::new().check_run(&mut run, &Renderer::cpu(), true, &mut NoEvents));
    assert_eq!(checked["status"], "ok");
    assert_eq!(checked["diffs"][0]["method"], "mesh");
    // Each region is a closed mesh that passes the checks of a part.
    let parts = checked["parts"].as_array().expect("a list of parts");
    assert_eq!(parts.len(), 3);
    for part in parts {
        assert_eq!(part["validation"]["valid"], true, "{}", part["name"]);
        assert_eq!(
            part["validation"]["failed"],
            Value::Null,
            "{}",
            part["name"]
        );
    }
    assert_eq!(checked["preview"]["file"], "preview.png");
    assert_eq!(checked["preview"].get("warnings"), None);
    let mut session = Session::new();
    session.commit(&mut run).expect("a run with parts");
    let reply = front(&mut session, json!({"faint": ["change/common"]}));
    assert_eq!(ok(&reply)["warnings"], json!([]));
}

#[test]
fn a_part_with_highlighted_faces_is_drawn_faint_unless_opaque() {
    let cube = Part::cuboid(10., 10., 10., None).expect("cube");
    let top = cube
        .faces()
        .iter()
        .find(|face| face.normal(&cube).expect("plane normal") == Vector3::Z)
        .expect("top face")
        .stable_entity_id()
        .to_string();
    let edge = cube.edges()[0].stable_entity_id().to_string();
    let run = run_of(&[("cube", &cube)]);
    let draw = |params: Render| {
        golf_session::render_parts(
            run.shown(),
            run.display(),
            &Render {
                size: [64, 48],
                ..params
            },
            &Renderer::cpu(),
            &mut NoEvents,
        )
        .expect("render")
        .views
        .remove(0)
        .png
    };
    let highlighted = draw(Render {
        highlight: vec![top.clone()],
        ..Render::default()
    });
    let faint = draw(Render {
        highlight: vec![top.clone()],
        faint: vec!["cube".into()],
        ..Render::default()
    });
    let opaque = draw(Render {
        highlight: vec![top],
        opaque: vec!["cube".into()],
        ..Render::default()
    });
    assert_eq!(highlighted, faint);
    assert_ne!(highlighted, opaque);
    // A highlighted edge alone leaves its part solid.
    let edged = draw(Render {
        highlight: vec![edge.clone()],
        ..Render::default()
    });
    let edged_faint = draw(Render {
        highlight: vec![edge],
        faint: vec!["cube".into()],
        ..Render::default()
    });
    assert_ne!(edged, edged_faint);
}

#[test]
fn a_saved_placement_of_chosen_bodies_shows_only_what_they_became() {
    use golf::transfer::AssemblyLayout;
    use golf::transfer::Definition;
    use golf::transfer::PlacementRecord;

    let mut pair = cuboid();
    let apart = Location::translation(50., 0., 0.).expect("finite");
    pair.fuse(&Part::cuboid(10., 20., 30., Some(&apart)).expect("a box"))
        .expect("two boxes apart");
    let [first, _] = pair.bodies()[..] else {
        panic!("boxes apart stay two bodies");
    };
    let placement = |name: &str, bodies| PlacementRecord {
        occurrence_id: Default::default(),
        name: Some(name.to_owned()),
        target: Definition::Part(0),
        colour: None,
        location: Default::default(),
        bodies,
    };
    let model = api::AssemblyModel {
        parts: vec![std::sync::Arc::new(pair)],
        layout: AssemblyLayout {
            occurrence_id: Default::default(),
            name: "model".into(),
            assemblies: Vec::new(),
            roots: vec![
                placement("whole", None),
                placement("one", Some(vec![first.chosen()])),
                placement("none", Some(Vec::new())),
            ],
        },
    };
    let mut session = Session::new();
    let mut run = Run::from_saved_model(&model).expect("three uses of the same part");
    session.commit(&mut run).expect("load placements");
    let vertices = |name: &str| {
        ok(&session.inspect(name, None, false))["entities"]["vertices"]
            .as_array()
            .expect("vertices")
            .len()
    };
    assert_eq!(["whole", "one", "none"].map(vertices), [16, 8, 0]);
}

#[test]
fn a_placed_part_is_shown_measured_and_checked_as_its_product() {
    use golf::transfer::AssemblyLayout;
    use golf::transfer::Definition;
    use golf::transfer::PlacementRecord;

    // A box and a tool box beside it; the product is the box alone. A neighbour overlaps the tool.
    let mut pair = cuboid();
    let tool_at = Location::translation(50., 0., 0.).expect("finite");
    pair.fuse(&Part::cuboid(10., 20., 30., Some(&tool_at)).expect("a box"))
        .expect("two boxes apart");
    let [first, _] = pair.bodies()[..] else {
        panic!("boxes apart stay two bodies");
    };
    pair.set_product(&[first], &[], &[])
        .expect("the product is the first box");
    let neighbour_at = Location::translation(55., 0., 0.).expect("finite");
    let neighbour = Part::cuboid(10., 20., 30., Some(&neighbour_at)).expect("a box");
    let placement = |name: &str, target, bodies| PlacementRecord {
        occurrence_id: Default::default(),
        name: Some(name.to_owned()),
        target: Definition::Part(target),
        colour: None,
        location: Default::default(),
        bodies,
    };
    let model = api::AssemblyModel {
        parts: vec![std::sync::Arc::new(pair), std::sync::Arc::new(neighbour)],
        layout: AssemblyLayout {
            occurrence_id: Default::default(),
            name: "model".into(),
            assemblies: Vec::new(),
            roots: vec![
                placement("whole", 0, None),
                placement("none", 0, Some(Vec::new())),
                placement("neighbour", 1, None),
            ],
        },
    };
    let mut session = Session::new();
    let mut run = Run::from_saved_model(&model).expect("three placements");
    session.commit(&mut run).expect("load placements");
    let vertices = |name: &str| {
        ok(&session.inspect(name, None, false))["entities"]["vertices"]
            .as_array()
            .expect("vertices")
            .len()
    };
    assert_eq!(["whole", "none", "neighbour"].map(vertices), [8, 0, 8]);
    let survey = ok(&contacts(&mut session, json!({})));
    assert_eq!(
        survey["counts"],
        json!({"overlap": 0, "unclear": 0, "touch": 0, "gap": 0})
    );
    assert_eq!(survey["warnings"], json!([]), "{survey}");
    let params = serde_json::from_value(json!({ "format": "transfer" })).expect("an export");
    let reply = session.export(&params, &mut NoEvents);
    assert_eq!(ok(&reply)["warnings"], json!([]));
    assert_eq!(reply.outputs.len(), 1);
}

#[test]
fn saved_placements_report_world_vertices_normals_and_contact_witnesses() {
    use golf::transfer::AssemblyLayout;
    use golf::transfer::Definition;
    use golf::transfer::PlacementRecord;
    use golf::transfer::geometry::Transform;

    let placement = |name: &str, at: Location| PlacementRecord {
        occurrence_id: Default::default(),
        name: Some(name.to_owned()),
        target: Definition::Part(0),
        colour: None,
        location: Transform::from_kernel(at.pose()),
        bodies: None,
    };
    let offset = Location::translation(20., 0., 0.).expect("finite");
    let rotate = Location::rotation(0., 0., 90.).expect("finite");
    let part = cuboid();
    let right_face = part
        .faces()
        .iter()
        .find(|face| face.normal(&part).expect("a plane normal") == Vector3::X)
        .expect("the local +X face")
        .debug_record_key()
        .to_string();
    let model = api::AssemblyModel {
        parts: vec![std::sync::Arc::new(part)],
        layout: AssemblyLayout {
            occurrence_id: Default::default(),
            name: "model".into(),
            assemblies: Vec::new(),
            roots: vec![
                placement("left", Location::IDENTITY),
                placement("right", (offset * rotate).expect("rigid placement")),
            ],
        },
    };
    let mut session = Session::new();
    let mut run = Run::from_saved_model(&model).expect("two uses of the same part");
    session.commit(&mut run).expect("load placements");
    let right = ok(&session.inspect("right", None, false));
    let mut xs: Vec<_> = right["entities"]["vertices"]
        .as_array()
        .expect("vertices")
        .iter()
        .map(|v| v["point"][0].as_f64().expect("world x"))
        .collect();
    let assert_near = |actual: f64, expected: f64| {
        let rounding = golf::spaces::rounding::of(actual.abs().max(expected.abs()).max(1.));
        assert!(
            (actual - expected).abs() <= rounding,
            "{actual} != {expected}"
        );
    };
    xs.sort_by(f64::total_cmp);
    assert_eq!(xs.len(), 8);
    xs.into_iter()
        .zip([10., 10., 10., 10., 30., 30., 30., 30.])
        .for_each(|(actual, expected)| assert_near(actual, expected));

    let face = right["entities"]["faces"]
        .as_array()
        .expect("faces")
        .iter()
        .find(|face| face["debug_record"] == right_face)
        .expect("the rotated +X face");
    for (field, expected) in [("centre", [20., 5., 0.]), ("normal", [0., 1., 0.])] {
        let actual = face[field].as_array().expect("a 3D coordinate");
        assert_eq!(actual.len(), expected.len());
        actual.iter().zip(expected).for_each(|(actual, expected)| {
            assert_near(actual.as_f64().expect("a finite coordinate"), expected);
        });
    }
    let pair = ok(&contacts(
        &mut session,
        json!({"between": [{"part":"left"}, {"part":"right"}]}),
    ));
    assert_eq!(pair["state"], "gap");
    assert_eq!(pair["distance"], 5.0);
    let witnesses = pair["points"].as_array().expect("contact witness points");
    assert_eq!(witnesses.len(), 2);
    assert_eq!(witnesses[0][0], 5.0);
    assert_eq!(witnesses[1][0], 10.0);
    assert_eq!(witnesses[0][1], witnesses[1][1]);
    assert_eq!(witnesses[0][2], witnesses[1][2]);
}

#[test]
fn saved_rotated_bounds_are_tight_around_the_geometry() {
    use golf::transfer::AssemblyLayout;
    use golf::transfer::Definition;
    use golf::transfer::PlacementRecord;
    use golf::transfer::geometry::Transform;

    let turn = Location::rotation(0., 0., 45.).expect("finite rotation");
    let model = api::AssemblyModel {
        parts: vec![std::sync::Arc::new(
            Part::cylinder(2., 3., None).expect("cylinder of positive size"),
        )],
        layout: AssemblyLayout {
            occurrence_id: Default::default(),
            name: "model".into(),
            assemblies: Vec::new(),
            roots: vec![PlacementRecord {
                occurrence_id: Default::default(),
                target: Definition::Part(0),
                name: Some("cylinder".into()),
                colour: None,
                location: Transform::from_kernel(turn.pose()),
                bodies: None,
            }],
        },
    };
    let run = Run::from_saved_model(&model).expect("load a rotated cylinder");
    let shown = &run.shown()[0];
    let bounds = shown.world_bounds().expect("tight world bounds");
    assert_eq!(shown.world_bounds().expect("repeated bounds"), bounds);
    let diameter = 4.;
    let rounding = golf::spaces::rounding::of(diameter);
    for width in [bounds.size().x, bounds.size().y] {
        assert!(
            (width - diameter).abs() <= rounding,
            "{width} != {diameter}"
        );
    }
}

#[test]
fn a_bolt_screwed_into_two_parts_is_a_warning_of_the_run_and_of_contacts() {
    let tapped = |z: f64| {
        let at = Location::translation(0., 0., z).expect("finite location");
        let mut plate = Part::cuboid(20., 20., 10., Some(&at)).expect("a plate");
        plate
            .tapped_hole(
                &[Location::translation(0., 0., z + 5.).expect("finite location")],
                "M8",
                None,
                None,
                None,
            )
            .expect("an M8 tapped hole");
        plate
    };
    let (top, base) = (tapped(5.), tapped(-5.));
    let bolt = Part::threaded_rod("M8", 24., None, None).expect("an M8 bolt");
    let mut run = run_of(&[("bolt", &bolt), ("top", &top), ("base", &base)]);
    let warning = "M8 thread of bolt fits threads in top and base: a bolt clamps only where the \
                   parts it passes through have clearance holes.";
    let checked = ok(&Session::new().check_run(&mut run, &Renderer::cpu(), false, &mut NoEvents));
    assert_eq!(checked["warnings"], json!([warning]));
    let mut session = Session::new();
    session.commit(&mut run).expect("a run with parts");
    let survey = ok(&contacts(&mut session, json!({})));
    assert_eq!(survey["warnings"], json!([warning]));
}

/// A box placed twice, as `a` and `b`, in an assembly `pair` that the display root places, and
/// the session of that saved model.
fn placed_twice() -> (api::AssemblyModel, Session) {
    placed_pair(cuboid())
}

fn placed_pair(part: Part) -> (api::AssemblyModel, Session) {
    use golf::transfer::AssemblyDefinition;
    use golf::transfer::AssemblyLayout;
    use golf::transfer::Definition;
    use golf::transfer::PlacementRecord;

    let placement = |name: &str, target, x: f64| PlacementRecord {
        occurrence_id: Default::default(),
        name: Some(name.to_owned()),
        target,
        colour: None,
        location: golf::transfer::geometry::Transform::from_kernel(
            Location::translation(x, 0., 0.).expect("finite").pose(),
        ),
        bodies: None,
    };
    let model = api::AssemblyModel {
        parts: vec![std::sync::Arc::new(part)],
        layout: AssemblyLayout {
            occurrence_id: Default::default(),
            name: "model".into(),
            assemblies: vec![AssemblyDefinition {
                name: "pair".into(),
                children: vec![
                    placement("a", Definition::Part(0), 0.),
                    placement("b", Definition::Part(0), 100.),
                ],
                occurrence_id: Default::default(),
            }],
            roots: vec![placement("pair", Definition::Assembly(0), 0.)],
        },
    };
    let session = Session::from_saved_model(
        &model,
        golf_session::ArtifactContext {
            model: "bracket".into(),
            fingerprint: "f".repeat(64),
        },
    )
    .expect("two placements of one box");
    (model, session)
}

#[test]
fn a_validation_finding_selects_the_face_of_the_moved_placement() {
    let (part, front) = box_without_its_front();
    let id = stable(&part, front);
    let (_, session) = placed_pair(part);
    let result = ok(&session.validate("b", None, &mut NoEvents));
    let finding = &result["validation"]["layers"][2]["findings"][0];
    assert_eq!(finding["entities"], json!([id]));
    let inspected = ok(&session.inspect("b", Some(&[id]), false));
    let selection = &inspected["entities"]["faces"][0]["selection"];
    let mut expected = result["selection_context"].clone();
    expected["id"] = finding["entities"][0].clone();
    assert_eq!(*selection, expected);
}

#[test]
fn a_selection_names_the_saved_definition_stable_id_and_each_placement() {
    let (model, session) = placed_twice();
    let definition = &model.parts[0];
    let face = definition.faces()[0];
    let layout = &model.layout;
    let ids = |row: &golf::transfer::PlacementRecord| row.occurrence_id.to_string();
    let [a_row, b_row] = &layout.assemblies[0].children[..] else {
        panic!("two placements");
    };
    let [a, b] = ["a", "b"].map(|part| {
        session
            .selection_for(part, face.debug_record_key())
            .expect("a face of a saved placement")
    });
    assert_eq!(
        serde_json::to_value(&b).expect("writes"),
        json!({
            "schema": "golf.selection.v1",
            "model": "bracket",
            "fingerprint": "f".repeat(64),
            "definition": definition.part().key().to_string(),
            "id": face.stable_entity_id().to_string(),
            "occurrence": {
                "root": layout.occurrence_id.to_string(),
                "path": [ids(&layout.roots[0]), ids(b_row)],
            },
            "assembly_occurrence": {
                "root": layout.assemblies[0].occurrence_id.to_string(),
                "path": [ids(b_row)],
            },
        })
    );
    assert_eq!(a.id, b.id);
    assert_eq!(
        a.occurrence.as_ref().map(|o| o.path[1].clone()),
        Some(ids(a_row))
    );
    for (selection, part) in [(&a, "a"), (&b, "b")] {
        let resolved = session.resolve_selection(selection).expect("found again");
        assert_eq!(
            (resolved.part.as_str(), resolved.entity),
            (part, face.debug_record_key())
        );
        // The local reference alone finds the same placement.
        let local = golf_live_protocol::EntitySelection {
            occurrence: None,
            ..selection.clone()
        };
        assert_eq!(
            session
                .resolve_selection(&local)
                .expect("found by its local reference")
                .part,
            part
        );
    }
    let bare = golf_live_protocol::EntitySelection {
        occurrence: None,
        assembly_occurrence: None,
        ..b.clone()
    };
    assert_eq!(
        session.resolve_selection(&bare),
        Err(golf_session::SelectionError::Ambiguous {
            definition: b.definition.clone(),
            parts: vec!["a".into(), "b".into()],
        })
    );
    let stale = golf_live_protocol::EntitySelection {
        fingerprint: "e".repeat(64),
        ..b.clone()
    };
    assert!(matches!(
        session.resolve_selection(&stale),
        Err(golf_session::SelectionError::Stale { .. })
    ));
    let other_model = golf_live_protocol::EntitySelection {
        model: "lid".into(),
        ..b.clone()
    };
    assert!(matches!(
        session.resolve_selection(&other_model),
        Err(golf_session::SelectionError::Model { .. })
    ));
    let other_definition = golf_live_protocol::EntitySelection {
        definition: cuboid().part().key().to_string(),
        ..b.clone()
    };
    assert!(matches!(
        session.resolve_selection(&other_definition),
        Err(golf_session::SelectionError::Definition(_))
    ));
}

#[test]
fn bulk_results_give_each_placement_its_selection_context_and_a_raw_key_is_never_a_selection() {
    let (model, mut session) = placed_twice();
    let definition = &model.parts[0];
    let context = |part: &str| session.selection_context(part).expect("a saved placement");
    let [a, b] = ["a", "b"].map(context);
    // One definition placed twice: the same definition and ids, two placements.
    assert_eq!(a.definition, b.definition);
    assert_ne!(a.occurrence, b.occurrence);
    assert!(a.occurrence.is_some() && a.assembly_occurrence.is_some());
    let face = definition.faces()[0];
    let stable = face.stable_entity_id().to_string();

    // Untargeted inspect gives the context once; with an id it is that face's selection.
    let listing = ok(&session.inspect("b", None, false));
    assert_eq!(listing["selection_context"], json!(b));
    assert_eq!(listing["entities"]["faces"][0].get("selection"), None);
    assert_eq!(listing["entities"]["bodies"][0].get("selection"), None);
    let listed = listing["entities"]["faces"]
        .as_array()
        .expect("faces")
        .iter()
        .find(|f| f["id"] == stable)
        .expect("the face is listed");
    let selection = b.select(stable.clone());
    let targeted = ok(&session.inspect("b", Some(std::slice::from_ref(&stable)), false));
    assert_eq!(
        targeted["entities"]["faces"][0]["selection"],
        json!(selection)
    );
    assert_eq!(targeted["entities"]["faces"][0]["centre"], listed["centre"]);
    assert_eq!(targeted.get("selection_context"), None);
    // A body asked for has its selection too, and it finds the body again on b.
    let body = definition.bodies()[0].stable_entity_id().to_string();
    let bodies = ok(&session.inspect("b", Some(std::slice::from_ref(&body)), false));
    let body_selection: golf_live_protocol::EntitySelection =
        serde_json::from_value(bodies["entities"]["bodies"][0]["selection"].clone())
            .expect("a body's selection");
    assert_eq!(body_selection, b.select(body.clone()));
    assert_eq!(
        session
            .resolve_selection(&body_selection)
            .expect("the body of b")
            .part,
        "b"
    );

    // The selection works; the same selection with its id replaced by the record key does not.
    let request = |selection: &golf_live_protocol::EntitySelection, session: &mut Session| {
        session.handle_without_render(
            &json!({"method": "inspect", "params": {"part": "b", "selections": [selection]}})
                .to_string(),
            &mut NoEvents,
        )
    };
    ok(&request(&selection, &mut session));
    let raw = golf_live_protocol::EntitySelection {
        id: face.debug_record_key().to_string(),
        ..selection.clone()
    };
    let refused = request(&raw, &mut session);
    assert_eq!(refused.value["error"]["kind"], "bad_request");
    assert!(
        refused.value["error"]["message"]
            .as_str()
            .is_some_and(|m| m.contains("record key")),
        "{}",
        refused.value
    );

    // Features and validation give the placement's context for their stable ids.
    let features = session.features("a", Some(1)).expect("features");
    assert_eq!(features.selection_context, Some(a.clone()));
    let validated = ok(&session.validate("b", None, &mut NoEvents));
    assert_eq!(validated["selection_context"], json!(b));

    // Contacts give one context per part, in the order of the pair's parts.
    let between = ok(&contacts(
        &mut session,
        json!({"between": [{"part": "b"}, {"part": "a"}], "within": 200}),
    ));
    assert_eq!(between["parts"], json!(["b", "a"]));
    assert_eq!(between["selection_contexts"], json!([b, a]));
    let faces = between["faces"].as_array().expect("the nearest faces");
    for (id, record) in faces
        .iter()
        .zip(between["debug_records"].as_array().expect("records"))
    {
        let id = id
            .as_str()
            .expect("a stable id")
            .parse()
            .expect("a stable id");
        assert_eq!(
            definition
                .entity_by_stable_id(&id)
                .expect("a face of the definition")
                .debug_record_key()
                .to_string(),
            record.as_str().expect("a record")
        );
    }
    let survey = ok(&contacts(&mut session, json!({"within": 200})));
    assert_eq!(survey["pairs"][0]["parts"], json!(["a", "b"]));
    assert_eq!(survey["pairs"][0]["selection_contexts"], json!([a, b]));
}

#[test]
fn an_unsaved_part_has_stable_ids_of_its_own_and_no_selection_context() {
    let part = cuboid();
    let mut session = Session::new();
    session
        .commit(&mut run_of(&[("box", &part), ("lid", &plate())]))
        .expect("a run");
    let listing = ok(&session.inspect("box", None, false));
    assert_eq!(listing.get("selection_context"), None);
    assert_eq!(
        listing["entities"]["faces"][0]["id"],
        json!(part.faces()[0].stable_entity_id().to_string())
    );
    assert_eq!(
        ok(&session.validate("box", None, &mut NoEvents)).get("selection_context"),
        None
    );
    let survey = ok(&contacts(&mut session, json!({"within": 1000})));
    assert_eq!(survey["pairs"][0].get("selection_contexts"), None);
}

#[test]
fn a_picked_face_goes_through_inspect_contacts_and_a_placed_highlight() {
    let (model, mut session) = placed_twice();
    let face = model.parts[0].faces()[0];
    let picked = session
        .pick_result("b", face.debug_record_key())
        .expect("a face of b");
    let stable = face.stable_entity_id().to_string();
    assert_eq!(picked["part"], "b");
    assert_eq!(picked["entity"]["id"], stable);
    assert_eq!(picked["entity"].get("debug_record"), None);
    let selection = picked["selection"].clone();
    let inspect = |part: &str, session: &mut Session| {
        let request = json!({"method": "inspect",
            "params": {"part": part, "selections": [selection.clone()]}});
        session.handle_without_render(&request.to_string(), &mut NoEvents)
    };
    let inspected = ok(&inspect("b", &mut session));
    let listed = &inspected["entities"]["faces"][0];
    assert_eq!(listed["id"], stable);
    assert_eq!(listed["selection"], selection);
    assert_eq!(listed["centre"], picked["entity"]["centre"]);
    // b is placed 100 mm along x from a.
    let by_id = ok(&session.inspect("a", Some(std::slice::from_ref(&stable)), false));
    let centre = |value: &Value| value["centre"][0].as_f64().expect("a centre");
    assert_eq!(
        centre(listed) - centre(&by_id["entities"]["faces"][0]),
        100.
    );
    assert_eq!(
        inspect("a", &mut session).value["error"]["kind"],
        "bad_request"
    );
    let between = ok(&contacts(
        &mut session,
        json!({"between": [{"selections": [selection.clone()]}, {"part": "a"}]}),
    ));
    assert_eq!(between["parts"], json!(["b", "a"]));
    // Both placements have the stable id, so a bare id is refused; a placed highlight is not.
    let ambiguous = session.render(
        &Render {
            highlight: vec![stable],
            size: [64, 48],
            ..Render::default()
        },
        &Renderer::cpu(),
        &mut NoEvents,
    );
    assert_eq!(ambiguous.value["error"]["kind"], "bad_request");
    assert!(
        ambiguous.value["error"]["message"]
            .as_str()
            .is_some_and(|m| m.contains(r#"["a", "b"]"#)),
        "{}",
        ambiguous.value
    );
    let resolved = session
        .resolve_selection(&serde_json::from_value(selection).expect("a selection"))
        .expect("b's face");
    let placed = session.render(
        &Render {
            placed_highlights: vec![golf_live_protocol::PlacedHighlight {
                part: resolved.drawn_key,
                id: resolved.entity.to_string(),
            }],
            size: [64, 48],
            ..Render::default()
        },
        &Renderer::cpu(),
        &mut NoEvents,
    );
    let highlight = &ok(&placed)["resolved_render"]["highlight"];
    assert_eq!(highlight["a"], json!([]));
    assert_eq!(highlight["b"], json!([face.debug_record_key().to_string()]));
}

#[test]
fn inspect_lists_a_cosmetic_thread_by_id_and_links_it_with_its_faces() {
    use golf::transfer::AssemblyLayout;
    use golf::transfer::Definition;
    use golf::transfer::PlacementRecord;

    let rod = Part::threaded_rod("M6", 30., None, None).expect("an M6 rod");
    let thread = rod.threads()[0];
    let faces = thread.faces(&rod).expect("its faces");
    let model = api::AssemblyModel {
        parts: vec![std::sync::Arc::new(rod)],
        layout: AssemblyLayout {
            occurrence_id: Default::default(),
            name: "model".into(),
            assemblies: Vec::new(),
            roots: vec![PlacementRecord {
                occurrence_id: Default::default(),
                name: Some("rod".into()),
                target: Definition::Part(0),
                colour: None,
                location: Default::default(),
                bodies: None,
            }],
        },
    };
    let mut session = Session::from_saved_model(
        &model,
        golf_session::ArtifactContext {
            model: "rod".into(),
            fingerprint: "f".repeat(64),
        },
    )
    .expect("a placed rod");
    let stable = |id: api::StableEntityId| id.to_string();
    let thread_id = stable(thread.stable_entity_id());
    let face_ids = faces
        .iter()
        .map(|f| stable(f.stable_entity_id()))
        .collect::<Vec<_>>();
    let listing = ok(&session.inspect("rod", None, false));
    let threads = listing["entities"]["threads"].as_array().expect("threads");
    assert_eq!(threads.len(), 1);
    assert_eq!(threads[0]["id"], thread_id);
    assert_eq!(threads[0]["spec"], "M6");
    assert_eq!(threads[0]["side"], "external");
    assert_eq!(threads[0]["faces"], json!(face_ids));
    let linked = listing["entities"]["faces"]
        .as_array()
        .expect("faces")
        .iter()
        .filter(|f| f["threads"] == json!([thread_id]))
        .map(|f| f["id"].clone())
        .collect::<Vec<_>>();
    assert_eq!(
        linked,
        face_ids.iter().map(|id| json!(id)).collect::<Vec<_>>()
    );
    let direct = ok(&session.inspect("rod", Some(std::slice::from_ref(&thread_id)), false));
    assert_eq!(direct["entities"]["threads"][0]["id"], thread_id);
    assert_eq!(
        direct["entities"]["threads"][0]["selection"]["id"],
        thread_id
    );
    let selection = serde_json::from_value(direct["entities"]["threads"][0]["selection"].clone())
        .expect("thread selection");
    let resolved = session.resolve_selection(&selection).expect("rod thread");
    let placed = session.render(
        &Render {
            placed_highlights: vec![golf_live_protocol::PlacedHighlight {
                part: resolved.drawn_key,
                id: resolved.entity.to_string(),
            }],
            size: [64, 48],
            ..Render::default()
        },
        &Renderer::cpu(),
        &mut NoEvents,
    );
    assert_eq!(
        ok(&placed)["resolved_render"]["highlight"]["rod"],
        json!([resolved.entity.to_string()])
    );
    let summary = ok(&session.inspect("rod", None, true));
    assert_eq!(summary["entities"]["threads"], 1);
}

#[test]
fn two_reads_of_a_saved_model_give_the_same_selection() {
    let (model, _) = placed_twice();
    let bytes = model.pickle_bytes().expect("the model saves");
    let selection = || {
        let read = api::AssemblyModel::from_pickle_bytes(&bytes).expect("the model reads");
        let face = read.parts[0].faces()[0];
        Session::from_saved_model(
            &read,
            golf_session::ArtifactContext {
                model: "bracket".into(),
                fingerprint: "f".repeat(64),
            },
        )
        .expect("a session of the read")
        .selection_for("b", face.debug_record_key())
        .expect("a face of b")
    };
    let first = selection();
    assert_eq!(first.definition, model.parts[0].part().key().to_string());
    assert_eq!(
        first.id,
        model.parts[0].faces()[0].stable_entity_id().to_string()
    );
    assert_eq!(selection(), first);
}

#[test]
fn features_of_a_saved_part_give_each_feature_face_its_stable_id() {
    use golf::transfer::AssemblyLayout;
    use golf::transfer::Definition;
    use golf::transfer::PlacementRecord;
    use golf::transfer::geometry::Transform;

    // Two plates in one part: placed where it was made, moved and turned, and as its second
    // plate alone.
    let mut other = plate();
    other
        .move_by(&Location::translation(60., 0., 0.).expect("finite location"))
        .expect("a moved plate");
    let plates = Part::union(&[&plate(), &other]).expect("two plates");
    let second = plates.bodies()[1];
    let moved = Location::translation(5., -7., 3.)
        .and_then(|shift| shift * Location::rotation(0., 0., 40.)?)
        .expect("finite location");
    let root = |name: &str, location: &Location, bodies| PlacementRecord {
        occurrence_id: Default::default(),
        name: Some(name.into()),
        target: Definition::Part(0),
        colour: None,
        location: Transform::from_kernel(location.pose()),
        bodies,
    };
    let model = api::AssemblyModel {
        parts: vec![std::sync::Arc::new(plates)],
        layout: AssemblyLayout {
            occurrence_id: Default::default(),
            name: "model".into(),
            assemblies: Vec::new(),
            roots: vec![
                root("still", &Location::IDENTITY, None),
                root("moved", &moved, None),
                root("second", &moved, Some(vec![second.chosen()])),
            ],
        },
    };
    let mut session = Session::from_saved_model(
        &model,
        golf_session::ArtifactContext {
            model: "plates".into(),
            fingerprint: "f".repeat(64),
        },
    )
    .expect("placed plates");
    let in_definition = |faces: &[String]| {
        faces.iter().all(|face| {
            let id = face.parse::<api::StableEntityId>().expect("a stable id");
            model.parts[0].entity_by_stable_id(&id).is_ok()
        })
    };
    let mut holes = Vec::new();
    let mut contexts = Vec::new();
    for name in ["still", "moved", "second"] {
        let analysis = session.features(name, Some(1)).expect("features");
        for hole in &analysis.holes {
            assert!(in_definition(&hole.faces), "{name}");
            assert!(
                hole.steps.iter().all(|step| in_definition(&step.faces)),
                "{name}"
            );
        }
        for wall in &analysis.thin_walls {
            assert!(in_definition(&wall.faces), "{name}");
        }
        let context = analysis.selection_context.clone().expect("a saved part");
        assert_eq!(
            context,
            session.selection_context(name).expect("a saved part")
        );
        contexts.push(context);
        holes.push(
            analysis
                .holes
                .iter()
                .map(|hole| hole.faces.clone())
                .collect::<std::collections::BTreeSet<_>>(),
        );
    }
    // Each placement has its own context, of the one saved definition.
    assert!(
        contexts
            .iter()
            .all(|c| c.definition == contexts[0].definition)
    );
    assert_ne!(contexts[0].occurrence, contexts[1].occurrence);
    // Moving the plates finds the same holes; the second plate alone has half of them.
    assert_eq!(holes[0].len(), 8);
    assert_eq!(holes[1], holes[0]);
    assert_eq!(holes[2].len(), 4);
    assert!(holes[2].is_subset(&holes[0]));
    let excluded = holes[0].difference(&holes[2]).next().expect("first plate");
    let refused = session.inspect("second", Some(&excluded[..1]), false);
    assert_eq!(refused.value["error"]["kind"], "not_found");
}

#[test]
fn a_part_the_model_returns_alone_has_no_occurrence_and_duplicate_roots_keep_theirs() {
    use golf::transfer::AssemblyLayout;
    use golf::transfer::Definition;
    use golf::transfer::PlacementRecord;

    let root = |name: &str, target| PlacementRecord {
        occurrence_id: Default::default(),
        name: Some(name.to_owned()),
        target: Definition::Part(target),
        colour: None,
        location: Default::default(),
        bodies: None,
    };
    let model = api::AssemblyModel {
        parts: vec![std::sync::Arc::new(cuboid()), std::sync::Arc::new(plate())],
        layout: AssemblyLayout {
            occurrence_id: Default::default(),
            name: "model".into(),
            assemblies: Vec::new(),
            roots: vec![root("box", 0), root("box", 0), root("plate", 1)],
        },
    };
    let session = Session::from_saved_model(
        &model,
        golf_session::ArtifactContext {
            model: "parts".into(),
            fingerprint: "f".repeat(64),
        },
    )
    .expect("three root placements");
    let plate_face = model.parts[1].faces()[0].debug_record_key();
    let alone = session
        .selection_for("plate", plate_face)
        .expect("a face of the plate");
    assert_eq!(
        (&alone.occurrence, &alone.assembly_occurrence),
        (&None, &None)
    );
    assert_eq!(
        session.resolve_selection(&alone).expect("found again").part,
        "plate"
    );
    let box_face = model.parts[0].faces()[0].debug_record_key();
    let [first, second] = ["box", "box_2"].map(|part| {
        session
            .selection_for(part, box_face)
            .expect("a face of a box")
    });
    assert_ne!(first.occurrence, None);
    assert_ne!(first.occurrence, second.occurrence);
    assert_eq!(
        session
            .resolve_selection(&second)
            .expect("the second box")
            .part,
        "box_2"
    );
}
