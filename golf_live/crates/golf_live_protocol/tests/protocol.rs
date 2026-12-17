/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::collections::BTreeMap;

use golf_live_protocol::Analyse;
use golf_live_protocol::Bundle;
use golf_live_protocol::BundleWasm;
use golf_live_protocol::Configure;
use golf_live_protocol::Display;
use golf_live_protocol::ErrorKind;
use golf_live_protocol::ErrorReply;
use golf_live_protocol::Export;
use golf_live_protocol::FeatureAnalysis;
use golf_live_protocol::Features;
use golf_live_protocol::Format;
use golf_live_protocol::InFolder;
use golf_live_protocol::Inspect;
use golf_live_protocol::Method;
use golf_live_protocol::NamedView;
use golf_live_protocol::On;
use golf_live_protocol::Phase;
use golf_live_protocol::Render;
use golf_live_protocol::Request;
use golf_live_protocol::Response;
use golf_live_protocol::ResponseBody;
use golf_live_protocol::SessionMethod;
use golf_live_protocol::ThreadOutput;
use golf_live_protocol::View;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::json;

fn round_trip<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(value: T) {
    let text = serde_json::to_string(&value).expect("every protocol type writes as JSON");
    let back: T = serde_json::from_str(&text).expect("what was written reads back");
    assert_eq!(back, value, "{text}");
}

#[test]
fn bundle_wasm_defaults_to_both_and_rejects_unknown_choices() {
    let default: Bundle = serde_json::from_value(json!({"out": "page"}))
        .expect("an older bundle request defaults to both copies");
    assert_eq!(default.wasm, BundleWasm::Both);
    for (value, expected) in [
        ("binary", BundleWasm::Binary),
        ("base64", BundleWasm::Base64),
    ] {
        let request: Bundle = serde_json::from_value(json!({"out": "page", "wasm": value}))
            .expect("a named WASM choice is accepted");
        assert_eq!(request.wasm, expected);
        round_trip(request);
    }
    assert!(serde_json::from_value::<Bundle>(json!({"out": "page", "wasm": "unknown"})).is_err());
}

#[test]
fn each_request_reads_back_what_it_writes() {
    let methods = [
        Method::Configure(Configure {
            limits: Phase::ALL
                .iter()
                .map(|&p| (p, p.default_limit().as_secs_f64()))
                .collect(),
            memory_limit: Some(1 << 30),
        }),
        Method::RenderModel {
            model: "build/stand".into(),
            render: InFolder {
                params: serde_json::from_value(json!({"views": ["iso"]})).expect("render settings"),
                folder: "build/render".into(),
            },
        },
    ];
    for (id, method) in methods.into_iter().enumerate() {
        round_trip(Request {
            id: id as u64,
            method,
        });
    }
    for method in [
        SessionMethod::Inspect(Inspect {
            part: "plate".into(),
            ids: Some(vec!["Face#3@0123abcd".into()]),
            debug_record_keys: vec!["Face(3v1)".into()],
            selections: Vec::new(),
            summary: false,
            version: None,
        }),
        SessionMethod::Features(Features {
            part: "plate".into(),
            version: Some(3),
        }),
        SessionMethod::Contacts(
            serde_json::from_value(json!({
                "between": [{"part": "plate"}, {"part": "pin", "faces": ["Face#3@0123abcd"]}],
                "within": 0.5
            }))
            .expect("contacts between a part and some faces of another is valid"),
        ),
        SessionMethod::Render(InFolder {
            params: serde_json::from_value(json!({"views": ["top", [1, 1, 1]], "sheet": true}))
                .expect("a render with views and a sheet is valid"),
            folder: "renders".into(),
        }),
        SessionMethod::Export(InFolder {
            params: Export {
                parts: None,
                format: Format::Glb,
                threads: Some(ThreadOutput::Modelled),
            },
            folder: "exports".into(),
        }),
        SessionMethod::Describe,
    ] {
        round_trip(method);
    }
}

