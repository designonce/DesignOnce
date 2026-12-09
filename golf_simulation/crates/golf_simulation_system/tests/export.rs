/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

// The system recording file: groups in the metadata, the export round trip through JSON, and the
// checks of parts, bodies, motions and views against the run.
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use golf_simulation_system::Error;
use golf_simulation_system::ExaggerationView;
use golf_simulation_system::ExportError;
use golf_simulation_system::ExportSpec;
use golf_simulation_system::GroupKind;
use golf_simulation_system::GroupMeta;
use golf_simulation_system::LineStyle;
use golf_simulation_system::MeasureView;
use golf_simulation_system::Model;
use golf_simulation_system::Motion;
use golf_simulation_system::MotionKind;
use golf_simulation_system::RECORDING_FILE_FORMAT;
use golf_simulation_system::RECORDING_FILE_VERSION;
use golf_simulation_system::RecordingBody;
use golf_simulation_system::RecordingPart;
use golf_simulation_system::Run;
use golf_simulation_system::ScopeLimit;
use golf_simulation_system::ScopeSeries;
use golf_simulation_system::ScopeView;
use golf_simulation_system::Sense;
use golf_simulation_system::SystemRecordingFile;
use golf_simulation_system::TraceView;
use golf_simulation_system::Views;
use itertools::Itertools;
use serde_json::Value;
use serde_json::json;

const STEP: f64 = 1. / 1024.;

fn c(value: f64, unit: &str) -> Value {
    json!({"c": value, "u": unit})
}

/// A rotor driving a nut through a screw, a carriage that a clutch joins to the nut, and a brake
/// that holds the carriage to the frame.
fn run() -> Run {
    run_with_windows(&[])
}

fn run_with_windows(windows: &[[f64; 2]]) -> Run {
    let spec = json!({
        "schema": 1, "name": "screw",
        "settings": {"timestep": STEP},
        "network": {
            "nodes": [{"id": "frame", "domain": "rotational", "reference": true},
                      {"id": "ground", "domain": "translational", "reference": true},
                      {"id": "rotor", "domain": "rotational"},
                      {"id": "nut", "domain": "translational"},
                      {"id": "carriage", "domain": "translational"}],
            "elements": [
                {"id": "inertia", "kind": "storage", "a": "rotor", "value": c(1e-3, "kg·m²")},
                {"id": "mass", "kind": "storage", "a": "carriage", "value": c(1., "kg")},
                {"id": "drive", "kind": "source", "a": "frame", "b": "rotor", "value": c(0.01, "N·m")},
                {"id": "screw", "kind": "ideal_transformer", "a": "rotor", "b": "nut", "ratio": c(0.001, "m/rad")},
                {"id": "clutch", "kind": "lock", "a": "nut", "b": "carriage"},
                {"id": "brake", "kind": "lock", "a": "carriage", "b": "ground"}
            ]
        },
        "monitors": [{"id": "top_speed", "kind": "max", "expr": {"ref": "rotor.across"}}],
        "record": {"vars": ["rotor.position"], "interval": 0.125, "full_rate": ["nut.position"],
                   "windows": windows}
    });
    let model = Model::from_json(&spec.to_string()).expect("the spec is valid");
    let mut run = Run::new(Arc::new(model));
    run.advance(0.5, &AtomicBool::new(false))
        .expect("the advance runs");
    run
}

fn part(name: &str) -> RecordingPart {
    RecordingPart::inline(name, "AAEC")
}

fn translate(variable: &str) -> Motion {
    Motion {
        variable: variable.into(),
        kind: MotionKind::Translate,
        axis: [3., 0., 4.],
        origin_mm: None,
        scale: 1000.,
        offset: 0.,
    }
}

fn rotate(variable: &str) -> Motion {
    Motion {
        variable: variable.into(),
        kind: MotionKind::Rotate,
        axis: [0., 0., 2.],
        origin_mm: Some([10., 0., 0.]),
        scale: 1.,
        offset: 0.5,
    }
}

fn body(part: &str, parent: Option<&str>, motions: Vec<Motion>) -> RecordingBody {
    RecordingBody {
        part: part.into(),
        parent: parent.map(String::from),
        motions,
    }
}

