/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

// Mechanical networks: groups of ideal transformers and locks, friction, stops, reactions and
// energy.
use std::f64::consts::PI;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use golf_simulation_system::Model;
use golf_simulation_system::MonitorResult;
use golf_simulation_system::Run;
use serde_json::Value;
use serde_json::json;

const STEP: f64 = 1. / 1024.;

/// A few roundings of a sum or product of order-one terms, relative to its size.
const ROUNDING: f64 = 1e-15;

fn compile(spec: Value) -> golf_simulation_system::Result<Model> {
    Model::from_json(&spec.to_string())
}

fn run(spec: Value) -> Run {
    Run::new(Arc::new(compile(spec).expect("the spec is valid")))
}

fn advance(run: &mut Run, seconds: f64) {
    run.advance(seconds, &AtomicBool::new(false))
        .expect("the advance runs");
}

fn value(run: &Run, id: &str) -> f64 {
    run.value(id).expect("the variable exists")
}

fn monitor(run: &Run, id: &str) -> MonitorResult {
    run.monitors()
        .into_iter()
        .find(|m| m.id == id)
        .expect("the monitor exists")
}

fn c(value: f64, unit: &str) -> Value {
    json!({"c": value, "u": unit})
}

/// A rotor of inertia J driving a nut of mass m through a screw of ratio r = lead/2π.
fn screw(r: f64, nut_mass: Option<f64>) -> Run {
    let mut elements = vec![
        json!({"id": "j", "kind": "storage", "a": "rotor", "value": c(1. / 1024., "kg·m²")}),
        json!({"id": "motor", "kind": "source", "a": "frame", "b": "rotor", "value": c(0.25, "N·m")}),
        json!({"id": "screw", "kind": "ideal_transformer", "a": "rotor", "b": "nut", "ratio": c(r, "m/rad")}),
    ];
    if let Some(m) = nut_mass {
        elements.push(json!({"id": "m", "kind": "storage", "a": "nut", "value": c(m, "kg")}));
    }
    run(json!({
        "schema": 1, "name": "screw",
        "settings": {"timestep": STEP},
        "network": {
            "nodes": [{"id": "frame", "domain": "rotational", "reference": true},
                      {"id": "rotor", "domain": "rotational"},
                      {"id": "nut", "domain": "translational"}],
            "elements": elements
        }
    }))
}

#[test]
fn a_screw_converts_angle_to_travel_with_reflected_inertia_and_reaction() {
    const TORQUE: f64 = 0.25;
    const J: f64 = 1. / 1024.;
    const M: f64 = 3.;
    let r = 0.005 / (2. * PI);
    let mut run = screw(r, Some(M));
    advance(&mut run, 1.);
    let accel = TORQUE / (J + M * r * r);
    assert_eq!(value(&run, "rotor.accel"), accel);
    assert_eq!(value(&run, "nut.accel"), r * accel);
    assert_eq!(
        value(&run, "nut.position"),
        r * value(&run, "rotor.position")
    );
    assert_eq!(value(&run, "nut.across"), r * value(&run, "rotor.across"));
    // The screw pushes the nut with F = m·a and holds the rotor back with r·F.
    let force = value(&run, "screw.through");
    assert_eq!(force, M * r * accel);
    let unbalanced = TORQUE - r * force - J * accel;
    assert!(unbalanced.abs() <= ROUNDING * TORQUE, "{unbalanced}");
}

#[test]
fn a_node_without_storage_is_accepted_when_a_transformer_joins_it_to_storage() {
    let r = 0.01;
    let mut run = screw(r, None);
    advance(&mut run, 0.5);
    assert_eq!(value(&run, "rotor.accel"), 256.);
    assert_eq!(value(&run, "screw.through"), 0.);
    assert_eq!(
        value(&run, "nut.position"),
        r * value(&run, "rotor.position")
    );
}

