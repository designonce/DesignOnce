/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

// Operating points: equilibrium of free states, held values, and failures named by variable.
use std::collections::BTreeMap;
use std::sync::Arc;

use golf_simulation_system::Error;
use golf_simulation_system::Model;
use golf_simulation_system::OperatingPoint;
use golf_simulation_system::OperatingPointError;
use golf_simulation_system::OperatingPointSpec;
use golf_simulation_system::Residual;
use golf_simulation_system::Run;
use golf_simulation_system::SolvedValue;
use serde_json::Value;
use serde_json::json;

const TOLERANCE: f64 = 1e-9;
const STIFFNESS: f64 = 1000.;
const PRELOAD: f64 = 5.;
const WEIGHT: f64 = 2. * 9.80665;

fn run(spec: Value) -> Run {
    let model = Model::from_json(&spec.to_string()).expect("the spec is valid");
    Run::new(Arc::new(model))
}

fn hanging(with_spring: bool) -> Run {
    let mut elements = vec![
        json!({"id": "m", "kind": "storage", "a": "body", "value": {"c": 2, "u": "kg"}}),
        json!({"id": "gravity", "kind": "source", "a": "ground", "b": "body", "value": {"c": -WEIGHT, "u": "N"}}),
    ];
    if with_spring {
        elements.push(
            json!({"id": "spring", "kind": "spring_damper", "a": "body", "b": "ground",
            "stiffness": {"c": STIFFNESS, "u": "N/m"}, "damping": {"c": 1, "u": "N·s/m"},
            "preload": {"c": PRELOAD, "u": "N"}}),
        );
    }
    run(json!({
        "schema": 1, "name": "hanging",
        "network": {
            "nodes": [{"id": "ground", "domain": "translational", "reference": true},
                      {"id": "body", "domain": "translational", "initial_position": {"c": 0.1, "u": "m"}}],
            "elements": elements
        },
        "monitors": [{"id": "high", "kind": "max", "expr": {"ref": "body.position"}},
                     {"id": "low", "kind": "min", "expr": {"ref": "body.position"}}]
    }))
}

fn at_rest() -> OperatingPointSpec {
    OperatingPointSpec {
        free: vec!["body.position".to_string(), "body.across".to_string()],
        balance: vec!["body.position".to_string(), "body.across".to_string()],
        hold: BTreeMap::new(),
        tolerance: TOLERANCE,
        max_iterations: 20,
    }
}

#[test]
fn a_preloaded_spring_under_gravity_settles_where_the_forces_balance() {
    // The solve stops when the acceleration residual is within the tolerance, so the position
    // is within tolerance · mass / stiffness of the balance.
    const POSITION_BOUND: f64 = TOLERANCE * 2. / STIFFNESS;
    let exact = -(PRELOAD + WEIGHT) / STIFFNESS;
    let mut run = hanging(true);
    let op = run
        .operating_point(&at_rest())
        .expect("the operating point exists");
    let position = op
        .free
        .iter()
        .find(|v| v.id == "body.position")
        .expect("solved")
        .value;
    assert!(
        (position - exact).abs() <= POSITION_BOUND,
        "{position} against {exact}"
    );
    assert!(op.residuals.iter().all(|r| r.value.abs() <= TOLERANCE));
    assert_eq!(run.value("body.position").expect("the node exists"), 0.1);
    run.apply_operating_point(&op, false)
        .expect("the operating point applies");
    assert_eq!(
        run.value("body.position").expect("the node exists"),
        position
    );
}

#[test]
fn a_free_state_with_no_effect_is_named() {
    let error = hanging(false)
        .operating_point(&at_rest())
        .expect_err("gravity alone has no balance");
    let Error::OperatingPoint(OperatingPointError::Singular(names)) = error else {
        panic!("expected a singular Jacobian, got {error}");
    };
    assert_eq!(names, ["body.position"]);
}

#[test]
fn a_balance_with_no_root_reports_its_residual() {
    let run = run(json!({
        "schema": 1, "name": "no root",
        "states": [{"id": "x", "initial": 1, "derivative": {"op": "mul", "args": [{"c": 1, "u": "1/s"},
            {"op": "add", "args": [1, {"op": "mul", "args": [{"ref": "x"}, {"ref": "x"}]}]}]}}]
    }));
    let spec = OperatingPointSpec {
        free: vec!["x".to_string()],
        balance: vec!["x".to_string()],
        ..at_rest()
    };
    let error = run.operating_point(&spec).expect_err("1 + x² has no root");
    let Error::OperatingPoint(OperatingPointError::Stagnated { residuals, .. }) = error else {
        panic!("expected a stagnated solve, got {error}");
    };
    // 1 + x² is at least 1 for every real x; where the solve stopped depends on its steps.
    let [
        Residual {
            id, value, unit, ..
        },
    ] = residuals.as_slice()
    else {
        panic!("expected one residual, got {residuals:?}");
    };
    assert_eq!((id.as_str(), unit.as_str()), ("x", "1/s"));
    assert!(*value >= 1., "{value}");
}