fn spec() -> ExportSpec {
    ExportSpec {
        parts: vec![part("screw"), part("nut")],
        bodies: vec![
            body("screw", None, vec![rotate("rotor.position")]),
            body("nut", Some("screw"), vec![translate("nut.position")]),
        ],
        views: Views {
            scopes: vec![
                ScopeView {
                    title: "Positions".into(),
                    variables: vec!["rotor.position".into(), "nut.position".into()],
                    series: Vec::new(),
                    unit: None,
                    limits: Vec::new(),
                },
                ScopeView {
                    title: "Nut".into(),
                    variables: Vec::new(),
                    series: vec![ScopeSeries {
                        variable: "nut.position".into(),
                        label: Some("nut".into()),
                        style: Some(LineStyle::Dashed),
                        colour: Some("#c0392b".into()),
                    }],
                    unit: Some("m".into()),
                    limits: vec![ScopeLimit {
                        value: 0.002,
                        label: Some("end stop".into()),
                    }],
                },
            ],
            measures: vec![MeasureView {
                label: "Top speed".into(),
                monitor: "top_speed".into(),
                limit: Some(100.),
                sense: Some(Sense::Max),
            }],
            traces: vec![TraceView {
                part: "nut".into(),
                point_mm: [0., 5., 0.],
                label: None,
            }],
            exaggeration: vec![ExaggerationView {
                label: "Nut travel".into(),
                motions: vec![("nut".into(), 0)],
                factor: 10.,
                about: 0.001,
            }],
        },
        precision: None,
        compact: true,
    }
}

fn export_error(spec: ExportSpec) -> ExportError {
    match run().export(spec) {
        Err(Error::Export(e)) => e,
        other => panic!("the export should fail its checks, got {other:?}"),
    }
}

#[test]
fn metadata_lists_transformer_groups_then_one_group_per_lock() {
    let groups = run().model().metadata().groups.clone();
    let group = |kind, members: &[&str], elements: &[&str]| GroupMeta {
        kind,
        members: members.iter().map(|m| m.to_string()).collect(),
        elements: elements.iter().map(|e| e.to_string()).collect(),
    };
    assert_eq!(
        groups,
        [
            group(GroupKind::Transformer, &["rotor", "nut"], &["screw"]),
            group(GroupKind::Lock, &["nut", "carriage"], &["clutch"]),
            group(GroupKind::Lock, &["carriage"], &["brake"]),
        ]
    );
}

#[test]
fn transformers_that_share_a_node_form_one_group() {
    let gear = |id: &str, a: &str, b: &str| json!({"id": id, "kind": "ideal_transformer", "a": a, "b": b, "ratio": 2});
    let spec = json!({
        "schema": 1, "name": "gears",
        "settings": {"timestep": STEP},
        "network": {
            "nodes": [{"id": "a", "domain": "rotational"}, {"id": "b", "domain": "rotational"},
                      {"id": "c", "domain": "rotational"}, {"id": "d", "domain": "rotational"}],
            "elements": [
                {"id": "ja", "kind": "storage", "a": "a", "value": c(1., "kg·m²")},
                {"id": "jc", "kind": "storage", "a": "c", "value": c(1., "kg·m²")},
                gear("g_ab", "a", "b"), gear("g_cd", "c", "d"), gear("g_bc", "b", "c")
            ]
        }
    });
    let model = Model::from_json(&spec.to_string()).expect("the spec is valid");
    assert_eq!(
        model.metadata().groups,
        [GroupMeta {
            kind: GroupKind::Transformer,
            members: ["a", "b", "c", "d"].map(String::from).to_vec(),
            elements: ["g_ab", "g_cd", "g_bc"].map(String::from).to_vec(),
        }]
    );
}

#[test]
fn an_export_reads_back_from_json_unchanged() {
    let run = run();
    let file = run.export(spec()).expect("the spec matches the run");
    assert_eq!(
        (file.format.as_str(), file.version),
        (RECORDING_FILE_FORMAT, RECORDING_FILE_VERSION)
    );
    assert_eq!(file.bodies[0].motions[0].axis, [0., 0., 1.]);
    assert_eq!(file.bodies[1].motions[0].axis, [0.6, 0., 0.8]);
    assert_eq!(
        file.recording,
        run.recording().expect("the recording is readable")
    );
    assert_eq!(&file.metadata, run.model().metadata());
    let text = serde_json::to_string(&file).expect("the file serializes");
    let back = serde_json::from_str::<SystemRecordingFile>(&text).expect("the file reads back");
    assert_eq!(back, file);
}

