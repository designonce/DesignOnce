/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

// The physical network subset: storage, sources, springs and dampers on mechanical nodes,
// multi-node terms, and the energy balance.
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use golf_simulation_system::Model;
use golf_simulation_system::Run;
use serde_json::Value;
use serde_json::json;

const STEP: f64 = 1. / 1024.;

fn run(spec: Value) -> Run {
    let model = Model::from_json(&spec.to_string()).expect("the spec is valid");
    Run::new(Arc::new(model))
}

fn driven(domain: &str, storage: Value, effort: Value) -> Run {
    run(json!({
        "schema": 1, "name": "driven",
        "settings": {"timestep": STEP},
        "network": {
            "nodes": [{"id": "ground", "domain": domain, "reference": true}, {"id": "body", "domain": domain}],
            "elements": [{"id": "inertia", "kind": "storage", "a": "body", "value": storage},
                         {"id": "push", "kind": "source", "a": "ground", "b": "body", "value": effort}]
        }
    }))
}

fn value(run: &Run, id: &str) -> f64 {
    run.value(id).expect("the variable exists")
}

#[test]
fn a_constant_force_accelerates_a_slider_at_force_over_mass() {
    // Semi-implicit Euler: v_n = a·n·h and x_n = a·h²·n(n+1)/2, exact in binary arithmetic.
    const ACCEL: f64 = 1.5;
    const POSITION: f64 = ACCEL * STEP * STEP * 1024. * 1025. / 2.;
    let mut run = driven(
        "translational",
        json!({"c": 2, "u": "kg"}),
        json!({"c": 3, "u": "N"}),
    );
    run.advance(1., &AtomicBool::new(false))
        .expect("the advance runs");
    assert_eq!(value(&run, "body.accel"), ACCEL);
    assert_eq!(value(&run, "body.across"), ACCEL);
    assert_eq!(value(&run, "body.position"), POSITION);
    assert_eq!(value(&run, "push.through"), 3.);
    assert_eq!(value(&run, "inertia.through"), 3.);
}

#[test]
fn a_constant_torque_accelerates_a_rotor_at_torque_over_inertia() {
    const ACCEL: f64 = 2.;
    const ANGLE: f64 = ACCEL * STEP * STEP * 1024. * 1025. / 2.;
    let mut run = driven(
        "rotational",
        json!({"c": 0.25, "u": "kg·m²"}),
        json!({"c": 0.5, "u": "N·m"}),
    );
    run.advance(1., &AtomicBool::new(false))
        .expect("the advance runs");
    assert_eq!(value(&run, "body.accel"), ACCEL);
    assert_eq!(value(&run, "body.across"), ACCEL);
    assert_eq!(value(&run, "body.position"), ANGLE);
    let units = run
        .model()
        .metadata()
        .variables
        .iter()
        .filter(|v| v.id.starts_with("push."))
        .map(|v| v.unit.clone());
    assert_eq!(units.collect::<Vec<_>>(), ["N·m", "W"]);
}

/// A motor rotor driving a carriage through a compliant pulley of radius 0.02 m.
fn transmission(terms: bool, method: &str, timestep: f64) -> Run {
    let belt = if terms {
        json!({"id": "belt", "kind": "spring_damper",
               "terms": [{"node": "rotor", "ratio": {"ref": "radius"}}, {"node": "carriage", "ratio": -1}],
               "stiffness": {"op": "mul", "args": [{"c": 2e4, "u": "N/m"}, {"op": "add", "args": [1, {"op": "mul", "args": [{"ref": "time"}, {"c": 1, "u": "1/s"}]}]}]},
               "damping": {"c": 3, "u": "N·s/m"}, "preload": {"c": 2, "u": "N"}})
    } else {
        json!({"id": "belt", "kind": "spring_damper", "a": "rotor", "b": "carriage", "ra": {"ref": "radius"},
               "stiffness": {"op": "mul", "args": [{"c": 2e4, "u": "N/m"}, {"op": "add", "args": [1, {"op": "mul", "args": [{"ref": "time"}, {"c": 1, "u": "1/s"}]}]}]},
               "damping": {"c": 3, "u": "N·s/m"}, "preload": {"c": 2, "u": "N"}})
    };
    run(json!({
        "schema": 1, "name": "transmission",
        "settings": {"timestep": timestep, "method": method},
        "parameters": [{"id": "radius", "unit": "m", "value": 0.02}],
        "network": {
            "nodes": [{"id": "ground", "domain": "translational", "reference": true},
                      {"id": "frame", "domain": "rotational", "reference": true},
                      {"id": "rotor", "domain": "rotational"},
                      {"id": "carriage", "domain": "translational"}],
            "elements": [
                {"id": "j", "kind": "storage", "a": "rotor", "value": {"c": 1e-4, "u": "kg·m²"}},
                {"id": "m", "kind": "storage", "a": "carriage", "value": {"c": 5, "u": "kg"}},
                {"id": "motor", "kind": "source", "a": "frame", "b": "rotor", "value": {"c": 0.2, "u": "N·m"}},
                belt,
                {"id": "guide", "kind": "damper", "a": "carriage", "b": "ground", "damping": {"c": 10, "u": "N·s/m"}}
            ]
        }
    }))
}