#[test]
fn free_and_balance_lists_must_match_in_length() {
    let spec = OperatingPointSpec {
        free: vec!["body.position".to_string()],
        ..at_rest()
    };
    let error = hanging(true)
        .operating_point(&spec)
        .expect_err("one free, two balance");
    assert!(matches!(
        error,
        Error::OperatingPoint(OperatingPointError::Shape {
            free: 1,
            balance: 2
        })
    ));
}

#[test]
fn running_out_of_iterations_is_reported_apart_from_stagnation() {
    // x' = x² − 2 from x = 1: one Newton step lands on 1.5, where x' = 0.25.
    let run = run(json!({
        "schema": 1, "name": "root two",
        "states": [{"id": "x", "initial": 1, "derivative": {"op": "mul", "args": [{"c": 1, "u": "1/s"},
            {"op": "sub", "args": [{"op": "mul", "args": [{"ref": "x"}, {"ref": "x"}]}, 2]}]}}]
    }));
    let spec = OperatingPointSpec {
        free: vec!["x".to_string()],
        balance: vec!["x".to_string()],
        max_iterations: 1,
        ..at_rest()
    };
    let error = run
        .operating_point(&spec)
        .expect_err("one iteration is too few");
    let Error::OperatingPoint(OperatingPointError::NotConverged {
        iterations,
        residuals,
    }) = error
    else {
        panic!("expected no convergence, got {error}");
    };
    assert_eq!(iterations, 1);
    assert_eq!(residuals.len(), 1);
    let solved = run
        .operating_point(&OperatingPointSpec {
            max_iterations: 20,
            ..spec
        })
        .expect("Newton converges");
    assert_eq!(solved.free[0].id, "x");
}

#[test]
fn an_operating_point_applied_before_the_first_step_starts_the_monitors_and_energy_balance() {
    let mut run = hanging(true);
    let op = run
        .operating_point(&at_rest())
        .expect("the operating point exists");
    run.apply_operating_point(&op, false)
        .expect("the operating point applies");
    let position = run.value("body.position").expect("the node exists");
    let extremes = run
        .monitors()
        .iter()
        .map(|m| (m.value, m.time))
        .collect::<Vec<_>>();
    assert_eq!(extremes, [(Some(position), Some(0.)); 2]);
    let energy = run.energy();
    assert_eq!(
        (energy.residual, energy.parametric_work),
        (0., 0.),
        "{energy:?}"
    );
}

#[test]
fn reset_returns_to_an_operating_point_applied_as_initial() {
    let mut run = hanging(true);
    let op = run
        .operating_point(&at_rest())
        .expect("the operating point exists");
    run.apply_operating_point(&op, true)
        .expect("the operating point applies");
    let start = run.checkpoint().expect("the checkpoint is taken");
    run.advance(0.1, &std::sync::atomic::AtomicBool::new(false))
        .expect("the advance runs");
    run.reset();
    assert_eq!(run.checkpoint().expect("the checkpoint is taken"), start);
    assert_eq!(run.monitors(), {
        let mut fresh = hanging(true);
        fresh
            .apply_operating_point(&op, false)
            .expect("the operating point applies");
        fresh.monitors()
    });

    let mut plain = hanging(true);
    plain
        .apply_operating_point(&op, false)
        .expect("the operating point applies");
    plain.reset();
    assert_eq!(plain.value("body.position").expect("the node exists"), 0.1);
}

