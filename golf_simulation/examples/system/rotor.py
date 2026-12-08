# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""A rotor of 1e-3 kg·m² driven by 0.5 N·m from rest for 10 s: α = T/J = 500 rad/s², about
3979 revolutions. The angle is unbounded."""

import math

from golf_py.system import Inertia, Motor, System, q


def build(method="rk4", timestep=1e-3):
    s = System("rotor", timestep=timestep, method=method)
    rotor = Inertia(s, "rotor", q(1e-3, "kg·m²"))
    motor = Motor(s, "motor", rotor.node, command=q(0.5, "N·m"), peak=q(2, "N·m"))
    # 100 rad/s is reached at 0.2 s.
    s.monitor("reaches_100", "first_true_time", rotor.node.across >= q(100, "rad/s"))
    return s, rotor, motor


def main():
    s, rotor, _ = build()
    run = s.compile().run()
    run.advance(10.0)
    angle = run.value(rotor.node.position)
    print(
        f"α = {run.value(rotor.node.accel)} rad/s², {angle / (2 * math.pi):.3f} rev, ω = {run.value(rotor.node.across)} rad/s"
    )


if __name__ == "__main__":
    main()
