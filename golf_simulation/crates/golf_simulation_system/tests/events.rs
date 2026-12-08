/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

// Events: localization, ordering, simultaneous actions, the zero-time loop guard, hysteresis,
// timed and delayed actions, and stop.
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use golf_simulation_system::Error;
use golf_simulation_system::Model;
use golf_simulation_system::Run;
use golf_simulation_system::Status;
use serde_json::Value;
use serde_json::json;

const TOLERANCE: f64 = 1e-9;

fn run(spec: Value) -> Run {
    let model = Model::from_json(&spec.to_string()).expect("the spec is valid");
    Run::new(Arc::new(model)).expect("the run starts")
}

fn event_times(run: &Run, id: &str) -> Vec<f64> {
    run.events()
        .iter()
        .filter(|e| e.id == id)
        .map(|e| e.time)
        .collect()
}

#[test]
fn a_falling_body_is_caught_within_the_event_tolerance() {
    const DROP: f64 = 1.;
    const GRAVITY: f64 = 9.;
    let mut run = run(json!({
        "schema": 1, "name": "drop",
        "settings": {"timestep": 0.01, "method": "rk4", "event_time_tolerance": TOLERANCE},
        "states": [
            {"id": "y", "unit": "m", "initial": {"c": DROP, "u": "m"}, "derivative": {"ref": "v"}},
            {"id": "v", "unit": "m/s", "initial": {"c": 0, "u": "m/s"}, "derivative": {"c": -GRAVITY, "u": "m/s²"}}
        ],
        "events": [{"id": "floor", "guard": {"ref": "y"}, "direction": "falling", "actions": [{"log": "hit"}]}]
    }));
    run.advance(1., &AtomicBool::new(false))
        .expect("the advance runs");
    let exact = (2. * DROP / GRAVITY).sqrt();
    let times = event_times(&run, "floor");
    assert_eq!(times.len(), 1);
    // rk4 is exact for constant acceleration, so the found time is the first one past the
    // crossing within the tolerance, up to the rounding of the bisection's times.
    let late = times[0] - exact;
    assert!((0. ..=TOLERANCE).contains(&late), "{late}");
}

