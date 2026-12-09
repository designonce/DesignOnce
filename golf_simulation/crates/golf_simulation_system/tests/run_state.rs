/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

// Run state: checkpoints, chunked advance, reset, failure, cancellation and parameter changes.
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use golf_simulation_system::Checkpoint;
use golf_simulation_system::CheckpointMismatch;
use golf_simulation_system::Error;
use golf_simulation_system::Model;
use golf_simulation_system::ParameterChange;
use golf_simulation_system::Run;
use golf_simulation_system::Status;
use serde_json::Value;
use serde_json::json;

fn servo_spec(name: &str) -> Value {
    json!({
        "schema": 1, "name": name,
        "settings": {"timestep": 1e-3, "seed": 3},
        "parameters": [
            {"id": "k", "unit": "N/m", "value": 40, "change": "live"},
            {"id": "kp", "unit": "N/m", "value": 500, "change": "reinitialize"},
            {"id": "mass", "unit": "kg", "value": 2, "change": "rebuild"}
        ],
        "inputs": [{"id": "target", "unit": "mm", "value": 100}],
        "signals": [
            {"id": "err", "unit": "m", "expr": {"op": "sub", "args": [{"ref": "target"}, {"ref": "enc"}]}},
            {"id": "force", "unit": "N", "expr": {"op": "add", "args": [
                {"op": "mul", "args": [{"ref": "kp"}, {"ref": "err"}]},
                {"op": "mul", "args": [{"c": 20, "u": "N/m/s"}, {"ref": "ie"}]}]}}
        ],
        "states": [{"id": "ie", "unit": "m·s", "initial": {"c": 0, "u": "m·s"}, "derivative": {"ref": "err"},
                    "min": {"c": -1, "u": "m·s"}, "max": {"c": 1, "u": "m·s"}}],
        "clocks": [{"id": "ctl", "period": 2.5e-3}],
        "discrete": [{"id": "enc", "unit": "m", "initial": {"c": 0, "u": "m"}, "clock": "ctl",
                      "update": {"op": "add", "args": [{"ref": "body.position"},
                          {"op": "noise", "stream": "enc", "args": [{"c": 0.01, "u": "mm"}]}]}}],
        "delays": [{"id": "cmd", "unit": "N", "input": {"ref": "force"}, "samples": 2, "clock": "ctl",
                    "initial": {"c": 0, "u": "N"}}],
        "modes": [{"id": "high"}],
        "events": [
            {"id": "over", "guard": {"op": "sub", "args": [{"ref": "body.position"}, {"c": 80, "u": "mm"}]},
             "hysteresis": 0.001, "actions": [{"set_mode": "high", "value": true}]},
            {"id": "under", "guard": {"op": "sub", "args": [{"ref": "body.position"}, {"c": 80, "u": "mm"}]},
             "direction": "falling", "hysteresis": 0.001, "actions": [{"set_mode": "high", "value": false}]}
        ],
        "network": {
            "nodes": [{"id": "ground", "domain": "translational", "reference": true},
                      {"id": "body", "domain": "translational"}],
            "elements": [
                {"id": "m", "kind": "storage", "a": "body", "value": {"ref": "mass"}},
                {"id": "spring", "kind": "spring_damper", "a": "body", "b": "ground",
                 "stiffness": {"ref": "k"}, "damping": {"c": 0.5, "u": "N·s/m"}},
                {"id": "drive", "kind": "source", "a": "ground", "b": "body", "value": {"ref": "cmd"}}
            ]
        },
        "monitors": [
            {"id": "peak", "kind": "max", "expr": {"ref": "body.position"}},
            {"id": "busy", "kind": "window_mean_max", "window": 0.05, "expr": {"ref": "force"}},
            {"id": "work", "kind": "integral", "expr": {"ref": "drive.power"}},
            {"id": "zero", "kind": "crossings", "direction": "either", "expr": {"ref": "err"}}
        ],
        "record": {"vars": ["body.position"], "interval": 0.01}
    })
}

