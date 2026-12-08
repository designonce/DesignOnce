/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

// Clocks: zero-order hold, sample delays, steps shortened by ticks, and noise streams.
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use golf_simulation_system::Model;
use golf_simulation_system::Run;
use serde_json::Value;
use serde_json::json;

fn run(spec: Value) -> Run {
    let model = Model::from_json(&spec.to_string()).expect("the spec is valid");
    Run::new(Arc::new(model)).expect("the run starts")
}

fn sampled_time() -> Run {
    run(json!({
        "schema": 1, "name": "hold",
        "settings": {"timestep": 1. / 1024.},
        "clocks": [{"id": "ctl", "period": 1. / 256.}],
        "discrete": [{"id": "held", "unit": "s", "initial": {"c": -1, "u": "s"}, "update": {"ref": "time"}, "clock": "ctl"}],
        "delays": [{"id": "late", "unit": "s", "input": {"ref": "time"}, "samples": 2, "clock": "ctl",
                    "initial": {"c": -1, "u": "s"}}]
    }))
}

#[test]
fn a_clocked_value_holds_the_last_tick_and_a_delay_lags_by_its_samples() {
    let mut run = sampled_time();
    run.advance_steps(1).expect("the step runs");
    assert_eq!(run.value("held").expect("held exists"), 0.);
    assert_eq!(run.value("late").expect("late exists"), -1.);
    run.advance_steps(8).expect("the steps run");
    // Ticks at 0, 4/1024 and 8/1024 have fired.
    assert_eq!(run.value("held").expect("held exists"), 8. / 1024.);
    assert_eq!(run.value("late").expect("late exists"), 0.);
    run.advance(0.5 - 9. / 1024., &AtomicBool::new(false))
        .expect("the advance runs");
    assert_eq!(run.time(), 0.5);
    // The tick at 0.5 fires at the start of the next step.
    assert_eq!(run.value("held").expect("held exists"), 127. / 256.);
    assert_eq!(run.value("late").expect("late exists"), 125. / 256.);
}

#[test]
fn clock_ticks_off_the_step_grid_shorten_steps() {
    let mut run = run(json!({
        "schema": 1, "name": "cuts",
        "settings": {"timestep": 1e-3},
        "clocks": [{"id": "ctl", "period": 2.5e-3}],
        "discrete": [{"id": "held", "unit": "s", "initial": {"c": 0, "u": "s"}, "update": {"ref": "time"}, "clock": "ctl"}]
    }));
    let progress = run
        .advance(0.01, &AtomicBool::new(false))
        .expect("the advance runs");
    // Each 2.5 ms period takes steps of 1, 1 and 0.5 ms.
    assert_eq!(progress.steps, 12);
    assert!(!progress.end_cut);
    assert_eq!(run.time(), 0.01);
    assert_eq!(run.value("held").expect("held exists"), 0.0075);
}

fn noisy(extra_stream: bool) -> Run {
    let sampler = |id: &str, stream: &str| {
        json!({"id": id, "unit": "m", "initial": {"c": 0, "u": "m"}, "clock": "ctl",
               "update": {"op": "noise", "stream": stream, "dist": "normal", "args": [{"c": 1, "u": "mm"}]}})
    };
    let mut discrete = vec![sampler("a", "enc.a")];
    if extra_stream {
        discrete.insert(0, sampler("b", "enc.b"));
    }
    run(json!({
        "schema": 1, "name": "noise",
        "settings": {"timestep": 1. / 1024., "seed": 7},
        "clocks": [{"id": "ctl", "period": 1. / 256.}],
        "discrete": discrete
    }))
}

#[test]
fn adding_a_noise_stream_leaves_other_streams_unchanged() {
    let cancel = AtomicBool::new(false);
    let mut alone = noisy(false);
    let mut with_other = noisy(true);
    let mut first = Vec::new();
    for _ in 0..4 {
        alone.advance(0.125, &cancel).expect("the advance runs");
        with_other
            .advance(0.125, &cancel)
            .expect("the advance runs");
        let a = alone.value("a").expect("a exists");
        assert_eq!(
            a.to_bits(),
            with_other.value("a").expect("a exists").to_bits()
        );
        assert_ne!(a, with_other.value("b").expect("b exists"));
        first.push(a);
    }
    assert_ne!(first[0], first[1]);
}

#[test]
fn clock_faults_and_nonfinite_updates_reject_the_entire_tick() {
    for (expr, name) in [
        (
            json!({"op": "gt", "args": [
            {"op": "lookup", "table": "limited", "args": [{"ref": "x"}]}, 0]}),
            "limited",
        ),
        (json!({"op": "div", "args": [1, {"ref": "zero"}]}), "bad"),
    ] {
        let mut run = run(json!({
            "schema": 1, "name": "invalid tick",
            "settings": {"timestep": 0.1},
            "inputs": [{"id": "x", "value": 2}, {"id": "zero", "value": 0}],
            "tables": [{"id": "limited", "x": [0, 1], "y": [0, 1], "extrapolate": "error"}],
            "clocks": [{"id": "ctl", "period": 0.1}],
            "discrete": [
                {"id": "good", "clock": "ctl", "initial": 1, "update": 2},
                {"id": "bad", "clock": "ctl", "initial": 1, "update": expr}
            ]
        }));
        assert!(matches!(
            run.advance_steps(1),
            Err(golf_simulation_system::Error::Failed { variables, .. }) if variables == [name]
        ));
        assert_eq!(run.time(), 0.);
        assert_eq!(run.value("good").expect("good exists"), 1.);
        assert_eq!(run.value("bad").expect("bad exists"), 1.);
    }
}
