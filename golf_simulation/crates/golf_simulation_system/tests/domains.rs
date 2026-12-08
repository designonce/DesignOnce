/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

// Electrical, hydraulic and thermal networks: storage states, nodes solved by modified nodal
// analysis, cross-domain elements and their energy.
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use golf_simulation_system::Model;
use golf_simulation_system::Run;
use serde_json::Value;
use serde_json::json;

fn compile(spec: Value) -> golf_simulation_system::Result<Model> {
    Model::from_json(&spec.to_string())
}

fn run(spec: Value) -> Run {
    Run::new(Arc::new(compile(spec).expect("the spec is valid"))).expect("the run starts")
}

fn advance(run: &mut Run, seconds: f64) {
    run.advance(seconds, &AtomicBool::new(false))
        .expect("the advance runs");
}

fn value(run: &Run, id: &str) -> f64 {
    run.value(id).expect("the variable exists")
}

fn c(value: f64, unit: &str) -> Value {
    json!({"c": value, "u": unit})
}

/// Two capacitors at 10 V and 1 V joined by 10 Ω and 30 Ω through a node without storage, plus
/// `extra` elements.
fn rc_loop(extra: Vec<Value>) -> golf_simulation_system::Result<Model> {
    let mut elements = vec![
        json!({"id": "c1", "kind": "storage", "a": "n1", "value": c(1e-3, "F")}),
        json!({"id": "c2", "kind": "storage", "a": "n2", "value": c(2e-3, "F")}),
        json!({"id": "r1", "kind": "resistor", "a": "n1", "b": "mid", "r": c(10., "Ω")}),
        json!({"id": "r2", "kind": "resistor", "a": "mid", "b": "n2", "r": c(30., "Ω")}),
    ];
    elements.extend(extra);
    compile(json!({
        "schema": 1, "name": "rc",
        "settings": {"timestep": 1e-5, "method": "rk4"},
        "signals": [{"id": "s", "unit": "A", "expr": {"op": "div", "args": [{"ref": "mid.across"}, c(1., "Ω")]}}],
        "network": {
            "nodes": [{"id": "ground", "domain": "electrical", "reference": true},
                      {"id": "n1", "domain": "electrical", "initial_across": c(10., "V")},
                      {"id": "n2", "domain": "electrical", "initial_across": c(1., "V")},
                      {"id": "mid", "domain": "electrical"}],
            "elements": elements
        }
    }))
}

#[test]
fn two_capacitors_share_charge_through_resistors_with_the_analytic_time_constant() {
    // rk4 at h/τ = 3.75e-4 is exact to about (h/τ)⁴/120 per step; the bound covers rounding of
    // values of order 10 over 4000 steps.
    const TOLERANCE: f64 = 1e-11;
    let mut run =
        Run::new(Arc::new(rc_loop(vec![]).expect("the spec is valid"))).expect("the run starts");
    let e0 = run.energy().stored;
    advance(&mut run, 0.04);
    let tau: f64 = 40. * 1e-3 * 2e-3 / 3e-3;
    let decay = (-0.04 / tau).exp();
    let (v1, v2) = (value(&run, "n1.across"), value(&run, "n2.across"));
    assert!((v1 - (4. + 6. * decay)).abs() <= TOLERANCE, "{v1}");
    assert!((v2 - (4. - 3. * decay)).abs() <= TOLERANCE, "{v2}");
    // The node without storage divides the voltage in proportion to the resistances.
    let mid = value(&run, "mid.across");
    assert!(
        (mid - (v1 - 10. * (v1 - v2) / 40.)).abs() <= TOLERANCE,
        "{mid}"
    );
    assert!((value(&run, "r1.through") - value(&run, "r2.through")).abs() <= TOLERANCE);
    let energy = run.energy();
    assert!(
        (energy.dissipated - (e0 - energy.capacitor)).abs() <= TOLERANCE,
        "{energy:?}"
    );
    assert!(energy.residual.abs() <= TOLERANCE, "{energy:?}");
}

#[test]
fn an_element_that_reads_a_node_without_storage_is_an_implicit_relation() {
    let direct = json!({"id": "bad", "kind": "source", "a": "mid", "b": "ground",
                        "value": {"op": "div", "args": [{"ref": "mid.across"}, c(5., "Ω")]}});
    let error = rc_loop(vec![direct]).expect_err("the source reads mid.across");
    assert_eq!(
        error.to_string(),
        "network element bad (no source) reads mid.across: node mid has no storage, so its across value is \
         solved from linear elements and this expression would be an implicit constitutive relation"
    );
    let through_signal =
        json!({"id": "bad", "kind": "source", "a": "mid", "b": "ground", "value": {"ref": "s"}});
    let error = rc_loop(vec![through_signal]).expect_err("the source reads mid.across through s");
    assert!(
        error
            .to_string()
            .starts_with("network element bad (no source) reads mid.across through s:"),
        "{error}"
    );
}