fn servo() -> Run {
    let model = Model::from_json(&servo_spec("servo").to_string()).expect("the spec is valid");
    Run::new(Arc::new(model))
}

fn state(run: &Run) -> Checkpoint {
    run.checkpoint().expect("the checkpoint is taken")
}

#[test]
fn chunked_advance_equals_one_advance_bit_for_bit() {
    let cancel = AtomicBool::new(false);
    let mut whole = servo();
    whole.advance(1., &cancel).expect("the advance runs");
    let mut chunked = servo();
    for chunk in [0.25, 0.4, 0.001, 0.349] {
        let progress = chunked.advance(chunk, &cancel).expect("the advance runs");
        assert!(!progress.end_cut);
    }
    assert!(whole.events().len() > 1, "the fixture fires events");
    assert_eq!(state(&chunked), state(&whole));
    assert_eq!(chunked.monitors(), whole.monitors());
    assert_eq!(chunked.events(), whole.events());
}

#[test]
fn continuing_from_a_checkpoint_reproduces_the_run_bit_for_bit() {
    let cancel = AtomicBool::new(false);
    let mut whole = servo();
    whole.advance(1., &cancel).expect("the advance runs");
    let mut first = servo();
    first.advance(0.4, &cancel).expect("the advance runs");
    let text = state(&first).to_json().expect("the checkpoint serializes");
    let mut resumed = servo();
    resumed
        .restore(&Checkpoint::from_json(&text).expect("the checkpoint parses"))
        .expect("it restores");
    resumed.advance(0.6, &cancel).expect("the advance runs");
    assert_eq!(state(&resumed), state(&whole));
    assert_eq!(resumed.monitors(), whole.monitors());
}

#[test]
fn a_checkpoint_of_another_model_is_rejected() {
    let other = Model::from_json(&servo_spec("other").to_string()).expect("the spec is valid");
    let other = Run::new(Arc::new(other));
    let error = servo()
        .restore(&state(&other))
        .expect_err("the models differ");
    assert!(matches!(
        error,
        Error::Checkpoint {
            what: CheckpointMismatch::ModelDigest,
            ..
        }
    ));
}

#[test]
fn reset_returns_modes_discrete_values_and_monitors_to_their_start() {
    let mut run = servo();
    run.advance(0.5, &AtomicBool::new(false))
        .expect("the advance runs");
    assert_eq!(run.value("high").expect("high exists"), 1.);
    run.reset();
    assert_eq!(state(&run), state(&servo()));
    assert_eq!(run.monitors(), servo().monitors());
    assert_eq!(run.events(), []);
    assert_eq!(
        run.recording().expect("recording"),
        servo().recording().expect("recording")
    );
}

#[test]
fn a_cancelled_advance_takes_no_step_and_marks_results_incomplete() {
    let mut run = servo();
    let progress = run
        .advance(1., &AtomicBool::new(true))
        .expect("the advance returns");
    assert!(progress.cancelled);
    assert_eq!(progress.steps, 0);
    assert!(run.monitors().iter().all(|m| !m.complete));
}

#[test]
fn a_non_finite_value_rejects_the_step_and_fails_the_run() {
    const STEP: f64 = 1. / 1024.;
    let model = Model::from_json(
        &json!({
            "schema": 1, "name": "log",
            "settings": {"timestep": STEP},
            "states": [{"id": "x", "initial": 0.5, "derivative": {"c": -1, "u": "1/s"}}],
            "signals": [{"id": "s", "expr": {"op": "ln", "args": [{"ref": "x"}]}}],
            "monitors": [{"id": "low", "kind": "min", "expr": {"ref": "s"}}]
        })
        .to_string(),
    )
    .expect("the spec is valid");
    let mut run = Run::new(Arc::new(model));
    let error = run
        .advance(1., &AtomicBool::new(false))
        .expect_err("ln(0) is not finite");
    // x reaches 0 at 0.5 s, so the step ending there is rejected.
    assert_eq!(run.time(), 511. * STEP);
    assert_eq!(run.value("x").expect("x exists"), 0.5 - 511. * STEP);
    let Error::Failed { variables, .. } = error else {
        panic!("expected a failed run");
    };
    assert_eq!(variables, ["s"]);
    assert!(matches!(run.status(), Status::Failed { .. }));
    assert!(run.monitors().iter().all(|m| !m.complete));
}

