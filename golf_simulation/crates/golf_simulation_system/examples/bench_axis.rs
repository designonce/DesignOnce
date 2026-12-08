/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! Times a model the size of three router axes: a PID position loop with an integrator, a
//! pull-out torque limit, a driver that trips on bus undervoltage, a rotor with detent friction,
//! a compliant belt with load-dependent friction, a carriage with friction and gravity, and a
//! capacitor bus fed by a supply that cannot sink. Prints microseconds per step.

use std::f64::consts::PI;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use golf_simulation_system::Model;
use golf_simulation_system::Run;
use serde_json::Value;
use serde_json::json;

const SECONDS: f64 = 10.;
const TIMESTEP: f64 = 1e-4;
const EXTRA_SIGNALS: usize = 12;

fn c(value: f64, unit: &str) -> Value {
    json!({"c": value, "u": unit})
}

fn r(id: &str) -> Value {
    json!({"ref": id})
}

fn op(name: &str, args: Vec<Value>) -> Value {
    json!({"op": name, "args": args})
}

/// Parameters, signals, states, nodes, elements, events and monitors of one axis.
#[derive(Default)]
struct Parts {
    parameters: Vec<Value>,
    signals: Vec<Value>,
    states: Vec<Value>,
    modes: Vec<Value>,
    nodes: Vec<Value>,
    elements: Vec<Value>,
    events: Vec<Value>,
    monitors: Vec<Value>,
}