#[test]
fn an_across_source_on_a_node_with_storage_is_rejected() {
    let source = json!({"id": "fix", "kind": "across_source", "a": "n1", "b": "ground", "value": c(5., "V")});
    let error = rc_loop(vec![source]).expect_err("n1 has storage");
    assert_eq!(
        error.to_string(),
        "network.elements[4] (no source): fix would fix the across value of node n1, which has storage \
         (derivative causality)"
    );
}

#[test]
fn a_resistor_heats_a_thermal_mass_that_cools_to_ambient_with_the_analytic_response() {
    // rk4 at h/τ = 2e-4; the bound covers rounding of temperatures of order 300 K over 2000 steps.
    const TOLERANCE: f64 = 1e-9;
    let mut run = run(json!({
        "schema": 1, "name": "heater",
        "settings": {"timestep": 0.01, "method": "rk4"},
        "network": {
            "nodes": [{"id": "ground", "domain": "electrical", "reference": true},
                      {"id": "supply", "domain": "electrical"},
                      {"id": "zero", "domain": "thermal", "reference": true},
                      {"id": "ambient", "domain": "thermal"},
                      {"id": "body", "domain": "thermal", "initial_across": c(300., "K")}],
            "elements": [
                {"id": "mains", "kind": "across_source", "a": "supply", "b": "ground", "value": c(10., "V")},
                {"id": "heater", "kind": "resistor", "a": "supply", "b": "ground", "r": c(5., "Ω"), "heat": "body"},
                {"id": "mass", "kind": "storage", "a": "body", "value": c(100., "J/K")},
                {"id": "skin", "kind": "resistor", "a": "body", "b": "ambient", "r": c(0.5, "K/W")},
                {"id": "air", "kind": "across_source", "a": "ambient", "b": "zero", "value": c(300., "K")}
            ]
        }
    }));
    advance(&mut run, 20.);
    let rise = 20. * 0.5 * (1. - (-20. / 50_f64).exp());
    let temperature = value(&run, "body.across");
    assert!(
        (temperature - (300. + rise)).abs() <= TOLERANCE,
        "{temperature}"
    );
    assert_eq!(value(&run, "heater.power"), 20.);
    let energy = run.energy();
    assert!(
        (energy.heat - 100. * rise).abs() <= 100. * TOLERANCE,
        "{energy:?}"
    );
    assert_eq!(
        energy.dissipated, 0.,
        "the heater's power stays in the network as heat"
    );
    assert!(energy.residual.abs() <= 100. * TOLERANCE, "{energy:?}");
    assert_eq!(energy.unaccounted, Vec::<String>::new());
}

#[test]
fn a_source_driven_by_another_domain_through_signals_is_listed_as_unaccounted() {
    let run = run(json!({
        "schema": 1, "name": "coupled",
        "signals": [{"id": "loss", "unit": "W",
                     "expr": {"op": "div", "args": [{"op": "mul", "args": [{"ref": "bus.across"}, {"ref": "bus.across"}]}, c(5., "Ω")]}}],
        "network": {
            "nodes": [{"id": "ground", "domain": "electrical", "reference": true},
                      {"id": "bus", "domain": "electrical", "initial_across": c(10., "V")},
                      {"id": "zero", "domain": "thermal", "reference": true},
                      {"id": "body", "domain": "thermal", "initial_across": c(300., "K")}],
            "elements": [
                {"id": "cap", "kind": "storage", "a": "bus", "value": c(1., "F")},
                {"id": "mass", "kind": "storage", "a": "body", "value": c(100., "J/K")},
                {"id": "warm", "kind": "source", "a": "zero", "b": "body", "value": {"ref": "loss"}}
            ]
        }
    }));
    assert_eq!(
        run.energy().unaccounted,
        ["warm: source driven through signals by electrical network variables"]
    );
}