#[test]
fn parameter_changes_follow_their_change_class() {
    let cancel = AtomicBool::new(false);
    let mut run = servo();
    run.advance(0.1, &cancel).expect("the advance runs");
    assert_eq!(
        run.set_parameter("k", 80.).expect("k is live"),
        ParameterChange::Live
    );
    assert_eq!(run.value("k").expect("k exists"), 80.);
    let mut unchanged = servo();
    unchanged.advance(0.1, &cancel).expect("the advance runs");
    assert_eq!(unchanged.time(), run.time());
    run.advance(0.1, &cancel).expect("the advance runs");
    unchanged.advance(0.1, &cancel).expect("the advance runs");
    let position = |run: &Run| run.value("body.position").expect("the node exists");
    assert_ne!(position(&run), position(&unchanged));

    assert_eq!(
        run.set_parameter("kp", 600.).expect("kp reinitializes"),
        ParameterChange::Reinitialized
    );
    assert_eq!(run.time(), 0.);
    assert_eq!(run.value("kp").expect("kp exists"), 600.);
    assert!(matches!(
        run.set_parameter("mass", 3.),
        Err(Error::NeedsRebuild { .. })
    ));
    assert!(matches!(
        run.set_parameter("target", 3.),
        Err(Error::WrongKind { .. })
    ));
}

const GRID: f64 = 1e-3;

/// A decay whose Euler steps depend on their lengths, a guard event at an off-grid time, and a
/// timed event at an off-grid time.
fn off_grid_events() -> Run {
    let model = Model::from_json(
        &json!({
            "schema": 1, "name": "off grid",
            "settings": {"timestep": GRID},
            "inputs": [{"id": "rate", "unit": "1/s", "value": 3}],
            "states": [
                {"id": "x", "unit": "m", "initial": {"c": 1, "u": "m"},
                 "derivative": {"op": "neg", "args": [{"op": "mul", "args": [{"ref": "rate"}, {"ref": "x"}]}]}},
                {"id": "clock", "unit": "s", "initial": {"c": 0, "u": "s"}, "derivative": 1}
            ],
            "modes": [{"id": "tripped"}],
            "events": [{"id": "trip", "guard": {"op": "sub", "args": [{"ref": "clock"}, {"c": 0.33371, "u": "s"}]},
                        "direction": "rising", "actions": [{"set_mode": "tripped", "value": true}]}],
            "timed_events": [{"id": "slow", "time": 0.61234, "actions": [{"set_input": "rate", "value": {"c": 1, "u": "1/s"}}]}]
        })
        .to_string(),
    )
    .expect("the spec is valid");
    Run::new(Arc::new(model))
}

#[test]
fn after_off_grid_events_the_steps_return_to_the_timestep_grid() {
    let cancel = AtomicBool::new(false);
    let mut whole = off_grid_events();
    whole.advance(1., &cancel).expect("the advance runs");
    assert_eq!(whole.events().len(), 2, "both events fire");
    let mut chunked = off_grid_events();
    for k in 1..=10u32 {
        let progress = chunked.advance(0.1, &cancel).expect("the advance runs");
        assert!(!progress.end_cut, "chunk {k}");
        assert_eq!(chunked.time(), f64::from(100 * k) * GRID, "chunk {k}");
    }
    assert_eq!(state(&chunked), state(&whole));
    assert_eq!(chunked.events(), whole.events());
    // Each event splits one grid step in two.
    assert_eq!(whole.steps(), 1002);
}

