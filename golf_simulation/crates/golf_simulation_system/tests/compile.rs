/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

// Compiling a spec: units of expressions, single definitions, signal order and algebraic loops.
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use golf_simulation_system::Model;
use golf_simulation_system::Run;
use serde_json::Value;
use serde_json::json;

fn compile(spec: Value) -> golf_simulation_system::Result<Model> {
    Model::from_json(&spec.to_string())
}

fn error_text(spec: Value) -> String {
    compile(spec).expect_err("the spec is invalid").to_string()
}

#[test]
fn adding_unlike_units_names_the_variable_source_and_both_units() {
    let text = error_text(json!({
        "schema": 1, "name": "t",
        "components": [{"path": "C", "kind": "test", "source": "c.py:1"}],
        "signals": [{"id": "s", "unit": "m", "component": "C",
                     "expr": {"op": "add", "args": [{"c": 1, "u": "m"}, {"c": 1, "u": "s"}]}}]
    }));
    assert_eq!(
        text,
        "s (signals[0].expr, component C, c.py:1): add needs equal units, got m and s"
    );
}

#[test]
fn an_expression_in_the_wrong_unit_names_both_units() {
    let text = error_text(json!({
        "schema": 1, "name": "t",
        "signals": [{"id": "s", "unit": "N", "expr": {"c": 1, "u": "mm"}}]
    }));
    assert_eq!(
        text,
        "s (signals[0].expr, no source) is declared in N (m·kg·s^-2) but its expression is in m"
    );
}

#[test]
fn transcendental_functions_take_dimensionless_arguments() {
    let text = error_text(json!({
        "schema": 1, "name": "t",
        "signals": [{"id": "s", "expr": {"op": "sin", "args": [{"ref": "time"}]}}]
    }));
    assert_eq!(
        text,
        "s (signals[0].expr, no source): sin needs dimensionless arguments, got s"
    );
}

#[test]
fn noise_outside_a_discrete_update_is_rejected() {
    let text = error_text(json!({
        "schema": 1, "name": "t",
        "signals": [{"id": "s", "expr": {"op": "noise", "stream": "n", "args": [1]}}]
    }));
    assert_eq!(
        text,
        "s (signals[0].expr, no source): noise is allowed only in discrete updates and delay inputs"
    );
}

#[test]
fn a_second_definition_names_both() {
    let text = error_text(json!({
        "schema": 1, "name": "t",
        "parameters": [{"id": "p", "value": 1, "component": "A", "source": "a.py:3"}],
        "inputs": [{"id": "p", "component": "B", "source": "b.py:4"}]
    }));
    assert_eq!(
        text,
        "p is defined twice: by component A, a.py:3 and by component B, b.py:4"
    );
}

#[test]
fn a_signal_loop_is_reported_in_reading_order() {
    let text = error_text(json!({
        "schema": 1, "name": "t",
        "components": [{"path": "C", "kind": "test", "source": "c.py:1"}],
        "signals": [
            {"id": "a", "component": "C", "source": "c.py:2", "expr": {"op": "add", "args": [{"ref": "b"}, 1]}},
            {"id": "b", "component": "C", "expr": {"op": "mul", "args": [{"ref": "a"}, 2]}}
        ]
    }));
    assert_eq!(
        text,
        "algebraic loop: a (component C, c.py:2) -> b (component C, c.py:1) -> a"
    );
}

#[test]
fn a_force_that_reads_the_acceleration_it_causes_is_a_loop() {
    let text = error_text(json!({
        "schema": 1, "name": "t",
        "signals": [{"id": "f", "unit": "N",
                     "expr": {"op": "mul", "args": [{"c": 2, "u": "kg"}, {"ref": "body.accel"}]}}],
        "network": {
            "nodes": [{"id": "ground", "domain": "translational", "reference": true},
                      {"id": "body", "domain": "translational"}],
            "elements": [{"id": "mass", "kind": "storage", "a": "body", "value": {"c": 1, "u": "kg"}},
                         {"id": "push", "kind": "source", "a": "ground", "b": "body", "value": {"ref": "f"}}]
        }
    }));
    assert_eq!(
        text,
        "algebraic loop: f -> network solve (accelerations and reactions) -> network stage d (source, \
         friction and dissipator forces) -> f"
    );
}