#[test]
fn a_mechanical_node_without_storage_is_rejected_by_name() {
    let error = compile(json!({
        "schema": 1, "name": "massless",
        "network": {
            "nodes": [{"id": "frame", "domain": "rotational", "reference": true},
                      {"id": "rotor", "domain": "rotational"},
                      {"id": "shaft", "domain": "rotational"}],
            "elements": [{"id": "j", "kind": "storage", "a": "rotor", "value": c(1., "kg·m²")},
                         {"id": "twist", "kind": "spring_damper", "a": "rotor", "b": "shaft",
                          "stiffness": c(100., "N·m/rad")}]
        }
    }))
    .expect_err("the shaft has no storage");
    assert_eq!(
        error.to_string(),
        "network node shaft (no source): mechanical node shaft has no storage and no ideal transformer joins \
         it to a node with storage (massless node)"
    );
}

/// Three gears on shafts a, b and c, joined in a loop by three ideal transformers.
fn gear_loop(ratio_ac: f64) -> golf_simulation_system::Result<Model> {
    let gear = |id: &str, a: &str, b: &str, r: f64| json!({"id": id, "kind": "ideal_transformer", "a": a, "b": b, "ratio": r});
    compile(json!({
        "schema": 1, "name": "gears",
        "settings": {"timestep": STEP},
        "network": {
            "nodes": [{"id": "frame", "domain": "rotational", "reference": true},
                      {"id": "a", "domain": "rotational"}, {"id": "b", "domain": "rotational"},
                      {"id": "c", "domain": "rotational"}],
            "elements": [
                {"id": "ja", "kind": "storage", "a": "a", "value": c(1., "kg·m²")},
                {"id": "jb", "kind": "storage", "a": "b", "value": c(0.5, "kg·m²")},
                {"id": "jc", "kind": "storage", "a": "c", "value": c(0.25, "kg·m²")},
                {"id": "drive", "kind": "source", "a": "frame", "b": "a", "value": c(19., "N·m")},
                gear("g_ab", "a", "b", 2.), gear("g_bc", "b", "c", 3.), gear("g_ac", "a", "c", ratio_ac)
            ]
        }
    }))
}

#[test]
fn a_consistent_loop_of_transformers_is_accepted_and_reported_once() {
    let mut run = Run::new(Arc::new(gear_loop(6.).expect("the loop is consistent")));
    assert_eq!(
        run.diagnostics().redundant_constraints,
        ["g_ab -> g_ac -> g_bc"]
    );
    advance(&mut run, 0.25);
    // Reflected inertia 1 + 0.5·2² + 0.25·6² = 12, so the drive's 19 N·m gives 19/12.
    let accel = 19. / 12.;
    assert_eq!(value(&run, "a.accel"), accel);
    assert_eq!(value(&run, "b.accel"), 2. * accel);
    assert_eq!(value(&run, "c.accel"), 6. * accel);
    assert_eq!(
        value(&run, "g_bc.through"),
        0.,
        "the redundant constraint carries no reaction"
    );
    assert_eq!(
        value(&run, "g_ac.through"),
        0.25 * 6. * accel,
        "c's inertia times its acceleration"
    );
}

#[test]
fn an_inconsistent_loop_of_transformers_is_rejected_with_its_elements() {
    let error = gear_loop(5.).expect_err("2·3 is not 5");
    assert_eq!(
        error.to_string(),
        "network (no source): constraint loop g_ab -> g_ac -> g_bc is inconsistent: its ratios do not multiply to 1"
    );
}