/// A chamber of compliance 1e-9 m³/Pa at 1 MPa pushing a 1 kg piston of area 1e-3 m² against
/// 500 N, critically damped.
fn piston() -> Value {
    json!({
        "schema": 1, "name": "piston",
        "settings": {"timestep": 1e-4, "method": "rk4"},
        "network": {
            "nodes": [{"id": "tank", "domain": "hydraulic", "reference": true},
                      {"id": "chamber", "domain": "hydraulic", "initial_across": c(1., "MPa")},
                      {"id": "ground", "domain": "translational", "reference": true},
                      {"id": "rod", "domain": "translational"}],
            "elements": [
                {"id": "oil", "kind": "storage", "a": "chamber", "value": c(1e-9, "m^3/Pa")},
                {"id": "area", "kind": "ideal_transformer", "a": "chamber", "b": "rod", "ratio": c(1e-3, "m²")},
                {"id": "m", "kind": "storage", "a": "rod", "value": c(1., "kg")},
                {"id": "load", "kind": "source", "a": "ground", "b": "rod", "value": c(-500., "N")},
                {"id": "seal", "kind": "damper", "a": "rod", "b": "ground",
                 "damping": c(2. * 1000_f64.sqrt(), "N·s/m")}
            ]
        }
    })
}

#[test]
fn a_hydraulic_chamber_drives_a_piston_to_static_pressure_balance() {
    // The transient decays as (1 + ω·t)·e^(-ω·t) with ω = 31.6 rad/s: 1e-25 after 2 s. The
    // bound covers rounding over 20000 steps.
    const TOLERANCE: f64 = 1e-9;
    let mut run = run(piston());
    advance(&mut run, 2.);
    let pressure = value(&run, "chamber.across");
    assert!((pressure / 5e5 - 1.).abs() <= TOLERANCE, "{pressure} Pa");
    // The chamber gave up C·Δp = 5e-4 m³, which moved the piston 0.5 m.
    let travel = value(&run, "rod.position");
    assert!((travel - 0.5).abs() <= TOLERANCE, "{travel} m");
    assert!((value(&run, "area.through") - 500.).abs() <= 500. * TOLERANCE);
    let energy = run.energy();
    assert!(
        energy.residual.abs() <= TOLERANCE * energy.external_work.abs(),
        "{energy:?}"
    );
}

#[test]
fn gauge_and_absolute_hydraulic_nodes_do_not_mix() {
    let mut spec = piston();
    spec["network"]["nodes"][1]["absolute"] = json!(true);
    let orifice = json!({"id": "orifice", "kind": "resistor", "a": "chamber", "b": "tank", "r": c(1e9, "Pa·s/m^3")});
    spec["network"]["elements"]
        .as_array_mut()
        .expect("elements are a list")
        .push(orifice);
    let error = compile(spec).expect_err("the chamber is absolute and the tank gauge");
    assert_eq!(
        error.to_string(),
        "network.elements[5] (no source): orifice connects gauge and absolute hydraulic nodes"
    );
}

/// A 12 V supply driving a DC motor through 2 Ω and 1 mH; the motor constant 0.05 V·s/rad turns
/// a rotor against viscous drag. The motor node is solved by nodal analysis.
fn motor(method: &str, timestep: f64) -> Run {
    run(json!({
        "schema": 1, "name": "motor",
        "settings": {"timestep": timestep, "method": method},
        "network": {
            "nodes": [{"id": "ground", "domain": "electrical", "reference": true},
                      {"id": "supply", "domain": "electrical"},
                      {"id": "coil", "domain": "electrical"},
                      {"id": "terminal", "domain": "electrical"},
                      {"id": "frame", "domain": "rotational", "reference": true},
                      {"id": "rotor", "domain": "rotational"}],
            "elements": [
                {"id": "psu", "kind": "across_source", "a": "supply", "b": "ground", "value": c(12., "V")},
                {"id": "winding", "kind": "resistor", "a": "supply", "b": "coil", "r": c(2., "Ω")},
                {"id": "l", "kind": "inductor", "a": "coil", "b": "terminal", "inductance": c(1., "mH")},
                {"id": "kt", "kind": "gyrator", "a": "terminal", "b": "rotor", "k": c(0.05, "V·s")},
                {"id": "j", "kind": "storage", "a": "rotor", "value": c(1e-4, "kg·m²")},
                {"id": "drag", "kind": "damper", "a": "rotor", "b": "frame", "damping": c(1e-4, "N·m·s")}
            ]
        }
    }))
}

