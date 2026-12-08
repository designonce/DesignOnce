/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

// Monitors and recording: extrema with times, time-weighted means and integrals, windows,
// crossings, and decimated intervals that keep extrema.
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use golf_simulation_system::Model;
use golf_simulation_system::MonitorResult;
use golf_simulation_system::Run;
use itertools::Itertools;
use serde_json::Value;
use serde_json::json;

const STEP: f64 = 1. / 1024.;

fn run(monitors: Value, record: Value) -> Run {
    let spec = json!({
        "schema": 1, "name": "monitors",
        "settings": {"timestep": STEP},
        "signals": [
            {"id": "triangle", "expr": {"op": "sub", "args": [1, {"op": "mul", "args": [{"c": 4, "u": "1/s"},
                {"op": "abs", "args": [{"op": "sub", "args": [{"ref": "time"}, {"c": 0.25, "u": "s"}]}]}]}]}},
            {"id": "wave", "unit": "s", "expr": {"op": "mul", "args": [{"ref": "time"},
                {"op": "sin", "args": [{"op": "mul", "args": [{"c": 19, "u": "1/s"}, {"ref": "time"}]}]}]}},
            {"id": "spin", "unit": "rad/s", "expr": {"op": "neg", "args": [{"c": 3, "u": "rad/s"}]}}
        ],
        "monitors": monitors,
        "record": record
    });
    let model = Model::from_json(&spec.to_string()).expect("the spec is valid");
    Run::new(Arc::new(model)).expect("the run starts")
}

fn monitor(run: &Run, id: &str) -> MonitorResult {
    run.monitors()
        .into_iter()
        .find(|m| m.id == id)
        .expect("the monitor exists")
}

#[test]
fn a_maximum_keeps_its_value_and_time() {
    let mut run = run(
        json!([{"id": "peak", "kind": "max", "expr": {"ref": "triangle"}}]),
        Value::Null,
    );
    run.advance(1., &AtomicBool::new(false))
        .expect("the advance runs");
    let peak = monitor(&run, "peak");
    assert_eq!((peak.value, peak.time), (Some(1.), Some(0.25)));
    assert!(peak.complete);
}

#[test]
fn a_window_mean_divides_by_elapsed_time_until_the_window_is_full() {
    // Step-end samples k/1024 s weighted by the step: before the window fills, the mean of
    // k = 1..64 over 64 steps; at t = 1, the mean of k = 897..1024 over the 0.125 s window.
    const PARTIAL: f64 = 2080. / 1_048_576. / 0.0625;
    const FULL: f64 = 122_944. / 1_048_576. / 0.125;
    let mut run = run(
        json!([{"id": "busy", "kind": "window_mean_max", "window": 0.125, "expr": {"ref": "time"}}]),
        Value::Null,
    );
    let cancel = AtomicBool::new(false);
    run.advance(0.0625, &cancel).expect("the advance runs");
    assert_eq!(monitor(&run, "busy").value, Some(PARTIAL));
    run.advance(1. - 0.0625, &cancel).expect("the advance runs");
    let busy = monitor(&run, "busy");
    assert_eq!((busy.value, busy.time), (Some(FULL), Some(1.)));
}

#[test]
fn integrals_means_and_true_times_are_weighted_by_step_length() {
    const COUNTED: f64 = 769. / 1024.;
    let mut run = run(
        json!([
            {"id": "area", "kind": "integral", "expr": {"c": 2, "u": "N"}, "unit": "N·s"},
            {"id": "late", "kind": "mean", "expr": {"c": 3, "u": "m"}, "unit": "mm",
             "when": {"op": "gt", "args": [{"ref": "time"}, {"c": 0.5, "u": "s"}]}},
            {"id": "on", "kind": "count_true_time", "expr": {"op": "ge", "args": [{"ref": "time"}, {"c": 0.25, "u": "s"}]}},
            {"id": "first", "kind": "first_true_time", "unit": "ms",
             "expr": {"op": "ge", "args": [{"ref": "time"}, {"c": 0.25, "u": "s"}]}}
        ]),
        Value::Null,
    );
    run.advance(1., &AtomicBool::new(false))
        .expect("the advance runs");
    assert_eq!(monitor(&run, "area").value, Some(2.));
    assert_eq!(monitor(&run, "late").value, Some(3000.));
    assert_eq!(monitor(&run, "on").value, Some(COUNTED));
    assert_eq!(monitor(&run, "first").value, Some(250.));
}