/// A rotor and a carriage joined by a belt of stiffness k through a pulley of radius r.
fn compliant(damping: f64) -> Run {
    run(json!({
        "schema": 1, "name": "compliant",
        "settings": {"timestep": 1e-5, "method": "rk4"},
        "network": {
            "nodes": [{"id": "frame", "domain": "rotational", "reference": true},
                      {"id": "rotor", "domain": "rotational"},
                      {"id": "carriage", "domain": "translational", "initial_position": c(1., "mm")}],
            "elements": [
                {"id": "j", "kind": "storage", "a": "rotor", "value": c(1e-4, "kg·m²")},
                {"id": "m", "kind": "storage", "a": "carriage", "value": c(2., "kg")},
                {"id": "belt", "kind": "spring_damper", "a": "rotor", "b": "carriage", "ra": c(0.01, "m/rad"),
                 "stiffness": c(1e5, "N/m"), "damping": c(damping, "N·s/m")}
            ]
        },
        "monitors": [{"id": "falls", "kind": "crossings", "direction": "falling", "expr": {"ref": "belt.through"}}]
    }))
}

#[test]
fn a_compliant_transmission_rings_at_its_two_mass_frequency() {
    // With rk4 at ω·h = 0.004 the phase error is about (ω·h)⁵/120 per step, 5e-10 over the run,
    // and the linear interpolation of a crossing is exact to third order at a zero of a sine.
    const FREQUENCY_TOLERANCE: f64 = 1e-8;
    // rk4's amplitude factor is 1 − (ω·h)⁶/144 per step: 1e-12 over the run, plus rounding.
    const ENERGY_TOLERANCE: f64 = 1e-10;
    let mut run = compliant(0.);
    let start = run.energy();
    advance(&mut run, 0.5);
    let (k, m, j, r): (f64, f64, f64, f64) = (1e5, 2., 1e-4, 0.01);
    let expected = (k * (1. / m + r * r / j)).sqrt() / (2. * PI);
    let times = monitor(&run, "falls").times;
    let periods = (times.len() - 1) as f64;
    let measured = periods / (times[times.len() - 1] - times[0]);
    assert!(
        ((measured - expected) / expected).abs() <= FREQUENCY_TOLERANCE,
        "{measured} Hz, expected {expected} Hz"
    );
    let end = run.energy();
    assert!(
        ((end.stored - start.stored) / start.stored).abs() <= ENERGY_TOLERANCE,
        "{start:?} then {end:?}"
    );
    assert_eq!(end.dissipated, 0.);
}

#[test]
fn a_rotor_turns_through_many_revolutions_under_constant_torque() {
    // Semi-implicit Euler: ω_n = n/16 and θ_n = n(n+1)/32768, exact in binary arithmetic.
    let mut run = run(json!({
        "schema": 1, "name": "spin",
        "settings": {"timestep": STEP},
        "network": {
            "nodes": [{"id": "frame", "domain": "rotational", "reference": true}, {"id": "rotor", "domain": "rotational"}],
            "elements": [{"id": "j", "kind": "storage", "a": "rotor", "value": c(0.0625, "kg·m²")},
                         {"id": "motor", "kind": "source", "a": "frame", "b": "rotor", "value": c(4., "N·m")}]
        }
    }));
    advance(&mut run, 10.);
    assert_eq!(value(&run, "rotor.accel"), 64.);
    assert_eq!(value(&run, "rotor.across"), 640.);
    assert_eq!(value(&run, "rotor.position"), 3200.3125);
    assert!(
        value(&run, "rotor.position") / (2. * PI) > 509.,
        "the angle is not wrapped"
    );
}

/// A 1 kg block on the ground with elasto-plastic friction of limit 10 N, pushed by `push`.
fn block(push: Value, seconds: f64) -> Run {
    let mut run = run(json!({
        "schema": 1, "name": "block",
        "settings": {"timestep": 1. / 16384.},
        "network": {
            "nodes": [{"id": "ground", "domain": "translational", "reference": true},
                      {"id": "body", "domain": "translational"}],
            "elements": [
                {"id": "m", "kind": "storage", "a": "body", "value": c(1., "kg")},
                {"id": "push", "kind": "source", "a": "ground", "b": "body", "value": push},
                {"id": "rub", "kind": "friction", "a": "body", "b": "ground", "limit": c(10., "N"),
                 "z_max": c(10., "µm"), "damping": c(2000., "N·s/m")}
            ]
        },
        "monitors": [
            {"id": "most", "kind": "max", "expr": {"ref": "rub.through"}},
            {"id": "least", "kind": "min", "expr": {"ref": "rub.through"}},
            {"id": "fastest", "kind": "max", "expr": {"ref": "body.across"}},
            {"id": "slowest", "kind": "min", "expr": {"ref": "body.across"}},
            {"id": "sticks", "kind": "crossings", "direction": "falling",
             "expr": {"op": "sub", "args": [{"ref": "rub.slip"}, 0.5]}}
        ]
    }));
    advance(&mut run, seconds);
    run
}