#[test]
fn a_motor_turns_its_current_into_torque_and_its_speed_into_back_emf() {
    let mut run = motor("rk4", 1e-5);
    advance(&mut run, 0.02);
    // The node equations are solved by LU factors: a few roundings of each value.
    const ROUNDING: f64 = 1e-14;
    let (current, speed) = (value(&run, "l.through"), value(&run, "rotor.across"));
    assert!((value(&run, "kt.through") / current - 1.).abs() <= ROUNDING);
    assert!((value(&run, "terminal.across") / (0.05 * speed) - 1.).abs() <= ROUNDING);
    let torque = 1e-4 * value(&run, "rotor.accel") + 1e-4 * speed;
    assert!(
        (torque / (0.05 * current) - 1.).abs() <= ROUNDING,
        "{torque} vs {}",
        0.05 * current
    );
}

#[test]
fn the_energy_residual_shrinks_with_the_order_of_each_method() {
    // Halving the step divides rk4's residual by about 16 and the trapezoid rule's by about 4;
    // 8 and 3 allow for the next terms at these steps.
    // At the coarse step, h = 0.2·L/R, the residuals relative to the supply's work are 2.6e-7
    // (rk4) and 6.7e-5 (trapezoid); the bounds are their order of magnitude, so an error in the
    // bookkeeping itself, which does not shrink with the step, fails them.
    for (method, min_ratio, bound) in [("rk4", 8., 1e-6), ("implicit_trapezoid", 3., 1e-4)] {
        let coarse = 1e-4;
        let residual = |timestep: f64| {
            let mut run = motor(method, timestep);
            advance(&mut run, 0.05);
            let energy = run.energy();
            assert!(energy.external_work > 0. && energy.dissipated > 0. && energy.inductor > 0.);
            (energy.residual / energy.external_work).abs()
        };
        let (coarse, fine) = (residual(coarse), residual(coarse / 2.));
        println!(
            "{method}: relative residual {coarse:e} at the coarse step, {fine:e} at the fine step"
        );
        assert!(coarse <= bound, "{method}: {coarse}");
        assert!(coarse / fine >= min_ratio, "{method}: {coarse} then {fine}");
    }
}

#[test]
fn an_electrical_transformer_steps_up_voltage_and_steps_down_current() {
    // The node equations are solved by LU factors: a few roundings of each value.
    const ROUNDING: f64 = 1e-14;
    let run = run(json!({
        "schema": 1, "name": "transformer",
        "network": {
            "nodes": [{"id": "ground", "domain": "electrical", "reference": true},
                      {"id": "primary", "domain": "electrical"}, {"id": "secondary", "domain": "electrical"}],
            "elements": [
                {"id": "mains", "kind": "across_source", "a": "primary", "b": "ground", "value": c(10., "V")},
                {"id": "windings", "kind": "ideal_transformer", "a": "primary", "b": "secondary", "ratio": 2},
                {"id": "load", "kind": "resistor", "a": "secondary", "b": "ground", "r": c(4., "Ω")}
            ]
        }
    }));
    let close = |id: &str, expected: f64| {
        let v = value(&run, id);
        assert!(
            (v / expected - 1.).abs() <= ROUNDING,
            "{id} = {v}, expected {expected}"
        );
    };
    close("secondary.across", 20.);
    close("load.through", 5.);
    // The secondary's 5 A enter the load; the primary supplies twice that.
    close("windings.through", 5.);
    close("mains.through", -10.);
    close("load.power", 100.);
    assert!(value(&run, "windings.power").abs() <= 100. * ROUNDING);
}

#[test]
fn independent_shunts_with_very_different_resistances_solve_together() {
    let mut run = run(json!({
        "schema": 1, "name": "independent shunts",
        "network": {
            "nodes": [{"id": "ground", "domain": "electrical", "reference": true},
                      {"id": "a", "domain": "electrical"},
                      {"id": "b", "domain": "electrical"}],
            "elements": [
                {"id": "ra", "kind": "resistor", "a": "a", "b": "ground", "r": c(0.001, "Ω")},
                {"id": "rb", "kind": "resistor", "a": "b", "b": "ground", "r": c(1e10, "Ω")},
                {"id": "ia", "kind": "source", "a": "ground", "b": "a", "value": c(1000., "A")},
                {"id": "ib", "kind": "source", "a": "ground", "b": "b", "value": c(1e-10, "A")}
            ]
        }
    }));
    run.advance_steps(1)
        .expect("the network has a unique solution");
    assert_eq!(value(&run, "a.across"), 1.);
    assert_eq!(value(&run, "b.across"), 1.);
}