#[test]
fn another_format_or_version_is_refused_when_writing_and_reading() {
    let file = run().export(spec()).expect("the spec matches the run");
    let valid = serde_json::to_value(&file).expect("the file serializes");
    let mut newer = file.clone();
    newer.version = RECORDING_FILE_VERSION + 1;
    let mut other = file.clone();
    other.format = "other".to_string();
    for broken in [newer, other] {
        serde_json::to_string(&broken).expect_err("only known formats and versions are written");
    }
    for (key, value) in [
        ("version", json!(RECORDING_FILE_VERSION + 1)),
        ("format", json!("other")),
    ] {
        let mut broken = valid.clone();
        broken[key] = value;
        serde_json::from_value::<SystemRecordingFile>(broken)
            .expect_err("only known formats and versions are read");
    }
}

#[test]
fn full_rate_windows_are_written_as_given_and_empty_without() {
    let windows = [[0.125, 0.25], [0.375, 0.5]];
    let file = run_with_windows(&windows)
        .export(spec())
        .expect("the spec matches the run");
    let value = serde_json::to_value(&file).expect("the file serializes");
    assert_eq!(
        value["recording"]["full_rate_windows"],
        json!([[0.125, 0.25], [0.375, 0.5]])
    );
    let file = run().export(spec()).expect("the spec matches the run");
    let value = serde_json::to_value(&file).expect("the file serializes");
    assert_eq!(value["recording"]["full_rate_windows"], json!([]));
}

#[test]
fn the_file_has_the_version_2_fields() {
    let file = run().export(spec()).expect("the spec matches the run");
    let value = serde_json::to_value(&file).expect("the file serializes");
    let keys = value
        .as_object()
        .expect("the file is an object")
        .keys()
        .cloned()
        .sorted()
        .collect::<Vec<_>>();
    assert_eq!(
        keys,
        [
            "bodies",
            "energy",
            "format",
            "metadata",
            "monitors",
            "parts",
            "recording",
            "version",
            "views"
        ]
    );
    assert_eq!(value["format"], "golf-system-recording");
    assert_eq!(
        value["bodies"][1]["motions"][0],
        json!({"variable": "nut.position", "kind": "translate", "axis": [0.6, 0.0, 0.8],
               "scale": 1000.0, "offset": 0.0})
    );
    assert_eq!(
        value["bodies"][0]["motions"][0]["origin_mm"],
        json!([10.0, 0.0, 0.0])
    );
    assert_eq!(
        value["parts"][0],
        json!({"name": "screw", "transfer": "AAEC"})
    );
    assert_eq!(
        value["views"],
        json!({
            "scopes": [
                {"title": "Positions", "variables": ["rotor.position", "nut.position"], "unit": null},
                {"title": "Nut", "variables": [],
                 "series": [{"variable": "nut.position", "label": "nut", "style": "dashed",
                             "colour": "#c0392b"}],
                 "unit": "m", "limits": [{"value": 0.002, "label": "end stop"}]}
            ],
            "measures": [{"label": "Top speed", "monitor": "top_speed", "limit": 100.0, "sense": "max"}],
            "traces": [{"part": "nut", "point_mm": [0.0, 5.0, 0.0]}],
            "exaggeration": [{"label": "Nut travel", "motions": [["nut", 0]], "factor": 10.0,
                              "about": 0.001}]
        })
    );
}

#[test]
fn a_series_is_segments_of_consecutive_intervals() {
    let file = run().export(spec()).expect("the spec matches the run");
    let value = serde_json::to_value(&file).expect("the file serializes");
    assert_eq!(value["recording"]["timestep"], json!(STEP));
    assert_eq!(value["recording"]["end_time"], json!(0.5));
    let series = &value["recording"]["series"][0];
    assert_eq!(
        series
            .as_object()
            .expect("a series is an object")
            .keys()
            .sorted()
            .collect_vec(),
        ["id", "segments", "unit"]
    );
    // 0.5 s at intervals of 0.125 s (128 steps), and the sample at 0.5 s opens a fifth interval.
    // The rotor turns one way from rest, so each interval's minimum is its first step and its
    // maximum its last.
    let segments = series["segments"].as_array().expect("segments is an array");
    assert_eq!(segments.len(), 1);
    assert_eq!(
        segments[0]
            .as_object()
            .expect("a segment is an object")
            .keys()
            .sorted()
            .collect_vec(),
        ["last", "max", "max_step", "min", "min_step", "start"]
    );
    assert_eq!(segments[0]["start"], json!(0));
    assert_eq!(segments[0]["min_step"], json!([0, 0, 0, 0, 0]));
    assert_eq!(segments[0]["max_step"], json!([127, 127, 127, 127, 0]));
    assert_eq!(segments[0]["last"], segments[0]["max"]);
}