#[test]
fn an_element_on_nodes_of_the_wrong_domain_is_named() {
    let text = error_text(json!({
        "schema": 1, "name": "t",
        "network": {
            "nodes": [{"id": "ground", "domain": "electrical", "reference": true},
                      {"id": "bus", "domain": "electrical"}],
            "elements": [{"id": "cap", "kind": "storage", "a": "bus", "value": {"c": 1, "u": "F"}},
                         {"id": "rub", "kind": "friction", "a": "bus", "b": "ground",
                          "limit": {"c": 1, "u": "N"}, "z_max": {"c": 1, "u": "mm"}}]
        }
    }));
    assert_eq!(
        text,
        "network.elements[1] (no source): friction rub needs mechanical nodes"
    );
}

#[test]
fn signals_declared_before_what_they_read_see_current_values() {
    const STEP: f64 = 1. / 1024.;
    let spec = json!({
        "schema": 1, "name": "t",
        "settings": {"timestep": STEP},
        "signals": [
            {"id": "c", "unit": "s", "expr": {"op": "add", "args": [{"ref": "b"}, {"c": 1, "u": "s"}]}},
            {"id": "b", "unit": "s", "expr": {"op": "add", "args": [{"ref": "a"}, {"c": 1, "u": "s"}]}},
            {"id": "a", "unit": "s", "expr": {"ref": "time"}}
        ]
    });
    let mut run = Run::new(Arc::new(compile(spec).expect("valid spec")));
    run.advance_steps(5).expect("steps run");
    assert_eq!(run.time(), 5. * STEP);
    assert_eq!(run.value("c").expect("c exists"), 5. * STEP + 2.);
    run.advance(0.25, &AtomicBool::new(false))
        .expect("advance runs");
    assert_eq!(run.value("c").expect("c exists"), run.time() + 2.);
}

#[test]
fn signals_are_assigned_to_the_earliest_stage() {
    let model = compile(json!({
        "schema": 1, "name": "t",
        "signals": [
            {"id": "after_solve", "unit": "m/s²", "expr": {"ref": "body.accel"}},
            {"id": "after_springs", "unit": "N", "expr": {"ref": "spring.through"}},
            {"id": "before", "unit": "m", "expr": {"op": "neg", "args": [{"ref": "body.position"}]}}
        ],
        "network": {
            "nodes": [{"id": "ground", "domain": "translational", "reference": true},
                      {"id": "body", "domain": "translational"}],
            "elements": [{"id": "mass", "kind": "storage", "a": "body", "value": {"c": 1, "u": "kg"}},
                         {"id": "spring", "kind": "spring_damper", "a": "body", "b": "ground",
                          "stiffness": {"c": 1, "u": "N/m"}},
                         {"id": "push", "kind": "source", "a": "ground", "b": "body",
                          "value": {"ref": "after_springs"}}]
        }
    }))
    .expect("valid spec");
    let stage = |id: &str| {
        model
            .metadata()
            .variables
            .iter()
            .find(|v| v.id == id)
            .and_then(|v| v.stage.clone())
    };
    assert_eq!(stage("before").as_deref(), Some("a"));
    assert_eq!(stage("after_springs").as_deref(), Some("c"));
    assert_eq!(stage("after_solve").as_deref(), Some("f"));
}

#[test]
fn components_name_existing_parents_and_port_variables() {
    let spec = |components: Value| {
        json!({
            "schema": 1, "name": "t",
            "signals": [{"id": "s", "expr": 1}],
            "components": components
        })
    };
    compile(spec(json!([
        {"path": "A", "kind": "test"},
        {"path": "A.B", "kind": "test", "parent": "A",
         "ports": [{"name": "out", "var": "s", "dir": "out"}]}
    ])))
    .expect("the parent and the port's variable exist");
    assert_eq!(
        error_text(spec(
            json!([{"path": "A.B", "kind": "test", "parent": "A"}])
        )),
        "A.B (components[0].parent, component A.B) refers to unknown component \"A\""
    );
    assert_eq!(
        error_text(spec(json!([{"path": "A", "kind": "test",
                                "ports": [{"name": "in", "var": "missing", "dir": "in"}]}]))),
        "A (components[0].ports[0].var, component A) refers to unknown variable \"missing\""
    );
    assert_eq!(
        error_text(spec(
            json!([{"path": "A", "kind": "test", "source": "a.py:1"},
                               {"path": "A", "kind": "test", "source": "a.py:2"}])
        )),
        "A is defined twice: by component A, a.py:1 and by component A, a.py:2"
    );
}