#[test]
fn simultaneous_events_fire_by_priority_then_id_with_values_read_before_any_write() {
    let half = json!({"op": "sub", "args": [{"ref": "time"}, {"c": 0.5, "u": "s"}]});
    let mut run = run(json!({
        "schema": 1, "name": "order",
        "settings": {"timestep": 1. / 1024.},
        "discrete": [{"id": "d", "initial": 0}, {"id": "d2", "initial": 0}],
        "events": [
            {"id": "a", "guard": half, "priority": 1, "actions": [{"set_discrete": "d", "value": 2}]},
            {"id": "c", "guard": half, "actions": [{"set_discrete": "d2", "value": {"op": "add", "args": [{"ref": "d"}, 10]}}]},
            {"id": "b", "guard": half, "actions": [{"set_discrete": "d", "value": 1}]}
        ]
    }));
    run.advance(1., &AtomicBool::new(false))
        .expect("the advance runs");
    let fired = run
        .events()
        .iter()
        .map(|e| e.id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(fired, ["b", "c", "a"]);
    assert!(run.events().iter().all(|e| e.time == run.events()[0].time));
    assert_eq!(run.value("d").expect("d exists"), 2.);
    assert_eq!(run.value("d2").expect("d2 exists"), 10.);
}

#[test]
fn events_that_keep_firing_at_one_time_fail_the_run() {
    let mut run = run(json!({
        "schema": 1, "name": "loop",
        "settings": {"timestep": 1. / 1024., "max_event_iterations": 8},
        "modes": [{"id": "m"}],
        "events": [
            {"id": "e1", "guard": {"op": "sub", "args": [{"ref": "time"}, {"c": 0.25, "u": "s"}]},
             "actions": [{"set_mode": "m", "value": true}]},
            {"id": "e2", "guard": {"op": "sub", "args": [{"ref": "m"}, 0.5]}, "actions": [{"set_mode": "m", "value": false}]},
            {"id": "e3", "guard": {"op": "sub", "args": [0.5, {"ref": "m"}]}, "actions": [{"set_mode": "m", "value": true}]}
        ]
    }));
    let cancel = AtomicBool::new(false);
    let error = run.advance(1., &cancel).expect_err("the events loop");
    let Error::Failed { variables, .. } = &error else {
        panic!("expected a failed run, got {error}");
    };
    assert_eq!(variables, &["e2", "e3"]);
    assert!(matches!(run.status(), Status::Failed { .. }));
    let again = run
        .advance(1., &cancel)
        .expect_err("a failed run stays failed");
    assert_eq!(again.to_string(), error.to_string());
}

#[test]
fn an_event_rearms_only_after_its_guard_leaves_the_hysteresis_band() {
    // The guard rises through 0.5 at 0.5 s, dips to 0.2 (inside the band), falls to -1 (past
    // it) and rises through 0.5 again at 4.75 s.
    const CROSSINGS: [f64; 2] = [0.5, 4.75];
    let line = |t0: f64, from: f64, to: f64| json!({"t0": t0, "t1": t0 + 1., "coeffs": [[from, to - from]]});
    let mut run = run(json!({
        "schema": 1, "name": "band",
        "settings": {"timestep": 1. / 64., "event_time_tolerance": TOLERANCE},
        "trajectories": [{"id": "wave", "outputs": [{"id": "g", "unit": "1"}],
                          "pieces": [line(0., 0., 1.), line(1., 1., 0.2), line(2., 0.2, 1.), line(3., 1., -1.), line(4., -1., 1.)]}],
        "events": [{"id": "up", "guard": {"ref": "g"}, "hysteresis": 0.5, "actions": [{"log": "up"}]}]
    }));
    run.advance(5., &AtomicBool::new(false))
        .expect("the advance runs");
    let times = event_times(&run, "up");
    assert_eq!(times.len(), CROSSINGS.len(), "{times:?}");
    for (time, crossing) in times.iter().zip(CROSSINGS) {
        assert!(
            (0. ..=TOLERANCE).contains(&(time - crossing)),
            "{time} for {crossing}"
        );
    }
}

#[test]
fn timed_and_delayed_actions_fire_at_their_exact_times() {
    let mut run = run(json!({
        "schema": 1, "name": "timed",
        "settings": {"timestep": 1. / 1024.},
        "discrete": [{"id": "captured", "unit": "s", "initial": {"c": 0, "u": "s"}},
                     {"id": "later", "unit": "s", "initial": {"c": 0, "u": "s"}}],
        "timed_events": [{"id": "fail", "time": 0.3, "actions": [
            {"set_discrete": "captured", "value": {"ref": "time"}},
            {"set_discrete": "later", "value": {"ref": "time"}, "after": 0.2}]}]
    }));
    run.advance(1., &AtomicBool::new(false))
        .expect("the advance runs");
    assert_eq!(run.value("captured").expect("captured exists"), 0.3);
    assert_eq!(run.value("later").expect("later exists"), 0.3 + 0.2);
    assert_eq!(event_times(&run, "fail"), [0.3, 0.3 + 0.2]);
    assert_eq!(run.events()[0].actions[1].queued_for, Some(0.3 + 0.2));
}

fn delayed_by_parameter(delay: f64) -> Run {
    run(json!({
        "schema": 1, "name": "delayed",
        "settings": {"timestep": 1. / 1024.},
        "parameters": [{"id": "brake_delay", "unit": "s", "value": delay, "change": "live"}],
        "discrete": [{"id": "applied", "unit": "s", "initial": {"c": -1, "u": "s"}},
                     {"id": "unnamed", "unit": "s", "initial": {"c": -1, "u": "s"}}],
        "timed_events": [{"id": "fail", "time": 0.25, "actions": [
            {"set_discrete": "applied", "value": {"ref": "time"}, "after": {"ref": "brake_delay"}, "name": "brake"},
            {"log": "brake applied", "after": {"ref": "brake_delay"}, "name": "brake"},
            {"set_discrete": "unnamed", "value": {"ref": "time"}, "after": 0.5}]}]
    }))
}

#[test]
fn a_delay_is_evaluated_when_its_event_fires() {
    let mut run = delayed_by_parameter(0.05);
    let cancel = AtomicBool::new(false);
    run.advance(0.125, &cancel).expect("the advance runs");
    run.set_parameter("brake_delay", 0.125)
        .expect("the delay is a live parameter");
    run.advance(0.25, &cancel).expect("the advance runs");
    // Changing the delay after the event fired does not move the queued action.
    run.set_parameter("brake_delay", 1.)
        .expect("the delay is a live parameter");
    run.advance(1., &cancel).expect("the advance runs");
    assert_eq!(run.value("applied").expect("applied exists"), 0.375);
    assert_eq!(run.value("unnamed").expect("unnamed exists"), 0.75);
}

#[test]
fn delayed_actions_are_logged_under_their_names_with_the_event_that_queued_them() {
    let mut run = delayed_by_parameter(0.125);
    run.advance(1., &AtomicBool::new(false))
        .expect("the advance runs");
    let events = run.events();
    let summary = events
        .iter()
        .map(|e| {
            (
                e.time,
                e.id.as_str(),
                e.scheduled_by.as_deref(),
                e.actions.len(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        summary,
        [
            (0.25, "fail", None, 3),
            (0.375, "fail.brake", Some("fail"), 2),
            (0.75, "fail", Some("fail"), 1),
        ]
    );
    let queued = events[0]
        .actions
        .iter()
        .map(|a| (a.queued_for, a.queued_as.as_deref()))
        .collect::<Vec<_>>();
    assert_eq!(
        queued,
        [
            (Some(0.375), Some("fail.brake")),
            (Some(0.375), Some("fail.brake")),
            (Some(0.75), Some("fail")),
        ]
    );
}

#[test]
fn a_negative_delay_fails_the_run_when_its_event_fires() {
    let mut run = delayed_by_parameter(-0.01);
    let error = run
        .advance(1., &AtomicBool::new(false))
        .expect_err("a negative delay cannot be queued");
    let Error::Failed {
        time, variables, ..
    } = error
    else {
        panic!("expected a failed run, got {error:?}");
    };
    assert_eq!(time, 0.25);
    assert_eq!(
        variables,
        ["fail.actions[0].after", "fail.actions[1].after"]
    );
    assert_eq!(run.value("applied").expect("applied exists"), -1.);
}

#[test]
fn a_delay_must_be_a_time() {
    for after in [json!(-1), json!({"c": 1, "u": "m"})] {
        let spec = json!({
            "schema": 1, "name": "bad delay",
            "settings": {"timestep": 0.01},
            "timed_events": [{"id": "fail", "time": 0.25, "actions": [{"log": "late", "after": after}]}]
        });
        Model::from_json(&spec.to_string()).expect_err("a delay is a non-negative time");
    }
}

#[test]
fn a_stop_action_ends_the_run_at_its_time() {
    let mut run = run(json!({
        "schema": 1, "name": "stop",
        "settings": {"timestep": 1. / 1024.},
        "timed_events": [{"id": "end", "time": 0.25, "actions": [{"stop": "done"}]}]
    }));
    let cancel = AtomicBool::new(false);
    let progress = run.advance(1., &cancel).expect("the advance runs");
    assert_eq!(progress.stopped.as_deref(), Some("done"));
    assert!(!progress.complete);
    assert_eq!(run.time(), 0.25);
    let error = run
        .advance(1., &cancel)
        .expect_err("a stopped run does not advance");
    assert!(matches!(error, Error::Stopped { .. }));
}

#[test]
fn timed_stop_observes_the_values_set_by_its_actions() {
    let model = Model::from_json(
        &json!({
            "schema": 1, "name": "final value",
            "settings": {"timestep": 0.125},
            "inputs": [{"id": "x", "value": 0}],
            "signals": [{"id": "twice", "expr": {"op": "mul", "args": [2, {"ref": "x"}]}}],
            "timed_events": [{"id": "end", "time": 0.25, "actions": [
                {"set_input": "x", "value": 8}, {"stop": "done"}]}],
            "monitors": [{"id": "last", "kind": "last", "expr": {"ref": "twice"}}],
            "record": {"vars": ["twice"], "interval": 0.125, "full_rate": ["twice"]}
        })
        .to_string(),
    )
    .expect("the spec is valid");
    let model = Arc::new(model);
    let mut run = Run::new(model.clone()).expect("the run starts");
    let progress = run.advance_steps(4).expect("the run stops");
    assert_eq!(progress.stopped.as_deref(), Some("done"));
    assert_eq!(run.value("twice").expect("twice exists"), 16.);
    let rec = run.recording().expect("the recording is built");
    assert_eq!(rec.full_rate_times, [0., 0.125, 0.25]);
    assert_eq!(rec.full_rate[0].values, [0., 0., 16.]);
    assert_eq!(
        rec.series[0]
            .intervals(rec.interval, rec.timestep)
            .last()
            .expect("the final interval exists")
            .last,
        16.
    );
    assert_eq!(run.monitors()[0].value, Some(16.));
    assert_eq!(rec.events.len(), 1);
    let mut restored = Run::new(model).expect("the run starts");
    restored
        .restore(&run.checkpoint().expect("the checkpoint is taken"))
        .expect("the checkpoint restores");
    assert_eq!(restored.value("twice").expect("twice exists"), 16.);
    assert_eq!(restored.recording().expect("the recording is built"), rec);
}

#[test]
fn invalid_action_expressions_reject_all_writes_in_the_batch() {
    for (expr, name) in [
        (
            json!({"op": "div", "args": [{"ref": "x"}, {"ref": "x"}]}),
            "end.actions[1].value",
        ),
        (
            json!({"op": "gt", "args": [
            {"op": "lookup", "table": "limited", "args": [{"ref": "outside"}]}, 0]}),
            "limited",
        ),
    ] {
        let mut run = run(json!({
            "schema": 1, "name": "invalid action",
            "settings": {"timestep": 0.125},
            "inputs": [{"id": "x", "value": 0}, {"id": "out", "value": 17},
                {"id": "outside", "value": 2}],
            "tables": [{"id": "limited", "x": [0, 1], "y": [0, 1], "extrapolate": "error"}],
            "timed_events": [{"id": "end", "time": 0.125, "actions": [
                {"set_input": "out", "value": 8}, {"set_input": "out", "value": expr}, {"stop": "done"}]}],
            "record": {"vars": ["out"], "full_rate": ["out"], "interval": 0.125}
        }));
        let error = run
            .advance_steps(2)
            .expect_err("the action batch is invalid");
        assert!(matches!(error, Error::Failed { variables, .. } if variables == [name]));
        assert_eq!(run.value("out").expect("out exists"), 17.);
        assert!(run.events().is_empty());
        let rec = run.recording().expect("the recording is built");
        assert!(!rec.complete);
        assert_eq!(rec.full_rate[0].values, [17., 17.]);
        assert_eq!(rec.series[0].segments[0].last, [17., 17.]);
    }
}

#[test]
fn a_finite_stop_action_cannot_record_a_nonfinite_derived_signal() {
    let mut run = run(json!({
        "schema": 1, "name": "invalid settled signal",
        "settings": {"timestep": 0.125},
        "inputs": [{"id": "x", "value": 1}],
        "signals": [{"id": "ratio", "expr": {"op": "div", "args": [{"ref": "x"}, {"ref": "x"}]}}],
        "timed_events": [{"id": "end", "time": 0.125, "actions": [
            {"set_input": "x", "value": 0}, {"stop": "done"}]}],
        "record": {"vars": ["ratio"], "full_rate": ["ratio"], "interval": 0.125}
    }));
    assert!(matches!(
        run.advance_steps(2), Err(Error::Failed { variables, .. }) if variables == ["ratio"]
    ));
    let rec = run.recording().expect("the recording is built");
    assert!(!rec.complete);
    assert_eq!(rec.full_rate[0].values, [1., 1.]);
    assert_eq!(rec.series[0].segments[0].last, [1., 1.]);
}

#[test]
fn queued_actions_evaluate_only_their_own_value_when_due() {
    let mut run = run(json!({
        "schema": 1, "name": "queued action",
        "settings": {"timestep": 0.125},
        "inputs": [{"id": "x", "value": 0}, {"id": "out", "value": 4}],
        "tables": [{"id": "limited", "x": [0, 1], "y": [0, 10], "extrapolate": "error"}],
        "timed_events": [
            {"id": "schedule", "time": 0, "actions": [
                {"set_input": "out", "value": {"op": "lookup", "table": "limited", "args": [{"ref": "x"}]}},
                {"log": "later", "name": "note", "after": 0.25},
                {"set_input": "out", "name": "write", "value": {"ref": "x"},
                    "after": {"op": "mul", "args": [
                        {"op": "add", "args": [1, {"op": "lookup", "table": "limited", "args": [{"ref": "x"}]}]},
                        {"c": 0.25, "u": "s"}]}}
            ]},
            {"id": "change", "time": 0.125, "actions": [{"set_input": "x", "value": 2}]}
        ]
    }));
    run.advance_steps(3)
        .expect("only the selected queued actions are evaluated");
    assert_eq!(run.value("out").expect("out exists"), 2.);
    assert_eq!(
        run.events()
            .iter()
            .map(|e| e.id.as_str())
            .collect::<Vec<_>>(),
        ["schedule", "change", "schedule.note", "schedule.write"]
    );
}

#[test]
fn queued_assignment_faults_are_checked_when_the_assignment_fires() {
    for (initial, at_due) in [(2, 1), (1, 2)] {
        let mut run = run(json!({
            "schema": 1, "name": "delayed value",
            "settings": {"timestep": 0.125},
            "inputs": [{"id": "x", "value": initial}, {"id": "out", "value": 4}],
            "tables": [{"id": "limited", "x": [0, 1], "y": [0, 10], "extrapolate": "error"}],
            "timed_events": [
                {"id": "queue", "time": 0, "actions": [
                    {"set_input": "out", "value": 5, "after": 0.25, "name": "first"},
                    {"set_input": "out", "name": "lookup", "after": 0.25,
                        "value": {"op": "lookup", "table": "limited", "args": [{"ref": "x"}]}}
                ]},
                {"id": "change", "time": 0.125, "actions": [{"set_input": "x", "value": at_due}]}
            ]
        }));
        run.advance_steps(2)
            .expect("queuing does not evaluate the value");
        assert_eq!(run.value("out").expect("out exists"), 4.);
        if at_due == 1 {
            run.advance_steps(1).expect("the lookup is valid at firing");
            assert_eq!(run.value("out").expect("out exists"), 10.);
        } else {
            assert!(matches!(
                run.advance_steps(1), Err(Error::Failed { variables, .. }) if variables == ["limited"]
            ));
            assert_eq!(run.value("out").expect("out exists"), 4.);
            assert_eq!(run.events().len(), 2);
        }
    }
}