#[test]
fn friction_holds_a_force_below_its_limit() {
    // The presliding spring and its critical damping settle as e^(-1000 t); after 1 s only the
    // rounding of k·z remains.
    let run = block(c(5., "N"), 1.);
    assert!(
        (value(&run, "rub.through") - 5.).abs() <= 5. * ROUNDING * 10.,
        "{}",
        value(&run, "rub.through")
    );
    assert_eq!(value(&run, "rub.slip"), 0.);
    assert!(
        value(&run, "body.position").abs() <= 1e-5,
        "presliding stays within z_max"
    );
}

#[test]
fn friction_slides_at_its_limit_above_it() {
    let run = block(c(15., "N"), 1.);
    assert_eq!(value(&run, "rub.through"), 10.);
    assert_eq!(value(&run, "body.accel"), 5.);
    assert_eq!(value(&run, "rub.slip"), 1.);
    assert_eq!(value(&run, "rub.z"), 10. * 1e-6, "z_max in m");
    let energy = run.energy();
    assert!(energy.dissipated > 0. && energy.friction > 0.);
}

#[test]
fn friction_sticks_and_slips_both_ways_under_a_reversing_force() {
    let push = json!({"op": "mul", "args": [c(15., "N"),
        {"op": "sin", "args": [{"op": "mul", "args": [c(2. * PI, "1/s"), {"ref": "time"}]}]}]});
    let run = block(push, 2.);
    assert_eq!(monitor(&run, "most").value, Some(10.));
    assert_eq!(monitor(&run, "least").value, Some(-10.));
    assert!(monitor(&run, "fastest").value.is_some_and(|v| v > 0.));
    assert!(monitor(&run, "slowest").value.is_some_and(|v| v < 0.));
    // Two slides a cycle, each ending when the block reverses and the presliding spring holds;
    // the first starts at 0.12 s, so three have ended by 2 s.
    let sticks = monitor(&run, "sticks").times;
    assert_eq!(sticks.len(), 3, "{sticks:?}");
}

/// Two blocks, a clutch lock between them engaged at 0.25 s and released at 0.5 s, and a
/// constant force of 0.75 N on the second.
fn clutch() -> Run {
    run(json!({
        "schema": 1, "name": "clutch",
        "settings": {"timestep": STEP},
        "network": {
            "nodes": [{"id": "ground", "domain": "translational", "reference": true},
                      {"id": "one", "domain": "translational", "initial_across": c(2., "m/s")},
                      {"id": "two", "domain": "translational", "initial_across": c(-1., "m/s"),
                       "initial_position": c(1., "m")}],
            "elements": [
                {"id": "m1", "kind": "storage", "a": "one", "value": c(1., "kg")},
                {"id": "m2", "kind": "storage", "a": "two", "value": c(3., "kg")},
                {"id": "push", "kind": "source", "a": "ground", "b": "two", "value": c(0.75, "N")},
                {"id": "clutch", "kind": "lock", "a": "one", "b": "two"}
            ]
        },
        "timed_events": [{"id": "engage", "time": 0.25, "actions": [{"enable": "clutch"}]},
                         {"id": "release", "time": 0.5, "actions": [{"disable": "clutch"}]}]
    }))
}