#[test]
fn features_reply_reads_back_with_steps_and_nearest_points() {
    let value = json!({
        "part": "plate", "version": 3, "skipped": [],
        "selection_context": {"schema": "golf.selection.v1", "model": "plate",
            "fingerprint": "f", "definition": "d", "occurrence": null,
            "assembly_occurrence": null},
        "holes": [{
            "id": "Hole(1v3)", "faces": ["Face#1@0123abcd"], "entry": [0., 0., 0.],
            "axis": {"origin": [0., 0., 0.], "direction": [0., 0., -1.]},
            "depth_mm": 5., "diameter_mm": 2., "kind": "BlindFlat",
            "entry_occluded": false, "exit_occluded": true,
            "steps": [{"kind": "Cylinder", "faces": ["Face#1@0123abcd"],
                "start_mm": 1., "length_mm": 4.,
                "min_radius_mm": 1., "max_radius_mm": 1.}]
        }],
        "thin_walls": [{"id": "Wall(1v3)", "faces": ["Face#2@0123abcd", "Face#3@0123abcd"],
            "thickness_mm": 0.5, "nearest_points": [[0., 0., 0.], [0., 0., 0.5]]}]
    });
    let mut uncertain = value.clone();
    uncertain["holes"][0]["entry_occluded"] = json!(null);
    let partial: FeatureAnalysis =
        serde_json::from_value(uncertain).expect("an inconclusive entry");
    assert_eq!(partial.holes[0].entry_occluded, None);
    assert_eq!(partial.holes[0].exit_occluded, Some(true));
    round_trip(partial);
    for flag in ["entry_occluded", "exit_occluded"] {
        let mut missing = value.clone();
        missing["holes"][0]
            .as_object_mut()
            .expect("hole")
            .remove(flag);
        assert!(serde_json::from_value::<FeatureAnalysis>(missing).is_err());
    }
    let mut missing_length = value.clone();
    missing_length["holes"][0]["steps"][0]
        .as_object_mut()
        .expect("a step is an object")
        .remove("length_mm");
    assert!(serde_json::from_value::<FeatureAnalysis>(missing_length).is_err());
    let mut missing_start = value.clone();
    missing_start["holes"][0]["steps"][0]
        .as_object_mut()
        .expect("a step is an object")
        .remove("start_mm");
    assert!(serde_json::from_value::<FeatureAnalysis>(missing_start).is_err());
    let reply: FeatureAnalysis =
        serde_json::from_value(value.clone()).expect("feature reply reads");
    round_trip(reply.clone());
    assert_eq!(
        serde_json::to_value(reply).expect("feature reply writes"),
        value
    );
}

#[test]
fn worker_requests_reject_retired_methods_and_in_process_operations() {
    for method in [
        "run", "classify", "restore", "analyse", "select", "release", "describe", "render",
    ] {
        assert!(serde_json::from_value::<Request>(json!({"id": 1, "method": method})).is_err());
    }
    round_trip(SessionMethod::Describe);
}

#[test]
fn render_feature_references_round_trip_and_follow_the_schema() {
    let value = json!({"show_features": [{"part": "brian", "id": "Wall(10v12)"}]});
    let request: Render = serde_json::from_value(value.clone()).expect("render references read");
    assert_eq!(request.show_features[0].part, "brian");
    assert_eq!(
        serde_json::to_value(&request).expect("render writes")["show_features"],
        value["show_features"]
    );
}

#[test]
fn display_and_png_render_keep_their_plane_list_and_ghost_fields() {
    let cut = json!({"section":[[1., 0., 0., 2.], [0., 1., 0., 3.], [0., 0., 1., 4.]],
        "section_ghost":true});
    let display: Display = serde_json::from_value(cut.clone()).expect("script display reads cuts");
    let render: Render = serde_json::from_value(cut.clone()).expect("PNG render reads cuts");
    for written in [
        serde_json::to_value(&display).expect("display writes"),
        serde_json::to_value(&render).expect("render writes"),
    ] {
        assert_eq!(written["section"], cut["section"]);
        assert_eq!(written["section_ghost"], true);
        assert!(written.get("sections").is_none());
        assert!(written.get("feature_section").is_none());
    }
    round_trip(display);
    round_trip(render);
    let request: SessionMethod = serde_json::from_value(json!({"method":"render",
        "params":{"folder":"images", "section":cut["section"], "section_ghost":true}}))
    .expect("render message retains the image fields");
    assert_eq!(
        serde_json::to_value(&request).expect("render message writes")["params"]["section"],
        cut["section"]
    );
    round_trip(request);
}

#[test]
fn render_defaults_to_one_iso_view_or_four_views_on_a_sheet() {
    let render: Render = serde_json::from_value(json!({})).expect("every field has a default");
    assert_eq!(render.views(), vec![View::Named(NamedView::Iso)]);
    assert_eq!(render.size, [800, 600]);
    assert!(render.frame.is_empty());
    assert_eq!(render.frame_box, None);
    let sheet: Render = serde_json::from_value(json!({"sheet": true})).expect("a sheet");
    assert_eq!(
        sheet.views(),
        [
            NamedView::Top,
            NamedView::Front,
            NamedView::Right,
            NamedView::Iso
        ]
        .map(View::Named)
    );
}