#[test]
fn precision_rounds_values_to_significant_figures() {
    let run = run();
    let mut rounded = spec();
    rounded.precision = Some(3);
    let file = run.export(rounded).expect("the spec matches the run");
    let exact = run.recording().expect("the recording is readable");
    let three_figures = |v: f64| {
        format!("{v:.2e}")
            .parse::<f64>()
            .expect("a formatted float")
    };
    let values = file
        .recording
        .series
        .iter()
        .flat_map(|s| &s.segments)
        .flat_map(|s| [&s.last, &s.min, &s.max])
        .chain(file.recording.full_rate.iter().map(|s| &s.values))
        .flatten()
        .copied()
        .collect_vec();
    let expected = exact
        .series
        .iter()
        .flat_map(|s| &s.segments)
        .flat_map(|s| [&s.last, &s.min, &s.max])
        .chain(exact.full_rate.iter().map(|s| &s.values))
        .flatten()
        .map(|&v| three_figures(v))
        .collect_vec();
    assert_eq!(values, expected);
    // Every step time k/1024 s has at most ten decimal places, the run's time resolution.
    assert_eq!(file.recording.full_rate_times, exact.full_rate_times);
    let mut bad = spec();
    bad.precision = Some(18);
    assert_eq!(export_error(bad), ExportError::BadPrecision(18));
}

#[test]
fn a_part_has_inline_or_linked_geometry() {
    let mut linked = spec();
    linked.parts[1] = RecordingPart::linked("nut", "parts/nut.txt");
    let file = run().export(linked).expect("a linked part is valid");
    let value = serde_json::to_value(&file).expect("the file serializes");
    assert_eq!(
        value["parts"][1],
        json!({"name": "nut", "transfer_url": "parts/nut.txt"})
    );
    let mut both = spec();
    both.parts[1].transfer_url = Some("parts/nut.txt".into());
    assert_eq!(export_error(both), ExportError::PartSource("nut".into()));
    let mut empty = spec();
    empty.parts[1] = RecordingPart::inline("nut", "");
    assert_eq!(export_error(empty), ExportError::PartSource("nut".into()));
}

#[test]
fn a_scope_takes_variables_or_series_and_finite_limits() {
    let mut both = spec();
    both.views.scopes[1].variables.push("nut.position".into());
    assert_eq!(export_error(both), ExportError::ScopeSources("Nut".into()));
    let mut unrecorded = spec();
    unrecorded.views.scopes[1].series[0].variable = "nut.across".into();
    assert_eq!(
        export_error(unrecorded),
        ExportError::NotRecorded {
            user: "scope Nut".into(),
            variable: "nut.across".into()
        }
    );
    let mut limit = spec();
    limit.views.scopes[1].limits[0].value = f64::INFINITY;
    assert_eq!(
        export_error(limit),
        ExportError::BadScopeLimit("Nut".into())
    );
}

#[test]
fn a_series_colour_is_any_css_colour_text() {
    [
        "light-dark(#336699, #99bbdd)",
        "var(--series-1)",
        "rgb(0 0 0 / 50%)",
    ]
    .into_iter()
    .for_each(|colour| {
        let mut themed = spec();
        themed.views.scopes[1].series[0].colour = Some(colour.into());
        run().export(themed).expect("a CSS colour is valid");
    });
    ["", "red; background: blue", "red}"]
        .into_iter()
        .for_each(|colour| {
            let mut bad = spec();
            bad.views.scopes[1].series[0].colour = Some(colour.into());
            assert_eq!(
                export_error(bad),
                ExportError::BadColour {
                    scope: "Nut".into(),
                    colour: colour.into()
                }
            );
        });
}

#[test]
fn traces_and_exaggerations_name_bodies_and_their_motions() {
    let mut trace = spec();
    trace.views.traces[0].part = "carriage".into();
    assert_eq!(
        export_error(trace),
        ExportError::TraceBody("carriage".into())
    );
    let mut point = spec();
    point.views.traces[0].point_mm[2] = f64::NAN;
    assert_eq!(export_error(point), ExportError::TracePoint("nut".into()));
    let mut motion = spec();
    motion.views.exaggeration[0].motions.push(("nut".into(), 1));
    assert_eq!(
        export_error(motion),
        ExportError::UnknownMotion {
            label: "Nut travel".into(),
            part: "nut".into(),
            index: 1
        }
    );
    let mut factor = spec();
    factor.views.exaggeration[0].factor = 0.;
    assert_eq!(
        export_error(factor),
        ExportError::BadFactor("Nut travel".into())
    );
    let mut about = spec();
    about.views.exaggeration[0].about = f64::INFINITY;
    assert_eq!(
        export_error(about),
        ExportError::BadAbout("Nut travel".into())
    );
}

