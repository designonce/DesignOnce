# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""A turntable arm spun up by a motor against a bearing damper, with a slider on the arm held by
a damped spring, recorded and exported as a system recording file with the two parts.

The arm settles at ω = T/c = 10 rad/s with time constant J/c = 0.5 s. The slider oscillates
along the arm at sqrt(k/m) and decays; its motion along the arm does not feel the arm's turning,
because a lumped network has no centrifugal coupling. In the file, the slider's body is a child
of the arm's, so the slider turns with the arm.

Run `python3 arm_slider.py OUT.json` to write the file."""

import math
import sys

from golf_py import Assembly, Location, Part, export_transfer
from golf_py.system import (
    Body,
    Damper,
    Exaggeration,
    Inertia,
    Limit,
    Mass,
    Motion,
    Motor,
    Scope,
    ScopeSeries,
    Spring,
    System,
    Trace,
    log,
    q,
)

J, TORQUE, BEARING = 0.01, 0.2, 0.02
M, K, C = 0.5, 200.0, 0.5
START, CENTRE = 0.08, 0.1


def build(timestep=1e-3):
    s = System("arm_slider", timestep=timestep, method="rk4")
    arm = Inertia(s, "arm", q(J, "kg·m²"))
    Motor(s, "motor", arm.node, command=q(TORQUE, "N·m"), peak=q(1, "N·m"))
    Damper(s, "bearing", arm.node, damping=q(BEARING, "N·m·s/rad"))
    slider = Mass(s, "slider", q(M, "kg"), position=q(START - CENTRE, "m"))
    Spring(s, "spring", slider.node, stiffness=q(K, "N/m"), damping=q(C, "N·s/m"))
    s.when("one_turn", arm.node.position >= q(2 * math.pi, "rad"), [log("the arm has turned once")])
    s.monitor("top_speed", "max", arm.node.across)
    s.monitor("slider_peak", "max", slider.node.position)
    # The speed the arm settles at, T/c, as a reference line for its scope.
    steady_speed = s.signal("steady_speed", q(TORQUE / BEARING, "rad/s"), "rad/s")
    s.record(
        vars=[arm.node.position, arm.node.across, steady_speed, slider.node.across],
        interval=0.01,
        full_rate=[slider.node.position],
    )
    return s, arm, slider


def parts():
    """The arm, 200 mm long along x from the turntable axis, and the slider, centred at the
    origin, as transfer files."""
    arm = Part.cuboid(220, 30, 10, Location.translation(100, 0, 5))
    arm.fuse(Part.cylinder(20, 10, Location.translation(0, 0, 5)))
    slider = Part.cuboid(30, 40, 16, Location.translation(0, 0, 18))
    assets = []
    for name, part in (("arm", arm), ("slider", slider)):
        assembly = Assembly(name)
        assembly.place(part)
        assets.append((name, export_transfer(assembly, chord=0.5)))
    return assets


def export(run, arm, slider, path=None):
    return run.export(
        path,
        parts=parts(),
        bodies=[
            Body("arm", [Motion.rotate(arm.node.position, (0, 0, 1))]),
            # The spring's rest position is 100 mm out along the arm.
            Body("slider", [Motion.translate(slider.node.position, (1, 0, 0), offset=-CENTRE)], parent="arm"),
        ],
        views={
            "scopes": [
                Scope(
                    "Arm speed",
                    series=[
                        ScopeSeries(arm.node.across, "speed"),
                        ScopeSeries("steady_speed", "T/c", style="dashed"),
                    ],
                    unit="rad/s",
                    limits=[Limit(12.0, "top speed limit")],
                ),
                Scope("Slider", [slider.node.position], unit="m"),
            ],
            "measures": [
                {"label": "Arm top speed", "monitor": "top_speed", "limit": 12.0, "sense": "max"},
                {"label": "Slider travel", "monitor": "slider_peak", "limit": 0.05, "sense": "max"},
            ],
            # The slider's centre, 18 mm above the arm's axis line.
            "traces": [Trace("slider", (0, 0, 18), label="slider centre")],
            # The spring's stretch: the slider's position about the spring's rest, 0 m. The
            # motion's offset only places the slider along the arm.
            "exaggeration": [Exaggeration("Spring stretch", [("slider", 0)], 3, about=0.0)],
        },
    )


def main():
    s, arm, slider = build()
    run = s.compile().run()
    run.advance(2.0)
    text = export(run, arm, slider, sys.argv[1] if len(sys.argv) > 1 else None)
    if len(sys.argv) <= 1:
        print(text)


if __name__ == "__main__":
    main()