#[test]
fn terms_and_ratio_shorthand_give_the_same_motion() {
    let cancel = AtomicBool::new(false);
    let mut shorthand = transmission(false, "semi_implicit_euler", STEP);
    let mut terms = transmission(true, "semi_implicit_euler", STEP);
    shorthand.advance(0.5, &cancel).expect("the advance runs");
    terms.advance(0.5, &cancel).expect("the advance runs");
    for id in [
        "rotor.position",
        "carriage.position",
        "belt.through",
        "rotor.accel",
    ] {
        assert_eq!(
            value(&shorthand, id).to_bits(),
            value(&terms, id).to_bits(),
            "{id}"
        );
    }
}

#[test]
fn the_energy_residual_is_the_integration_error_of_the_balance() {
    // With rk4 the balance's error is fourth order in the step, so halving the step divides the
    // residual by about 16; 8 allows for the next term at these steps. At coarser steps the
    // integration error and the parametric work's quadrature error have opposite signs and
    // cancel near h = 1/4096, so the ratio there says nothing about the order.
    const MIN_RATIO: f64 = 8.;
    let residual = |timestep: f64| {
        let mut run = transmission(false, "rk4", timestep);
        run.advance(0.25, &AtomicBool::new(false))
            .expect("the advance runs");
        let energy = run.energy();
        assert!(
            energy.external_work > 0. && energy.dissipated > 0. && energy.parametric_work != 0.
        );
        assert_eq!(energy.unaccounted, Vec::<String>::new());
        energy.residual.abs()
    };
    let (coarse, fine) = (residual(1. / 16384.), residual(1. / 32768.));
    assert!(coarse / fine >= MIN_RATIO, "{coarse} then {fine}");
}

const OSCILLATOR_MASS: f64 = 1.;
const OSCILLATOR_STIFFNESS: f64 = 1e6;
const OSCILLATOR_START: f64 = 1e-3;

/// A mass on a spring, released from `OSCILLATOR_START`: ω = 1000 rad/s, E = 0.5 J.
fn oscillator(method: &str, timestep: f64, stiffness: Value) -> Run {
    run(json!({
        "schema": 1, "name": "oscillator",
        "settings": {"timestep": timestep, "method": method},
        "network": {
            "nodes": [{"id": "ground", "domain": "translational", "reference": true},
                      {"id": "body", "domain": "translational",
                       "initial_position": {"c": OSCILLATOR_START, "u": "m"}}],
            "elements": [
                {"id": "m", "kind": "storage", "a": "body", "value": {"c": OSCILLATOR_MASS, "u": "kg"}},
                {"id": "spring", "kind": "spring_damper", "a": "body", "b": "ground", "stiffness": stiffness}
            ]
        }
    }))
}

#[test]
fn a_lossless_oscillator_keeps_a_bounded_residual_and_no_parametric_work_under_semi_implicit_euler()
{
    // Symplectic Euler keeps the true energy within h·ω·(1 + h·ω) of its start, relative, for
    // any number of periods; with no sources or dissipation the residual is that change.
    const H: f64 = 1e-4;
    let omega = (OSCILLATOR_STIFFNESS / OSCILLATOR_MASS).sqrt();
    let start = 0.5 * OSCILLATOR_STIFFNESS * OSCILLATOR_START * OSCILLATOR_START;
    let band = H * omega * (1. + H * omega) * start;
    let mut run = oscillator(
        "semi_implicit_euler",
        H,
        json!({"c": OSCILLATOR_STIFFNESS, "u": "N/m"}),
    );
    for _ in 0..10 {
        run.advance(1., &AtomicBool::new(false))
            .expect("the advance runs");
        let energy = run.energy();
        assert_eq!(energy.parametric_work, 0., "{energy:?}");
        assert!(energy.residual.abs() <= band, "{energy:?}");
    }
}

#[test]
fn constant_stiffness_does_no_parametric_work_with_any_method() {
    for method in ["rk4", "implicit_trapezoid"] {
        let mut run = oscillator(method, 1e-4, json!({"c": OSCILLATOR_STIFFNESS, "u": "N/m"}));
        run.advance(0.1, &AtomicBool::new(false))
            .expect("the advance runs");
        assert_eq!(run.energy().parametric_work, 0., "{method}");
    }
}