fn axis(parts: &mut Parts, name: &str, gravity: f64, phase: f64) {
    let id = |s: &str| format!("{name}.{s}");
    let p = |parts: &mut Parts, s: &str, unit: &str, value: f64| {
        parts
            .parameters
            .push(json!({"id": id(s), "unit": unit, "value": value, "component": name}));
    };
    // Torque per metre of error: about 20 Hz bandwidth on 25 kg reflected to the pulley.
    p(parts, "kp", "N", 3.9e3);
    p(parts, "ki", "N/s", 4.9e4);
    p(parts, "kd", "N·s", 44.);
    p(parts, "r", "m/rad", 0.01);
    p(parts, "eta", "1", 0.9);
    let signal = |parts: &mut Parts, s: &str, unit: &str, expr: Value| {
        parts
            .signals
            .push(json!({"id": id(s), "unit": unit, "expr": expr, "component": name}));
    };
    let omega = c(2. * PI * 0.5, "1/s");
    let angle = op(
        "add",
        vec![op("mul", vec![omega.clone(), r("time")]), json!(phase)],
    );
    signal(
        parts,
        "ref",
        "m",
        op("mul", vec![c(0.1, "m"), op("sin", vec![angle.clone()])]),
    );
    signal(
        parts,
        "vref",
        "m/s",
        op(
            "mul",
            vec![op("mul", vec![c(0.1, "m"), omega]), op("cos", vec![angle])],
        ),
    );
    signal(
        parts,
        "e",
        "m",
        op("sub", vec![r(&id("ref")), r(&id("carriage.position"))]),
    );
    signal(
        parts,
        "ev",
        "m/s",
        op("sub", vec![r(&id("vref")), r(&id("carriage.across"))]),
    );
    let pid = op(
        "add",
        vec![
            op("mul", vec![r(&id("kp")), r(&id("e"))]),
            op("mul", vec![r(&id("ki")), r(&id("ie"))]),
            op("mul", vec![r(&id("kd")), r(&id("ev"))]),
        ],
    );
    signal(parts, "cmd", "N·m", pid);
    signal(
        parts,
        "pullout",
        "N·m",
        json!({"op": "lookup", "table": "pullout", "abs": true, "args": [r(&id("rotor.across"))]}),
    );
    let limit = r(&id("pullout"));
    signal(
        parts,
        "sat",
        "N·m",
        op(
            "clamp",
            vec![r(&id("cmd")), op("neg", vec![limit.clone()]), limit],
        ),
    );
    signal(
        parts,
        "torque",
        "N·m",
        op(
            "select",
            vec![r(&id("drv_on")), r(&id("sat")), c(0., "N·m")],
        ),
    );
    signal(
        parts,
        "shaft",
        "W",
        op("mul", vec![r(&id("torque")), r(&id("rotor.across"))]),
    );
    let volts = op("max", vec![r(&id("bus.across")), c(5., "V")]);
    signal(parts, "draw", "A", op("div", vec![r(&id("shaft")), volts]));
    let supply = op(
        "div",
        vec![
            op("sub", vec![c(48., "V"), r(&id("bus.across"))]),
            c(0.1, "Ω"),
        ],
    );
    signal(
        parts,
        "feed",
        "A",
        op("mul", vec![r("mains"), op("max", vec![c(0., "A"), supply])]),
    );
    for i in 0..EXTRA_SIGNALS {
        let previous = if i == 0 {
            r(&id("e"))
        } else {
            r(&id(&format!("aux{}", i - 1)))
        };
        let mix = op(
            "add",
            vec![
                op("mul", vec![json!(0.5), previous]),
                op("mul", vec![c(1e-3, "s"), r(&id("ev"))]),
            ],
        );
        let squashed = op("tanh", vec![op("div", vec![mix, c(1., "m")])]);
        signal(
            parts,
            &format!("aux{i}"),
            "m",
            op("mul", vec![squashed, c(1., "m")]),
        );
    }
    parts.states.push(json!({
        "id": id("ie"), "unit": "m·s", "initial": c(0., "m·s"), "derivative": r(&id("e")),
        "min": c(-1e-4, "m·s"), "max": c(1e-4, "m·s"), "component": name
    }));
    parts
        .modes
        .push(json!({"id": id("drv_on"), "initial": true}));
    parts.events.push(json!({
        "id": id("trip"), "guard": op("sub", vec![c(20., "V"), r(&id("bus.across"))]), "direction": "rising",
        "actions": [{"set_mode": id("drv_on"), "value": false}, {"log": format!("{name} bus undervoltage")}]
    }));
    parts.nodes.extend([
        json!({"id": id("rotor"), "domain": "rotational", "component": name}),
        json!({"id": id("carriage"), "domain": "translational", "component": name}),
        json!({"id": id("bus"), "domain": "electrical", "initial_across": c(48., "V"), "component": name}),
    ]);
    let element = |parts: &mut Parts, mut e: Value| {
        e["component"] = json!(name);
        parts.elements.push(e);
    };
    element(
        parts,
        json!({"id": id("j"), "kind": "storage", "a": id("rotor"), "value": c(5e-4, "kg·m²")}),
    );
    element(
        parts,
        json!({"id": id("motor"), "kind": "source", "a": "frame", "b": id("rotor"), "value": r(&id("torque"))}),
    );
    element(
        parts,
        json!({"id": id("detent"), "kind": "friction", "a": id("rotor"), "b": "frame",
        "limit": c(0.02, "N·m"), "z_max": c(1e-3, "rad"), "damping": c(0.02, "N·m·s/rad")}),
    );
    let k_belt: f64 = 3.55e7;
    element(
        parts,
        json!({"id": id("belt"), "kind": "spring_damper", "a": id("rotor"), "b": id("carriage"),
        "ra": r(&id("r")), "stiffness": c(k_belt, "N/m"),
        "damping": c(2. * 0.05 * (k_belt * 25.).sqrt(), "N·s/m")}),
    );
    let efficiency_loss = op(
        "sub",
        vec![op("div", vec![json!(1), r(&id("eta"))]), json!(1)],
    );
    let belt_torque = op(
        "mul",
        vec![op("abs", vec![r(&id("belt.through"))]), r(&id("r"))],
    );
    element(
        parts,
        json!({"id": id("mesh"), "kind": "friction", "a": id("rotor"), "b": "frame",
        "limit": op("add", vec![op("mul", vec![belt_torque, efficiency_loss]), c(1e-3, "N·m")]),
        "z_max": c(1e-3, "rad"), "damping": c(0.01, "N·m·s/rad")}),
    );
    element(
        parts,
        json!({"id": id("m"), "kind": "storage", "a": id("carriage"), "value": c(20., "kg")}),
    );
    element(
        parts,
        json!({"id": id("guide"), "kind": "friction", "a": id("carriage"), "b": "ground",
        "limit": c(20., "N"), "z_max": c(10., "µm"), "damping": c(4e3, "N·s/m"), "viscous": c(5., "N·s/m")}),
    );
    element(
        parts,
        json!({"id": id("weight"), "kind": "source", "a": "ground", "b": id("carriage"),
        "value": c(-20. * 9.81 * gravity, "N")}),
    );
    element(
        parts,
        json!({"id": id("cap"), "kind": "storage", "a": id("bus"), "value": c(4.7e-3, "F")}),
    );
    element(
        parts,
        json!({"id": id("drive"), "kind": "source", "a": id("bus"), "b": "gnd", "value": r(&id("draw"))}),
    );
    element(
        parts,
        json!({"id": id("psu"), "kind": "source", "a": "gnd", "b": id("bus"), "value": r(&id("feed"))}),
    );
    parts.monitors.extend([
        json!({"id": id("contour"), "kind": "max", "expr": op("abs", vec![r(&id("e"))]), "unit": "µm",
               "when": op("and", vec![r(&id("drv_on")), op("gt", vec![r("time"), c(1., "s")])])}),
        json!({"id": id("power"), "kind": "mean", "expr": r(&id("shaft"))}),
        json!({"id": id("lowest_bus"), "kind": "min", "expr": r(&id("bus.across"))}),
    ]);
}