#[test]
fn an_empty_spec_exports_the_run_alone() {
    let file = run()
        .export(ExportSpec::default())
        .expect("an empty spec matches any run");
    assert_eq!(
        (file.parts.len(), file.bodies.len(), file.views),
        (0, 0, Views::default())
    );
}

#[test]
fn a_motion_must_read_a_recorded_variable() {
    let mut spec = spec();
    spec.bodies[1].motions[0].variable = "carriage.position".into();
    assert_eq!(
        export_error(spec),
        ExportError::NotRecorded {
            user: "body nut".into(),
            variable: "carriage.position".into()
        }
    );
}

#[test]
fn a_scope_must_read_recorded_variables() {
    let mut spec = spec();
    spec.views.scopes[0].variables.push("rotor.across".into());
    assert_eq!(
        export_error(spec),
        ExportError::NotRecorded {
            user: "scope Positions".into(),
            variable: "rotor.across".into()
        }
    );
}

#[test]
fn a_body_must_name_a_part() {
    let mut spec = spec();
    spec.parts.pop();
    assert_eq!(export_error(spec), ExportError::UnknownPart("nut".into()));
}

#[test]
fn a_parent_must_be_an_earlier_body() {
    let mut spec = spec();
    spec.bodies.reverse();
    assert_eq!(
        export_error(spec),
        ExportError::UnknownParent {
            body: "nut".into(),
            parent: "screw".into()
        }
    );
}

#[test]
fn parts_and_bodies_are_unique() {
    let mut twice = spec();
    twice.parts.push(part("nut"));
    assert_eq!(
        export_error(twice),
        ExportError::DuplicatePart("nut".into())
    );
    let mut two_bodies = spec();
    two_bodies
        .bodies
        .push(body("nut", None, vec![translate("nut.position")]));
    assert_eq!(
        export_error(two_bodies),
        ExportError::DuplicateBody("nut".into())
    );
}

#[test]
fn a_rotation_needs_an_origin_and_a_translation_takes_none() {
    let mut rotation = spec();
    rotation.bodies[0].motions[0].origin_mm = None;
    assert_eq!(
        export_error(rotation),
        ExportError::MissingOrigin {
            body: "screw".into(),
            variable: "rotor.position".into()
        }
    );
    let mut translation = spec();
    translation.bodies[1].motions[0].origin_mm = Some([0.; 3]);
    assert_eq!(
        export_error(translation),
        ExportError::UnusedOrigin {
            body: "nut".into(),
            variable: "nut.position".into()
        }
    );
}

#[test]
fn an_axis_needs_a_length_and_numbers_must_be_finite() {
    let mut axis = spec();
    axis.bodies[1].motions[0].axis = [0.; 3];
    assert_eq!(
        export_error(axis),
        ExportError::BadAxis {
            body: "nut".into(),
            variable: "nut.position".into()
        }
    );
    let mut scale = spec();
    scale.bodies[1].motions[0].scale = f64::NAN;
    assert_eq!(
        export_error(scale),
        ExportError::NotFinite {
            body: "nut".into(),
            variable: "nut.position".into(),
            field: "scale"
        }
    );
}

#[test]
fn a_measure_must_read_a_monitor() {
    let mut spec = spec();
    spec.views.measures[0].monitor = "peak".into();
    assert_eq!(
        export_error(spec),
        ExportError::UnknownMonitor {
            label: "Top speed".into(),
            monitor: "peak".into()
        }
    );
}

#[test]
fn a_monitor_and_event_run_without_a_record_spec_exports_a_positive_interval() {
    let model = Model::from_json(
        &json!({
            "schema": 1, "name": "events only",
            "settings": {"timestep": 0.125},
            "timed_events": [{"id": "note", "time": 0.25, "actions": [{"log": "note"}]}],
            "monitors": [{"id": "elapsed", "kind": "last", "expr": {"ref": "time"}}]
        })
        .to_string(),
    )
    .expect("the spec is valid");
    let mut run = Run::new(Arc::new(model));
    run.advance_steps(3).expect("the steps run");
    let file = run.export(ExportSpec::default()).expect("the run exports");
    assert_eq!(file.recording.interval, 0.125);
    assert!(file.recording.series.is_empty());
    assert!(file.recording.full_rate.is_empty());
    assert_eq!(file.recording.events.len(), 1);
    assert_eq!(file.monitors[0].value, Some(0.375));
}