#[test]
fn chunks_of_steps_and_checkpoints_through_off_grid_events_are_bit_identical() {
    let cancel = AtomicBool::new(false);
    let mut whole = off_grid_events();
    whole.advance_steps(1002).expect("the steps run");
    let mut chunked = off_grid_events();
    for steps in [333, 1, 300, 368] {
        chunked.advance_steps(steps).expect("the steps run");
    }
    assert_eq!(state(&chunked), state(&whole));
    assert_eq!(whole.time(), 1.);

    let mut first = off_grid_events();
    first.advance(0.5, &cancel).expect("the advance runs");
    let mut resumed = off_grid_events();
    resumed
        .restore(
            &Checkpoint::from_json(&state(&first).to_json().expect("serializes")).expect("parses"),
        )
        .expect("it restores");
    resumed.advance(0.5, &cancel).expect("the advance runs");
    assert_eq!(state(&resumed), state(&whole));
    assert_eq!(resumed.events(), whole.events());
}

#[test]
fn restoring_a_checkpoint_discards_the_abandoned_recording_and_events() {
    let spec = json!({
        "schema": 1, "name": "branch",
        "settings": {"timestep": 0.125},
        "inputs": [{"id": "u", "value": 2}],
        "timed_events": [{"id": "note", "time": 0.25, "actions": [{"log": "note"}]}],
        "monitors": [{"id": "peak", "kind": "max", "expr": {"ref": "u"}}],
        "record": {"vars": ["u"], "interval": 0.5, "full_rate": ["u"]}
    });
    let model = Arc::new(Model::from_json(&spec.to_string()).expect("the spec is valid"));
    let mut run = Run::new(model.clone());
    run.advance_steps(1).expect("the step runs");
    let cp = state(&run);
    let text = cp.to_json().expect("the checkpoint serializes");
    run.set_input("u", 100.).expect("u exists");
    run.advance_steps(3).expect("the abandoned steps run");
    assert_eq!(run.events().len(), 1);
    run.restore(&cp).expect("the checkpoint restores");
    assert_eq!(state(&run), cp);
    let mut fresh = Run::new(model);
    fresh
        .restore(&Checkpoint::from_json(&text).expect("the checkpoint parses"))
        .expect("the checkpoint restores in a fresh run");
    run.set_input("u", 3.).expect("u exists");
    fresh.set_input("u", 3.).expect("u exists");
    run.advance_steps(2).expect("the branch runs");
    fresh.advance_steps(2).expect("the branch runs");
    let rec = run.recording().expect("the recording is built");
    assert_eq!(rec, fresh.recording().expect("the recording is built"));
    assert_eq!(rec.full_rate_times, [0., 0.125, 0.25, 0.375]);
    assert_eq!(rec.full_rate[0].values, [2., 2., 3., 3.]);
    let interval = rec.series[0]
        .intervals(rec.interval, rec.timestep)
        .next()
        .expect("the interval exists");
    assert_eq!((interval.min, interval.max, interval.last), (2., 3., 3.));
    assert_eq!(rec.events.len(), 1);
    assert_eq!(run.monitors()[0].value, Some(3.));
    assert_eq!(run.monitors(), fresh.monitors());
}

#[test]
fn older_checkpoint_schema_is_reported_on_restore() {
    let mut run = servo();
    let mut old = serde_json::to_value(state(&run)).expect("the checkpoint serializes");
    old["schema"] = json!(2);
    let object = old.as_object_mut().expect("the checkpoint is an object");
    [
        "series",
        "full_rate_times",
        "full_rate",
        "events",
        "interrupted",
    ]
    .iter()
    .for_each(|key| {
        object.remove(*key);
    });
    let cp = Checkpoint::from_json(&old.to_string()).expect("the old checkpoint parses");
    assert!(matches!(
        run.restore(&cp),
        Err(Error::Checkpoint {
            what: CheckpointMismatch::Schema,
            ..
        })
    ));
}