#[test]
fn a_stiffness_that_grows_with_time_does_its_energy_change_as_parametric_work() {
    // The body is locked to the ground at displacement D, so the spring's energy ½·k(t)·D²
    // changes only through k. Each step adds ½·(k₁ − k₀)·D², so the sum is ½·(k(T) − k(0))·D²
    // up to the rounding of 1000 additions of terms no larger than that.
    const D: f64 = 0.1;
    const K0: f64 = 100.;
    const RATE: f64 = 50.;
    const STEPS: u64 = 1000;
    let mut run = run(json!({
        "schema": 1, "name": "ramp",
        "settings": {"timestep": 1e-3},
        "network": {
            "nodes": [{"id": "ground", "domain": "translational", "reference": true},
                      {"id": "body", "domain": "translational", "initial_position": {"c": D, "u": "m"}}],
            "elements": [
                {"id": "m", "kind": "storage", "a": "body", "value": {"c": 1, "u": "kg"}},
                {"id": "hold", "kind": "lock", "a": "body", "b": "ground", "enabled": true},
                {"id": "spring", "kind": "spring_damper", "a": "body", "b": "ground",
                 "stiffness": {"op": "add", "args": [{"c": K0, "u": "N/m"},
                     {"op": "mul", "args": [{"c": RATE, "u": "N/m/s"}, {"ref": "time"}]}]}}
            ]
        }
    }));
    run.advance_steps(STEPS).expect("the steps run");
    let energy = run.energy();
    let exact = 0.5 * (RATE * run.time()) * D * D;
    let rounding = STEPS as f64 * f64::EPSILON * energy.spring;
    assert_eq!(value(&run, "body.position"), D);
    assert!(
        (energy.parametric_work - exact).abs() <= rounding,
        "{energy:?} against {exact}"
    );
    assert!(energy.residual.abs() <= rounding, "{energy:?}");
}

#[test]
fn friction_and_stops_with_constant_parameters_do_no_parametric_work() {
    // A block released against a spring sticks and slips on friction and hits a stop.
    for method in ["semi_implicit_euler", "rk4"] {
        let mut run = run(json!({
            "schema": 1, "name": "stick slip",
            "settings": {"timestep": 1e-4, "method": method},
            "network": {
                "nodes": [{"id": "ground", "domain": "translational", "reference": true},
                          {"id": "body", "domain": "translational", "initial_position": {"c": 0.02, "u": "m"}}],
                "elements": [
                    {"id": "m", "kind": "storage", "a": "body", "value": {"c": 1, "u": "kg"}},
                    {"id": "spring", "kind": "spring_damper", "a": "body", "b": "ground", "stiffness": {"c": 1000, "u": "N/m"}},
                    {"id": "guide", "kind": "friction", "a": "body", "b": "ground", "limit": {"c": 2, "u": "N"},
                     "z_max": {"c": 1e-5, "u": "m"}},
                    {"id": "end", "kind": "stop", "a": "body", "b": "ground", "lo": {"c": -0.01, "u": "m"},
                     "hi": {"c": 1, "u": "m"}, "k": {"c": 1e6, "u": "N/m"}, "c": {"c": 10, "u": "N·s/m"}}
                ]
            }
        }));
        run.advance(1., &AtomicBool::new(false))
            .expect("the advance runs");
        let energy = run.energy();
        assert!(energy.dissipated > 0., "{method}: {energy:?}");
        assert_eq!(energy.parametric_work, 0., "{method}");
    }
}

const HEAD_SPEED: f64 = 0.5;
const CARRIAGE_MASS: f64 = 1.;
/// The rounding of 1e5 additions of terms near 1 J/s · 1e-5 s.
const ROUNDING: f64 = 1e-12;
/// Under semi-implicit Euler the presliding state uses the velocity at the start of each step:
/// at most one step of the friction's slip power, 1e-5 s · 2 N · 0.5 m/s.
const SIE_FRICTION_LAG: f64 = 1e-5;

/// A carriage at rest dragged by friction relative to a moving head that takes no reaction.
fn dragged_carriage(method: &str) -> Run {
    run(json!({
        "schema": 1, "name": "one-sided friction",
        "settings": {"timestep": 1e-5, "method": method},
        "network": {
            "nodes": [{"id": "head", "domain": "translational", "initial_across": {"c": HEAD_SPEED, "u": "m/s"}},
                      {"id": "carriage", "domain": "translational"}],
            "elements": [
                {"id": "head_mass", "kind": "storage", "a": "head", "value": {"c": 2, "u": "kg"}},
                {"id": "carriage_mass", "kind": "storage", "a": "carriage", "value": {"c": CARRIAGE_MASS, "u": "kg"}},
                {"id": "guide", "kind": "friction",
                 "terms": [{"node": "carriage"}, {"node": "head", "ratio": -1, "reaction": false}],
                 "limit": {"c": 2, "u": "N"}, "z_max": {"c": 1e-4, "u": "m"},
                 "damping": {"c": 283, "u": "N·s/m"}}
            ]
        }
    }))
}