#[test]
fn a_lock_conserves_momentum_logs_the_energy_lost_and_releases_without_a_jump() {
    let mut run = clutch();
    advance(&mut run, 0.25);
    let (v1, v2) = (value(&run, "one.across"), value(&run, "two.across"));
    assert_eq!((v1, v2), (2., -0.9375));
    advance(&mut run, STEP);
    // Momentum 2 − 3·0.9375 shared by 4 kg; the loss is the kinetic energy of the relative motion.
    let common = (2. - 3. * 0.9375) / 4.;
    let lost = 0.5 * 4. + 0.5 * 3. * 0.9375 * 0.9375 - 0.5 * 4. * common * common;
    assert_eq!(run.events()[0].actions[0].value, Some(lost));
    assert_eq!(run.energy().event_dissipation, lost);
    let gap = value(&run, "two.position") - value(&run, "one.position");
    advance(&mut run, 0.25 - STEP);
    assert_eq!(
        value(&run, "two.position") - value(&run, "one.position"),
        gap
    );
    // Locked: 0.75 N accelerates 4 kg; the lock pulls the first block with 1 kg × that.
    assert_eq!(value(&run, "one.accel"), 0.1875);
    assert_eq!(value(&run, "two.accel"), 0.1875);
    assert_eq!(value(&run, "clutch.through"), -0.1875);
    let at_release = value(&run, "one.across");
    assert_eq!(at_release, value(&run, "two.across"));
    advance(&mut run, 0.25);
    assert_eq!(value(&run, "one.across"), at_release);
    assert_eq!(value(&run, "two.across"), at_release + 0.25 * 0.25);
    assert_eq!(value(&run, "clutch.through"), 0.);
}

#[test]
fn a_checkpoint_taken_while_locked_continues_bit_for_bit() {
    let mut run = clutch();
    advance(&mut run, 0.375);
    let checkpoint = run.checkpoint().expect("the checkpoint is taken");
    advance(&mut run, 0.375);
    let mut again = clutch();
    again.restore(&checkpoint).expect("the checkpoint restores");
    advance(&mut again, 0.375);
    for id in ["one.position", "two.position", "one.across", "two.across"] {
        assert_eq!(
            value(&run, id).to_bits(),
            value(&again, id).to_bits(),
            "{id}"
        );
    }
    assert_eq!(run.energy(), again.energy());
}

#[test]
fn a_brake_lock_to_the_frame_stops_and_holds_a_body_then_releases_it() {
    let mut run = run(json!({
        "schema": 1, "name": "brake",
        "settings": {"timestep": STEP},
        "network": {
            "nodes": [{"id": "ground", "domain": "translational", "reference": true},
                      {"id": "body", "domain": "translational", "initial_across": c(3., "m/s")}],
            "elements": [
                {"id": "m", "kind": "storage", "a": "body", "value": c(2., "kg")},
                {"id": "push", "kind": "source", "a": "ground", "b": "body", "value": c(1., "N")},
                {"id": "brake", "kind": "lock", "a": "body", "b": "ground"}
            ]
        },
        "timed_events": [{"id": "on", "time": 0.5, "actions": [{"enable": "brake"}]},
                         {"id": "off", "time": 1, "actions": [{"disable": "brake"}]}]
    }));
    advance(&mut run, 0.5);
    let speed = value(&run, "body.across");
    assert_eq!(speed, 3.25);
    advance(&mut run, 0.25);
    assert_eq!(run.energy().event_dissipation, 0.5 * 2. * speed * speed);
    assert_eq!(value(&run, "body.across"), 0.);
    assert_eq!(value(&run, "brake.through"), 1., "the brake holds the push");
    let held = value(&run, "body.position");
    advance(&mut run, 0.25);
    assert_eq!(value(&run, "body.position"), held);
    advance(&mut run, 0.5);
    assert_eq!(value(&run, "body.accel"), 0.5);
    assert_eq!(value(&run, "body.across"), 0.25);
}