#[test]
fn crossings_are_interpolated_within_the_step() {
    // Linear interpolation of a linear signal gives its zero up to the rounding of the times.
    const CROSSING_ROUNDING: f64 = 1e-15;
    let mut run = run(
        json!([{"id": "zero", "kind": "crossings", "direction": "rising",
                "expr": {"op": "sub", "args": [{"ref": "time"}, {"c": 0.3, "u": "s"}]}}]),
        Value::Null,
    );
    run.advance(1., &AtomicBool::new(false))
        .expect("the advance runs");
    let times = monitor(&run, "zero").times;
    assert_eq!(times.len(), 1);
    assert!((times[0] - 0.3).abs() <= CROSSING_ROUNDING, "{}", times[0]);
}

#[test]
fn decimated_intervals_keep_the_extrema_of_every_step() {
    let mut run = run(
        json!([{"id": "high", "kind": "max", "expr": {"ref": "wave"}},
               {"id": "low", "kind": "min", "expr": {"ref": "wave"}}]),
        json!({"vars": ["wave"], "interval": 0.125, "full_rate": ["triangle"]}),
    );
    let progress = run
        .advance(1., &AtomicBool::new(false))
        .expect("the advance runs");
    let recording = run.recording().expect("the recording is built");
    assert_eq!(recording.timestep, STEP);
    let intervals = recording.series[0]
        .intervals(recording.interval, recording.timestep)
        .collect::<Vec<_>>();
    // Eight intervals of 128 steps, and the sample at 1 s opens a ninth.
    assert_eq!(intervals.len(), 9);
    let high = intervals
        .iter()
        .max_by(|a, b| a.max.total_cmp(&b.max))
        .expect("intervals exist");
    let low = intervals
        .iter()
        .min_by(|a, b| a.min.total_cmp(&b.min))
        .expect("intervals exist");
    let (high_monitor, low_monitor) = (monitor(&run, "high"), monitor(&run, "low"));
    assert_eq!(
        (Some(high.max), Some(high.max_time)),
        (high_monitor.value, high_monitor.time)
    );
    assert_eq!(
        (Some(low.min), Some(low.min_time)),
        (low_monitor.value, low_monitor.time)
    );
    assert_eq!(recording.full_rate_times.len() as u64, progress.steps + 1);
    assert_eq!(
        recording.full_rate[0].values.len() as u64,
        progress.steps + 1
    );
    assert!(recording.complete);
}

#[test]
fn intervals_without_a_sample_start_a_new_segment() {
    // At two intervals per step, only the even intervals have a sample.
    let mut run = run(json!([]), json!({"vars": ["spin"], "interval": STEP / 2.}));
    run.advance(3. * STEP, &AtomicBool::new(false))
        .expect("the advance runs");
    let recording = run.recording().expect("the recording is built");
    let series = &recording.series[0];
    assert_eq!(
        series.segments.iter().map(|s| s.start).collect_vec(),
        [0, 2, 4, 6]
    );
    assert!(
        series
            .segments
            .iter()
            .all(|s| s.last == [-3.] && s.min_step == [0] && s.max_step == [0])
    );
    assert_eq!(
        series
            .intervals(recording.interval, recording.timestep)
            .map(|i| i.max_time)
            .collect_vec(),
        [0., STEP, 2. * STEP, 3. * STEP]
    );
}

#[test]
fn a_state_change_before_the_first_step_restarts_the_monitors() {
    let model = Model::from_json(
        &json!({
            "schema": 1, "name": "input",
            "settings": {"timestep": STEP},
            "inputs": [{"id": "u", "unit": "m", "value": 0}],
            "monitors": [{"id": "low", "kind": "min", "expr": {"ref": "u"}},
                         {"id": "mean", "kind": "mean", "expr": {"ref": "u"}}]
        })
        .to_string(),
    )
    .expect("the spec is valid");
    let mut run = Run::new(Arc::new(model)).expect("the run starts");
    run.set_input("u", 2.).expect("u is an input");
    run.advance(0.5, &AtomicBool::new(false))
        .expect("the advance runs");
    run.set_input("u", 3.).expect("u is an input");
    let low = monitor(&run, "low");
    assert_eq!((low.value, low.time), (Some(2.), Some(0.)));
    assert_eq!(monitor(&run, "mean").value, Some(2.));
}