#[test]
fn a_force_without_reaction_leaves_its_other_node_alone_and_counts_as_external_work() {
    // The carriage slides at 2 m/s² until it moves with the head (0.25 s), then sticks. It gains
    // ½·m·v², the friction dissipates ½·m·v² and the outside, holding the head, does m·v².
    for method in ["semi_implicit_euler", "rk4"] {
        let mut run = dragged_carriage(method);
        run.advance(1., &AtomicBool::new(false))
            .expect("the advance runs");
        assert_eq!(value(&run, "head.across"), HEAD_SPEED, "{method}");
        assert_eq!(value(&run, "head.accel"), 0., "{method}");
        // The external work is v_head·∫F dt, the head speed times the momentum the carriage
        // gained, up to the rounding of 1e5 additions.
        let energy = run.energy();
        let momentum = CARRIAGE_MASS * value(&run, "carriage.across");
        assert!(
            (energy.external_work - HEAD_SPEED * momentum).abs() <= ROUNDING,
            "{method}: {energy:?}"
        );
        assert!(
            (energy.dissipated - 0.5 * HEAD_SPEED * momentum).abs() <= SIE_FRICTION_LAG,
            "{method}: {energy:?}"
        );
        let bound = match method {
            "rk4" => ROUNDING,
            _ => SIE_FRICTION_LAG,
        };
        assert!(energy.residual.abs() <= bound, "{method}: {energy:?}");
    }
}

#[test]
fn a_constraint_needs_a_reaction_on_every_term() {
    let spec = json!({
        "schema": 1, "name": "lock without reaction",
        "settings": {"timestep": 0.01},
        "network": {
            "nodes": [{"id": "a", "domain": "translational"}, {"id": "b", "domain": "translational"}],
            "elements": [
                {"id": "ma", "kind": "storage", "a": "a", "value": {"c": 1, "u": "kg"}},
                {"id": "mb", "kind": "storage", "a": "b", "value": {"c": 1, "u": "kg"}},
                {"id": "clamp", "kind": "lock", "enabled": true,
                 "terms": [{"node": "a"}, {"node": "b", "ratio": -1, "reaction": false}]}
            ]
        }
    });
    let error = Model::from_json(&spec.to_string()).expect_err("a lock acts on both nodes");
    assert!(
        error.to_string().contains("a reaction on every term"),
        "{error}"
    );
}

#[test]
fn a_lock_on_more_than_two_terms_is_rejected() {
    let spec = json!({
        "schema": 1, "name": "three-way lock",
        "settings": {"timestep": 0.01},
        "network": {
            "nodes": [{"id": "a", "domain": "translational"}, {"id": "b", "domain": "translational"},
                      {"id": "c", "domain": "translational"}],
            "elements": [
                {"id": "ma", "kind": "storage", "a": "a", "value": {"c": 1, "u": "kg"}},
                {"id": "mb", "kind": "storage", "a": "b", "value": {"c": 1, "u": "kg"}},
                {"id": "mc", "kind": "storage", "a": "c", "value": {"c": 1, "u": "kg"}},
                {"id": "clamp", "kind": "lock", "enabled": true,
                 "terms": [{"node": "a"}, {"node": "b", "ratio": -1}, {"node": "c", "ratio": -1}]}
            ]
        }
    });
    let error = Model::from_json(&spec.to_string()).expect_err("a lock joins at most two terms");
    assert_eq!(
        error.to_string(),
        "network.elements[3] (no source): lock clamp needs one or two terms"
    );
}

#[test]
fn a_reference_node_refuses_initial_values() {
    for (field, what) in [
        ("initial_across", "an initial across value"),
        ("initial_position", "an initial position"),
    ] {
        let spec = json!({
            "schema": 1, "name": "moving ground",
            "network": {
                "nodes": [{"id": "ground", "domain": "translational", "reference": true,
                           field: {"c": 1, "u": "m/s"}}]
            }
        });
        let error = Model::from_json(&spec.to_string()).expect_err("a reference node stays at 0");
        assert_eq!(
            error.to_string(),
            format!("network.nodes[0] (no source): a reference node cannot hold {what}")
        );
    }
}