#[test]
fn a_lock_enabled_at_reset_starts_with_its_velocities_projected() {
    let mut run = run(json!({
        "schema": 1, "name": "held",
        "settings": {"timestep": STEP},
        "network": {
            "nodes": [{"id": "ground", "domain": "translational", "reference": true},
                      {"id": "one", "domain": "translational", "initial_across": c(1., "m/s")},
                      {"id": "two", "domain": "translational"}],
            "elements": [
                {"id": "m1", "kind": "storage", "a": "one", "value": c(1., "kg")},
                {"id": "m2", "kind": "storage", "a": "two", "value": c(1., "kg")},
                {"id": "clutch", "kind": "lock", "a": "one", "b": "two", "enabled": true}
            ]
        }
    }));
    assert_eq!(
        (value(&run, "one.across"), value(&run, "two.across")),
        (0.5, 0.5)
    );
    advance(&mut run, 0.5);
    assert_eq!(value(&run, "two.position"), 0.25);
}

/// A 1 kg mass moving at 1 m/s from 10 mm below a stop at 0 with stiffness 1e6 N/m.
fn impact(zeta: f64) -> Run {
    let damping = 2. * zeta * 1000.;
    let mut run = run(json!({
        "schema": 1, "name": "impact",
        "settings": {"timestep": 1e-6, "method": "rk4"},
        "network": {
            "nodes": [{"id": "ground", "domain": "translational", "reference": true},
                      {"id": "body", "domain": "translational", "initial_position": c(-10., "mm"),
                       "initial_across": c(1., "m/s")}],
            "elements": [
                {"id": "m", "kind": "storage", "a": "body", "value": c(1., "kg")},
                {"id": "end", "kind": "stop", "a": "body", "lo": c(-1., "m"), "hi": c(0., "m"),
                 "k": c(1e6, "N/m"), "c": c(damping, "N·s/m")}
            ]
        },
        "monitors": [{"id": "deepest", "kind": "max", "expr": {"ref": "end.penetration"}}],
        "events": [{"id": "touch", "guard": {"ref": "body.position"}, "direction": "rising",
                    "actions": [{"log": "contact"}]}]
    }));
    advance(&mut run, 0.02);
    run
}

/// Rebound speed over impact speed and the deepest penetration per unit impact speed of a
/// Kelvin-Voigt contact that only pushes, with natural frequency 1000 rad/s.
fn kelvin_voigt(zeta: f64) -> (f64, f64) {
    let s = (1. - zeta * zeta).sqrt();
    let release = PI - (2. * zeta * s / (1. - 2. * zeta * zeta)).atan();
    let restitution =
        (-zeta * release / s).exp() * (release.cos() - zeta / s * release.sin()).abs();
    let deepest = (s / zeta).atan();
    let depth = (-zeta * deepest / s).exp() * deepest.sin() / (1000. * s);
    (restitution, depth)
}

#[test]
fn a_stop_rebounds_with_the_restitution_of_its_contact_law_and_reports_penetration() {
    // rk4 at ω·h = 0.001. An event puts the contact, where the damping force jumps, on a step
    // boundary; at release the force reaches zero continuously and its kink costs O(h²). The
    // deepest penetration is sampled at steps: ½(ω·h)² relative.
    const TOLERANCE: f64 = 1e-6;
    for zeta in [1e-9, 0.1] {
        let run = impact(zeta);
        let (restitution, depth) = kelvin_voigt(zeta);
        let rebound = -value(&run, "body.across");
        assert!(
            (rebound - restitution).abs() <= TOLERANCE,
            "ζ = {zeta}: {rebound} vs {restitution}"
        );
        let deepest = monitor(&run, "deepest")
            .value
            .expect("the stop was reached");
        assert!(
            (deepest / depth - 1.).abs() <= TOLERANCE,
            "ζ = {zeta}: {deepest} vs {depth}"
        );
        assert_eq!(value(&run, "end.penetration"), 0.);
        let energy = run.energy();
        let lost = 0.5 * (1. - rebound * rebound);
        assert!((energy.dissipated - lost).abs() <= TOLERANCE, "{energy:?}");
        assert!(energy.residual.abs() <= TOLERANCE, "{energy:?}");
    }
}

