/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

// Integrators: order of accuracy, the semi-implicit Euler update order and its bounded energy.
use std::sync::Arc;

use golf_simulation_system::Model;
use golf_simulation_system::Run;
use serde_json::Value;
use serde_json::json;

fn run(spec: Value) -> Run {
    let model = Model::from_json(&spec.to_string()).expect("the spec is valid");
    Run::new(Arc::new(model)).expect("the run starts")
}

/// The error at t = 1 of x' = -x, x(0) = 1.
fn decay_error(method: &str, steps: u64) -> f64 {
    let mut run = run(json!({
        "schema": 1, "name": "decay",
        "settings": {"timestep": 1. / steps as f64, "method": method},
        "states": [{"id": "x", "initial": 1, "derivative": {"op": "mul", "args": [{"op": "neg", "args": [{"ref": "x"}]}, {"c": 1, "u": "s^-1"}]}}]
    }));
    run.advance_steps(steps).expect("the steps run");
    (run.value("x").expect("x exists") - (-1f64).exp()).abs()
}

#[test]
fn rk4_error_falls_sixteen_fold_when_the_step_halves() {
    // The ratio tends to 2^4 as h → 0; at h = 1/16 the next term of the error moves it by
    // about h relative.
    const ORDER_BAND: f64 = 0.5;
    let ratio = decay_error("rk4", 16) / decay_error("rk4", 32);
    assert!((ratio - 16.).abs() <= ORDER_BAND, "ratio {ratio}");
}

#[test]
fn implicit_trapezoid_error_falls_four_fold_when_the_step_halves() {
    // The ratio tends to 2^2 as h → 0; at h = 1/16 the next term moves it by about h relative.
    const ORDER_BAND: f64 = 0.1;
    let ratio = decay_error("implicit_trapezoid", 16) / decay_error("implicit_trapezoid", 32);
    assert!((ratio - 4.).abs() <= ORDER_BAND, "ratio {ratio}");
}

fn oscillator(timestep: f64) -> Run {
    run(json!({
        "schema": 1, "name": "oscillator",
        "settings": {"timestep": timestep},
        "signals": [{"id": "energy", "unit": "m²/s²", "expr": {"op": "mul", "args": [0.5, {"op": "add", "args": [
            {"op": "mul", "args": [{"ref": "v"}, {"ref": "v"}]},
            {"op": "mul", "args": [{"ref": "x"}, {"ref": "x"}, {"c": 1, "u": "s^-2"}]}]}]}}],
        "states": [
            {"id": "x", "unit": "m", "initial": {"c": 1, "u": "m"}, "derivative": {"ref": "v"}},
            {"id": "v", "unit": "m/s", "initial": {"c": 0, "u": "m/s"},
             "derivative": {"op": "mul", "args": [{"op": "neg", "args": [{"ref": "x"}]}, {"c": 1, "u": "s^-2"}]}}
        ],
        "monitors": [{"id": "high", "kind": "max", "expr": {"ref": "energy"}},
                     {"id": "low", "kind": "min", "expr": {"ref": "energy"}}]
    }))
}

#[test]
fn semi_implicit_euler_moves_positions_with_the_updated_velocity() {
    const H: f64 = 1. / 16.;
    let mut run = oscillator(H);
    run.advance_steps(1).expect("one step runs");
    assert_eq!(run.value("v").expect("v exists"), -H);
    assert_eq!(run.value("x").expect("x exists"), 1. - H * H);
}

#[test]
fn semi_implicit_euler_keeps_oscillator_energy_bounded() {
    // Symplectic Euler conserves a modified energy E - h·ω·x·v/2 exactly in form, so the true
    // energy stays in a band h·ω·(1 + O(h)) wide for any number of periods; a method that drifts
    // leaves it.
    const H: f64 = 0.01;
    const OMEGA: f64 = 1.;
    let mut run = oscillator(H);
    run.advance_steps(100 * 629).expect("a hundred periods run");
    let monitors = run.monitors();
    let value = |id: &str| {
        monitors
            .iter()
            .find(|m| m.id == id)
            .and_then(|m| m.value)
            .expect("the monitor has a value")
    };
    let initial_energy = 0.5;
    let spread = (value("high") - value("low")) / initial_energy;
    assert!(spread <= H * OMEGA * (1. + H * OMEGA), "spread {spread}");
}

#[test]
fn moving_state_bounds_apply_at_the_accepted_time() {
    for method in ["semi_implicit_euler", "rk4", "implicit_trapezoid"] {
        let mut run = run(json!({
            "schema": 1, "name": "moving bound",
            "settings": {"timestep": 0.125, "method": method},
            "states": [{"id": "x", "initial": 1, "derivative": {"c": 0, "u": "s^-1"},
                "max": {"op": "sub", "args": [1, {"op": "mul", "args": [{"ref": "time"}, {"c": 1, "u": "s^-1"}]}]}}]
        }));
        run.advance_steps(2).expect("the steps run");
        assert_eq!(run.time(), 0.25);
        assert_eq!(run.value("x").expect("x exists"), 0.75, "{method}");
    }
}