#[test]
fn each_response_reads_back_what_it_writes() {
    let mut error = ErrorReply::new(ErrorKind::Timeout, "the script ran for 120 s");
    error.details.phase = Some(Phase::Script);
    error.details.line = Some(12);
    for body in [
        ResponseBody::Progress(Phase::Mesh),
        ResponseBody::Ok(json!({"parts": []})),
        ResponseBody::Error(error),
    ] {
        for restart in [false, true] {
            round_trip(Response {
                id: 7,
                body: body.clone(),
                restart,
            });
        }
    }
    let progress = serde_json::to_value(Response {
        id: 7,
        body: ResponseBody::Progress(Phase::Measure),
        restart: false,
    })
    .expect("progress writes as JSON");
    assert_eq!(progress, json!({"id": 7, "progress": "measure"}));
    let last: Response = serde_json::from_value(json!({"id": 8, "ok": {}, "restart": true}))
        .expect("a reply after which the worker stops reads");
    assert!(last.restart);
}

#[test]
fn golf_error_detail_keeps_aligned_null_slots() {
    let value = json!({
        "kind": "golf",
        "message": "fillet: radius too large",
        "golf": {
            "kind": "Failed",
            "operation": "fillet",
            "entities": ["#1@h", null, "#1@h"],
            "debug_record_keys": ["Edge(2v1)", "Edge(5v1)", "Edge(2v1)"],
            "operand_indices": [0, null, 0],
        },
    });
    let error: ErrorReply = serde_json::from_value(value.clone()).expect("a golf error reads");
    let golf = error.details.golf.as_ref().expect("golf detail");
    assert_eq!(
        golf.entities,
        [Some("#1@h".to_owned()), None, Some("#1@h".to_owned())]
    );
    assert_eq!(golf.operand_indices, [Some(0), None, Some(0)]);
    let mut written = serde_json::to_value(&error).expect("a golf error writes");
    written.as_object_mut().expect("an object").remove("next");
    assert_eq!(written, value);
    let missing = json!({"kind": "golf", "message": "m", "golf": {"kind": "Failed", "operation": "fillet", "entities": []}});
    assert!(serde_json::from_value::<ErrorReply>(missing).is_err());
}

#[test]
fn compare_assembly_options_preserve_zero_and_cli_units() {
    let options = json!({
        "default_tolerance": 0.0001, "pair_options": {},
        "exhaustive_pair_limit": 0, "max_posting_visits": 0, "max_candidates": 0,
        "max_part_pairs": 0, "max_reuse_checks": 0, "max_geometry_groups": 0,
        "max_group_members": 0, "max_group_details": 0, "max_group_checks": 0,
        "max_classifications": 0, "max_context_checks": 0, "max_occurrence_checks": 0,
        "position_tolerance": 0.02, "angle_tolerance": 0.01,
        "max_candidate_details": 0, "max_alternatives": 0, "max_group_diagnostics": 0,
        "max_parent_entity_details": 0
    });
    let wire = json!({"id": 1, "method": "compare_assemblies", "params": {
        "old": "/project/old.step", "new": "/project/new.step", "options": options
    }});
    let request: Request = serde_json::from_value(wire.clone()).expect("all options read");
    assert_eq!(
        serde_json::to_value(&request).expect("request writes"),
        wire
    );
    round_trip(request);
}

#[test]
fn an_unknown_argument_is_refused() {
    let read = serde_json::from_value::<Inspect>(json!({"part": "plate", "colour": "red"}))
        .map_err(|e| e.to_string());
    assert_eq!(
        read,
        Err(
            "unknown field `colour`, expected one of `part`, `ids`, `debug_record_keys`, `selections`, `summary`, `version`"
                .to_owned()
        )
    );
}

#[test]
fn each_phase_has_a_setting_and_an_environment_variable() {
    assert_eq!(Phase::Script.setting(), "timeout-script");
    assert_eq!(
        Phase::Script.environment_variable(),
        "GOLF_LIVE_TIMEOUT_SCRIPT"
    );
    assert_eq!(Phase::Script.default_limit().as_secs(), 120);
}

