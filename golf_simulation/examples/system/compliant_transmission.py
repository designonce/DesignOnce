# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""A motor rotor (J) joined to a carriage (m) through a belt pulley of radius r (m/rad) with belt
stiffness k and no damping. Started with the rotor turning, the two masses oscillate against each
other at ω = sqrt(k·(r²/J + 1/m)) while the total energy stays at ½·J·ω0²."""

import math

from golf_py.system import Inertia, Mass, System, Transmission, q

J, R, M, K, SPEED = 1e-4, 0.01, 1.0, 1e5, 10.0


def frequency():
    """The two-mass frequency in Hz."""
    return math.sqrt(K * (R * R / J + 1 / M)) / (2 * math.pi)


def build(method="rk4", timestep=1e-5, efficiency=None):
    s = System("compliant_transmission", timestep=timestep, method=method)
    rotor = Inertia(s, "rotor", q(J, "kg·m²"), speed=q(SPEED, "rad/s"))
    carriage = Mass(s, "carriage", q(M, "kg"))
    belt = Transmission(
        s,
        "belt",
        rotor.node,
        carriage.node,
        ratio=q(R, "m/rad"),
        stiffness=q(K, "N/m"),
        efficiency=efficiency,
        z_max=q(1e-6, "rad") if efficiency is not None else None,
    )
    s.monitor("unloads", "crossings", belt.force, direction="falling")
    return s, rotor, carriage, belt


def main():
    s, *_ = build()
    run = s.compile().run()
    run.advance(0.1)
    times = run.monitors()["unloads"]["times"]
    print("expected", frequency(), "Hz; crossings", times)
    print("energy", run.energy())


if __name__ == "__main__":
    main()