#[test]
fn the_operating_point_report_says_friction_states_were_held() {
    let run = block(c(5., "N"), 0.1);
    let op = run
        .operating_point(
            &serde_json::from_value(json!({"free": ["body.across"], "balance": ["body.position"]}))
                .expect("the spec parses"),
        )
        .expect("the operating point solves");
    assert_eq!(
        op.notes,
        [
            "friction presliding states rub.z are held at their current values; the result depends on the loading history"
        ]
    );
}

#[test]
fn a_grounded_lock_takes_the_load_on_its_own_node_regardless_of_node_order() {
    for nodes in [["a", "b"], ["b", "a"]] {
        let mut run = run(json!({
            "schema": 1, "name": "grounded transformer",
            "network": {
                "nodes": [{"id": "ground", "domain": "translational", "reference": true},
                          {"id": nodes[0], "domain": "translational"},
                          {"id": nodes[1], "domain": "translational"}],
                "elements": [
                    {"id": "ma", "kind": "storage", "a": "a", "value": c(1., "kg")},
                    {"id": "mb", "kind": "storage", "a": "b", "value": c(1., "kg")},
                    {"id": "gear", "kind": "ideal_transformer", "a": "a", "b": "b", "ratio": 2},
                    {"id": "hold", "kind": "lock", "a": "b", "b": "ground", "enabled": true},
                    {"id": "drive", "kind": "source", "a": "ground", "b": "b", "value": c(8., "N")}
                ]
            }
        }));
        run.advance_steps(1).expect("the step runs");
        assert_eq!(value(&run, "gear.through"), 0.);
        assert_eq!(value(&run, "hold.through"), 8.);
        assert_eq!(value(&run, "a.accel"), 0.);
        assert_eq!(value(&run, "b.accel"), 0.);
    }
}

#[test]
fn presliding_and_penetration_have_the_unit_of_their_displacement() {
    let model = compile(json!({
        "schema": 1, "name": "units",
        "network": {
            "nodes": [{"id": "ground", "domain": "translational", "reference": true},
                      {"id": "body", "domain": "translational"},
                      {"id": "frame", "domain": "rotational", "reference": true},
                      {"id": "rotor", "domain": "rotational"}],
            "elements": [
                {"id": "m", "kind": "storage", "a": "body", "value": c(1., "kg")},
                {"id": "rub", "kind": "friction", "a": "body", "b": "ground", "limit": c(10., "N"),
                 "z_max": c(10., "µm")},
                {"id": "end", "kind": "stop", "a": "body", "lo": c(-1., "m"), "hi": c(0., "m"),
                 "k": c(1e6, "N/m"), "c": c(0., "N·s/m")},
                {"id": "j", "kind": "storage", "a": "rotor", "value": c(1., "kg·m²")},
                {"id": "brake", "kind": "friction", "a": "rotor", "b": "frame",
                 "limit": c(1., "N·m"), "z_max": c(1e-3, "rad")},
                {"id": "limit", "kind": "stop", "a": "rotor", "lo": c(-1., "rad"),
                 "hi": c(1., "rad"), "k": c(1e3, "N·m/rad"), "c": c(0., "N·m·s/rad")}
            ]
        }
    }))
    .expect("the spec is valid");
    let unit = |id: &str| {
        let variables = &model.metadata().variables;
        let variable = variables.iter().find(|v| v.id == id);
        variable.expect("the variable exists").unit.clone()
    };
    assert_eq!(unit("rub.z"), "m");
    assert_eq!(unit("end.penetration"), "m");
    assert_eq!(unit("brake.z"), "rad");
    assert_eq!(unit("limit.penetration"), "rad");
}