#[test]
fn on_is_one_target_or_a_target_for_each_role() {
    let read = |value| serde_json::from_value::<Analyse>(value).map(|a| a.on);
    assert_eq!(
        read(json!({"script": "a.py", "on": 3})).ok(),
        Some(Some(On::One(json!(3))))
    );
    assert_eq!(
        read(json!({"script": "a.py", "on": "parts/plate.py"})).ok(),
        Some(Some(On::One(json!("parts/plate.py"))))
    );
    assert_eq!(
        read(json!({"script": "a.py", "on": {"before": 2}})).ok(),
        Some(Some(On::Roles(BTreeMap::from([(
            "before".to_owned(),
            json!(2)
        )]))))
    );
    assert!(read(json!({"script": "a.py", "label": "x"})).is_err());
}

fn selection_json() -> serde_json::Value {
    json!({
        "schema": "golf.selection.v1",
        "model": "bracket",
        "fingerprint": "ab".repeat(32),
        "definition": "def",
        "id": "Face#3@history",
        "occurrence": {"root": "r", "path": ["a", "b"]},
        "assembly_occurrence": {"root": "s", "path": ["b"]},
    })
}

#[test]
fn a_selection_reads_back_what_it_writes_and_refuses_another_schema_or_field() {
    let value = selection_json();
    let selection: golf_live_protocol::EntitySelection =
        serde_json::from_value(value.clone()).expect("a v1 selection reads");
    assert_eq!(
        selection.occurrence,
        Some(golf_live_protocol::OccurrenceRef {
            root: "r".into(),
            path: vec!["a".into(), "b".into()],
        })
    );
    assert_eq!(serde_json::to_value(&selection).expect("writes"), value);
    let mut other = value.clone();
    other["schema"] = json!("golf.selection.v2");
    assert!(serde_json::from_value::<golf_live_protocol::EntitySelection>(other).is_err());
    let mut extra = value.clone();
    extra["name"] = json!("bore");
    assert!(serde_json::from_value::<golf_live_protocol::EntitySelection>(extra).is_err());
    let mut bare = value;
    bare.as_object_mut().map(|m| m.remove("occurrence"));
    bare.as_object_mut()
        .map(|m| m.remove("assembly_occurrence"));
    let bare: golf_live_protocol::EntitySelection =
        serde_json::from_value(bare).expect("a selection may leave its placement out");
    assert_eq!((bare.occurrence, bare.assembly_occurrence), (None, None));
}

#[test]
fn a_selection_context_with_an_id_is_the_selection_and_has_every_other_field() {
    let mut context = selection_json();
    context.as_object_mut().map(|m| m.remove("id"));
    let read: golf_live_protocol::SelectionContext =
        serde_json::from_value(context.clone()).expect("a context reads");
    assert_eq!(serde_json::to_value(&read).expect("writes"), context);
    assert_eq!(
        serde_json::to_value(read.select("Face#3@history".into())).expect("writes"),
        selection_json()
    );
    let mut with_id = context.clone();
    with_id["id"] = json!("Face#3@history");
    assert!(serde_json::from_value::<golf_live_protocol::SelectionContext>(with_id).is_err());
    let mut unplaced = context;
    unplaced["occurrence"] = json!(null);
    unplaced["assembly_occurrence"] = json!(null);
    let unplaced: golf_live_protocol::SelectionContext =
        serde_json::from_value(unplaced).expect("a part shown alone has no occurrence");
    let written = serde_json::to_value(&unplaced).expect("writes");
    assert_eq!(
        (&written["occurrence"], &written["assembly_occurrence"]),
        (&json!(null), &json!(null))
    );
}

#[test]
fn inspect_contacts_and_render_carry_selections_and_placed_highlights() {
    let inspect: Inspect =
        serde_json::from_value(json!({"part": "plate", "selections": [selection_json()]}))
            .expect("inspect reads selections");
    assert_eq!(inspect.selections[0].id, "Face#3@history");
    round_trip(inspect);
    let contacts: golf_live_protocol::Contacts = serde_json::from_value(json!({
        "between": [{"selections": [selection_json()]}, {"part": "base"}],
    }))
    .expect("a contacts side may be selections alone");
    let [a, b] = contacts.between.clone().expect("two sides");
    assert_eq!((a.part, b.part.as_deref()), (None, Some("base")));
    round_trip(contacts);
    let placed = json!([{"part": "0123", "id": "Face(3v1)"},
        {"part": "4567", "id": "Edge(2v1)"}]);
    let render: Render = serde_json::from_value(json!({"placed_highlights": placed}))
        .expect("render reads placed highlights");
    assert_eq!(render.placed_highlights.len(), 2);
    assert_eq!(
        serde_json::to_value(&render).expect("writes")["placed_highlights"],
        placed
    );
}