/// A rotor of inertia 1.27e-3 kg·m² holds a 300 N load on a carriage through a stiff
/// transmission of 188.5 rad/m, with an integral term giving the holding torque, as a servo
/// axis at rest.
fn loaded_axis() -> Run {
    const G: f64 = 188.5;
    const START: f64 = 0.5;
    run(json!({
        "schema": 1, "name": "axis",
        "signals": [{"id": "e", "unit": "rad", "expr": {"op": "sub", "args": [{"c": G * START, "u": "rad"}, {"ref": "rotor.position"}]}}],
        "states": [{"id": "ie", "unit": "rad·s", "initial": {"c": 0, "u": "rad·s"}, "derivative": {"ref": "e"}}],
        "network": {
            "nodes": [{"id": "ground", "domain": "translational", "reference": true},
                      {"id": "frame", "domain": "rotational", "reference": true},
                      {"id": "rotor", "domain": "rotational", "initial_position": {"c": G * START, "u": "rad"}},
                      {"id": "carriage", "domain": "translational", "initial_position": {"c": START, "u": "m"}}],
            "elements": [
                {"id": "j", "kind": "storage", "a": "rotor", "value": {"c": 1.27e-3, "u": "kg·m²"}},
                {"id": "m", "kind": "storage", "a": "carriage", "value": {"c": 20, "u": "kg"}},
                {"id": "motor", "kind": "source", "a": "frame", "b": "rotor", "value": {"op": "add", "args": [
                    {"op": "mul", "args": [{"c": 40, "u": "N·m/rad"}, {"ref": "e"}]},
                    {"op": "mul", "args": [{"c": 800, "u": "N·m/rad/s"}, {"ref": "ie"}]},
                    {"op": "mul", "args": [{"c": -0.2, "u": "N·m·s/rad"}, {"ref": "rotor.across"}]}]}},
                {"id": "drive", "kind": "spring_damper", "a": "rotor", "ra": {"c": 1. / G, "u": "m/rad"}, "b": "carriage",
                 "stiffness": {"c": 3.553e7, "u": "N/m"}, "damping": {"c": 2000, "u": "N·s/m"}},
                {"id": "load", "kind": "source", "a": "carriage", "b": "ground", "value": {"c": 300, "u": "N"}}
            ]
        }
    }))
}

#[test]
fn a_loaded_axis_converges_with_residuals_judged_against_the_terms_of_each_balance() {
    let run = loaded_axis();
    for tolerance in [1e-9, 1e-10] {
        let spec = OperatingPointSpec {
            free: ["ie", "rotor.position", "carriage.position"]
                .map(String::from)
                .to_vec(),
            balance: ["ie", "rotor.across", "carriage.across"]
                .map(String::from)
                .to_vec(),
            hold: BTreeMap::new(),
            tolerance,
            max_iterations: 50,
        };
        let op = run
            .operating_point(&spec)
            .unwrap_or_else(|e| panic!("tolerance {tolerance}: {e}"));
        // The contract of a converged solve.
        for r in &op.residuals {
            assert!(
                r.value.abs() <= tolerance * r.scale.max(1.),
                "tolerance {tolerance}: {r:?}"
            );
        }
        assert_eq!(op.iterations, 1, "tolerance {tolerance}");
        // The fixture needs the scaled test: an absolute one at 1e-10 rad/s² would not pass.
        let rotor = op
            .residuals
            .iter()
            .find(|r| r.id == "rotor.across")
            .expect("balanced");
        assert!(rotor.value.abs() > 1e-10, "{rotor:?}");
    }
}

#[test]
fn an_operating_point_of_another_model_is_refused_and_leaves_the_run_unchanged() {
    let mut run = hanging(true);
    let mut op = run
        .operating_point(&at_rest())
        .expect("the operating point exists");
    op.model_digest = "another model".to_string();
    let before = run.checkpoint().expect("the checkpoint is taken");
    assert!(matches!(
        run.apply_operating_point(&op, false),
        Err(Error::OperatingPointModel { found, .. }) if found == "another model"
    ));
    assert_eq!(run.checkpoint().expect("the checkpoint is taken"), before);
}

#[test]
fn an_operating_point_with_a_value_that_is_not_finite_is_refused() {
    let mut run = hanging(true);
    let op = run
        .operating_point(&at_rest())
        .expect("the operating point exists");
    let before = run.checkpoint().expect("the checkpoint is taken");
    for edit in [
        |op: &mut OperatingPoint| op.free[0].value = f64::NAN,
        |op: &mut OperatingPoint| {
            op.held.push(SolvedValue {
                id: "body.across".to_string(),
                value: f64::INFINITY,
                unit: "m/s".to_string(),
            })
        },
    ] {
        let mut broken = op.clone();
        edit(&mut broken);
        assert!(matches!(
            run.apply_operating_point(&broken, true),
            Err(Error::NotFinite { .. })
        ));
        assert_eq!(run.checkpoint().expect("the checkpoint is taken"), before);
    }
}