#[test]
fn full_rate_windows_keep_only_the_steps_inside_them() {
    let mut run = run(
        json!([]),
        json!({"full_rate": ["triangle"], "windows": [[0.25, 0.5], [0.75, 0.75]]}),
    );
    run.advance(1., &AtomicBool::new(false))
        .expect("the advance runs");
    let recording = run.recording().expect("the recording is built");
    let expected = (256..=512)
        .chain([768])
        .map(|k| f64::from(k) * STEP)
        .collect_vec();
    assert_eq!(recording.full_rate_times, expected);
    assert_eq!(recording.full_rate[0].values.len(), expected.len());
}

#[test]
fn a_full_rate_window_must_not_end_before_it_starts() {
    let spec = json!({
        "schema": 1, "name": "window",
        "record": {"full_rate": ["time"], "windows": [[0.5, 0.25]]}
    });
    let error = Model::from_json(&spec.to_string()).expect_err("the window is reversed");
    assert_eq!(
        error.to_string(),
        "record.windows (no source): a full-rate window needs finite times with 0 ≤ start ≤ end"
    );
}

#[test]
fn a_variable_recorded_twice_has_one_series() {
    let mut run = run(
        json!([]),
        json!({"vars": ["wave", "triangle", "wave"], "interval": 0.5,
               "full_rate": ["triangle", "triangle"]}),
    );
    run.advance(1., &AtomicBool::new(false))
        .expect("the advance runs");
    let recording = run.recording().expect("the recording is built");
    let ids = |ids: Vec<&str>| ids.into_iter().map(String::from).collect_vec();
    assert_eq!(
        recording.series.iter().map(|s| s.id.clone()).collect_vec(),
        ids(vec!["wave", "triangle"])
    );
    assert_eq!(
        recording
            .full_rate
            .iter()
            .map(|s| s.id.clone())
            .collect_vec(),
        ids(vec!["triangle"])
    );
}

#[test]
fn a_monitor_of_one_variable_reports_in_its_unit() {
    let run = run(
        json!([{"id": "top", "kind": "max", "expr": {"ref": "spin"}},
               {"id": "size", "kind": "max", "expr": {"op": "abs", "args": [{"ref": "spin"}]}},
               {"id": "turned", "kind": "integral", "expr": {"ref": "spin"}},
               {"id": "twice", "kind": "max", "expr": {"op": "mul", "args": [2, {"ref": "spin"}]}}]),
        Value::Null,
    );
    let units = ["top", "size", "turned", "twice"].map(|id| {
        let m = monitor(&run, id);
        (m.unit, m.value)
    });
    assert_eq!(
        units,
        [
            ("rad/s".to_string(), Some(-3.)),
            ("rad/s".to_string(), Some(3.)),
            ("1".to_string(), Some(0.)),
            ("s^-1".to_string(), Some(-6.)),
        ]
    );
}

#[test]
fn a_table_lookup_in_a_monitor_reports_its_fault() {
    let model = Model::from_json(&json!({
        "schema": 1, "name": "lookup",
        "settings": {"timestep": 0.125},
        "tables": [{"id": "limited", "x": [0, 1], "y": [0, 1], "extrapolate": "error"}],
        "states": [{"id": "x", "initial": 0, "derivative": {"c": 8, "u": "s^-1"}}],
        "monitors": [{"id": "peak", "kind": "max", "expr": {"op": "lookup", "table": "limited", "args": [{"ref": "x"}]}}]
    }).to_string()).expect("the spec is valid");
    let mut run = Run::new(Arc::new(model)).expect("the run starts");
    run.advance_steps(1)
        .expect("the first sample is in the table");
    let error = run
        .advance_steps(1)
        .expect_err("the lookup is out of range");
    assert!(
        matches!(error, golf_simulation_system::Error::Failed { variables, .. } if variables == ["limited"])
    );
    assert_eq!(monitor(&run, "peak").value, Some(1.));
    assert!(!monitor(&run, "peak").complete);
}