#[test]
fn a_nan_derivative_cannot_be_hidden_by_a_state_bound() {
    let model = Model::from_json(&json!({
        "schema": 1, "name": "invalid arithmetic",
        "settings": {"timestep": 0.125},
        "inputs": [{"id": "x", "value": 0}],
        "states": [{"id": "s", "initial": 1, "min": 0,
            "derivative": {"op": "mul", "args": [{"op": "div", "args": [{"ref": "x"}, {"ref": "x"}]}, {"c": 1, "u": "s^-1"}]}}]
    }).to_string()).expect("the model compiles");
    let mut run = Run::new(Arc::new(model));
    assert!(matches!(run.advance_steps(1), Err(Error::Failed { .. })));
    assert_eq!(run.time(), 0.);
    assert_eq!(run.value("s").expect("s exists"), 1.);
}

#[test]
fn invalid_recording_histories_do_not_change_the_receiving_run() {
    let spec = json!({
        "schema": 1, "name": "history",
        "settings": {"timestep": 0.125},
        "record": {"vars": ["time"], "full_rate": ["time"], "interval": 0.125}
    });
    let model = Arc::new(Model::from_json(&spec.to_string()).expect("the spec is valid"));
    let mut source = Run::new(model.clone());
    source.advance_steps(2).expect("the steps run");
    let valid = serde_json::to_value(state(&source)).expect("the checkpoint serializes");
    let mut target = Run::new(model);
    target.advance_steps(4).expect("the steps run");
    let before = state(&target);
    let corruptions: [fn(&mut Value); 7] = [
        |cp| cp["full_rate_times"][1] = json!(0.375),
        |cp| cp["full_rate_times"][2] = json!(0.375),
        |cp| cp["full_rate"][0]["unit"] = json!("m"),
        |cp| cp["series"][0]["id"] = json!("other"),
        |cp| cp["series"][0]["segments"][0]["start"] = json!(2),
        |cp| {
            let first = cp["series"][0]["segments"][0].clone();
            cp["series"][0]["segments"]
                .as_array_mut()
                .expect("segments are a list")
                .push(first);
        },
        |cp| cp["series"][0]["segments"][0]["max_step"][0] = json!(10),
    ];
    for corrupt in corruptions {
        let mut broken = valid.clone();
        corrupt(&mut broken);
        let cp = Checkpoint::from_json(&broken.to_string()).expect("the checkpoint parses");
        assert!(matches!(
            target.restore(&cp),
            Err(Error::Checkpoint {
                what: CheckpointMismatch::History,
                ..
            })
        ));
        assert_eq!(state(&target), before);
    }
    target
        .restore(&state(&source))
        .expect("a valid checkpoint restores");
    assert_eq!(state(&target), state(&source));
}

#[test]
fn a_checkpoint_whose_parameters_do_not_match_its_digest_is_rejected() {
    let mut source = servo();
    source
        .advance(0.1, &AtomicBool::new(false))
        .expect("the advance runs");
    let mut changed = serde_json::to_value(state(&source)).expect("the checkpoint serializes");
    changed["parameters"][0] = json!(41.);
    let cp = Checkpoint::from_json(&changed.to_string()).expect("the checkpoint parses");
    let mut target = servo();
    let before = state(&target);
    assert!(matches!(
        target.restore(&cp),
        Err(Error::Checkpoint {
            what: CheckpointMismatch::ParameterDigest,
            ..
        })
    ));
    assert_eq!(state(&target), before);
}

#[test]
fn advancing_by_a_negative_time_is_refused_as_negative() {
    let mut run = servo();
    assert!(matches!(
        run.advance(-0.5, &AtomicBool::new(false)),
        Err(Error::NegativeTime { seconds }) if seconds == -0.5
    ));
    assert!(matches!(
        run.advance(f64::NAN, &AtomicBool::new(false)),
        Err(Error::NotFinite { .. })
    ));
    assert_eq!(run.time(), 0.);
}