fn spec() -> Value {
    let mut parts = Parts::default();
    for (name, gravity, phase) in [("X", 0., 0.), ("Y", 0., 1.), ("Z", 1., 2.)] {
        axis(&mut parts, name, gravity, phase);
    }
    let mut nodes = vec![
        json!({"id": "frame", "domain": "rotational", "reference": true}),
        json!({"id": "ground", "domain": "translational", "reference": true}),
        json!({"id": "gnd", "domain": "electrical", "reference": true}),
    ];
    nodes.extend(parts.nodes);
    json!({
        "schema": 1, "name": "bench_axis",
        "settings": {"timestep": TIMESTEP, "method": "semi_implicit_euler"},
        "parameters": parts.parameters,
        "tables": [{"id": "pullout", "x_unit": "rpm", "y_unit": "N·m", "x": [0, 1000, 3000, 6000],
                    "y": [3, 3, 1.5, 0.6], "extrapolate": "constant_power"}],
        "inputs": [{"id": "mains", "unit": "1", "value": 1}],
        "signals": parts.signals,
        "states": parts.states,
        "modes": parts.modes,
        "events": parts.events,
        "timed_events": [{"id": "mains_fail", "time": 9.5, "actions": [{"set_input": "mains", "value": 0}]}],
        "network": {"nodes": nodes, "elements": parts.elements},
        "monitors": parts.monitors
    })
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let model = Arc::new(Model::from_json(&spec().to_string())?);
    let mut run = Run::new(model.clone())?;
    let start = Instant::now();
    let progress = run.advance(SECONDS, &AtomicBool::new(false))?;
    let elapsed = start.elapsed().as_secs_f64();
    let micros = elapsed * 1e6 / progress.steps as f64;
    println!(
        "{} signals, {} states, {} network elements",
        model.spec().signals.len(),
        model
            .metadata()
            .variables
            .iter()
            .filter(|v| v.kind == golf_simulation_system::VarKind::State)
            .count(),
        model.spec().network.elements.len()
    );
    println!(
        "{} steps in {elapsed:.3} s: {micros:.2} µs per step",
        progress.steps
    );
    for m in run.monitors() {
        println!("{} = {:?} {}", m.id, m.value, m.unit);
    }
    for e in run.events() {
        println!("event {} at {:.4} s", e.id, e.time);
    }
    let energy = run.energy();
    println!(
        "energy: stored {:.3} J, external {:.3} J, dissipated {:.3} J, residual {:.3e} J; unaccounted: {}",
        energy.stored,
        energy.external_work,
        energy.dissipated,
        energy.residual,
        energy.unaccounted.join("; ")
    );
    Ok(())
}
