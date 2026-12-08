# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Friction and brakes.

- `block(push)`: a 1 kg block on the ground with friction limit 10 N. Pushed by 5 N it holds; by
  15 N it slides at (15 − 10)/1 = 5 m/s².
- `spindle(kind)`: a rotor of 0.01 kg·m² turning at 100 rad/s. A command at 0.2 s applies a brake
  0.05 s later. A friction brake of 2 N·m stops it at 200 rad/s² (stopped at 0.75 s) and then
  holds it; a lock stops it at once and logs the kinetic energy it took, ½·J·ω² = 50 J.
"""

from golf_py.system import Brake, CurrentSource, Friction, Inertia, Mass, System, q, set_input

COMMAND_TIME, BRAKE_DELAY = 0.2, 0.05
J, SPEED, TORQUE = 0.01, 100.0, 2.0


def block(push, method="semi_implicit_euler", timestep=1e-4):
    s = System("block", timestep=timestep, method=method)
    body = Mass(s, "block", q(1, "kg"))
    CurrentSource(s, "push", body.node, q(push, "N"))
    guide = Friction(s, "guide", body.node, limit=q(10, "N"), z_max=q(10, "µm"), damping=q(4e3, "N·s/m"))
    return s, body, guide


def spindle(kind="friction", method="semi_implicit_euler", timestep=1e-4):
    s = System("spindle", timestep=timestep, method=method)
    rotor = Inertia(s, "rotor", q(J, "kg·m²"), speed=q(SPEED, "rad/s"))
    command = s.input("brake_command", 0, "1")
    s.at("press", COMMAND_TIME, [set_input(command, 1)])
    brake = Brake(
        s,
        "brake",
        rotor.node,
        command,
        torque=q(TORQUE, "N·m") if kind == "friction" else None,
        delay=BRAKE_DELAY,
        kind=kind,
        z_max=q(1e-4, "rad") if kind == "friction" else None,
    )
    s.monitor("stopped_at", "first_true_time", (rotor.node.across <= q(1e-6, "rad/s")))
    return s, rotor, brake


def main():
    for push in (5, 15):
        s, body, guide = block(push)
        run = s.compile().run()
        run.advance(1.0)
        print(f"push {push} N: v = {run.value(body.node.across):.6f} m/s, slip = {run.value(guide.slip)}")
    for kind in ("friction", "lock"):
        s, rotor, brake = spindle(kind)
        run = s.compile().run()
        run.advance(1.0)
        print(kind, run.monitors()["stopped_at"]["value"], "s;", [(e["id"], e["time"]) for e in run.events()])
        print("  energy", run.energy()["event_dissipation"], "J lost at events")


if __name__ == "__main__":
    main()
