# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""An actuator on a capacitor bus. A 48 V supply behind 0.1 Ω, which cannot sink current, feeds a
50 mF bus with a 100 W auxiliary load. A torque-commanded motor (kt = ke = 0.05 V·s, winding
0.5 Ω, 90 % efficient each way) drives a 2e-4 kg·m² rotor:

- 0 to 0.1 s: +1 N·m accelerates the rotor; the bus sags while the supply delivers.
- 0.1 s: −1 N·m brakes it; the regenerated power raises the bus above 48 V, and the supply
  current stays at 0.
- 0.2 s: the mains fail and the command returns to 0.
- 0.25 s: +1 N·m again, from the bus alone. As the bus droops toward the back-EMF, the motor's
  voltage limit (V − ke·|ω|)·kt/r cuts the torque below the command. Below 20 V the
  undervoltage latch trips and disables the driver.
"""

from golf_py.system import Capacitor, Inertia, Latch, Motor, PowerSink, Supply, System, q, set_discrete, set_input

TRIP_VOLTS = 20.0


def build(method="semi_implicit_euler", timestep=1e-4):
    s = System("capacitor_bus", timestep=timestep, method=method)
    bus = Capacitor(s, "bus", q(0.05, "F"), voltage=q(48, "V"))
    supply = Supply(s, "supply", bus.node, voltage=q(48, "V"), resistance=q(0.1, "Ω"))
    PowerSink(s, "aux", bus.node, q(100, "W"))
    rotor = Inertia(s, "rotor", q(2e-4, "kg·m²"))
    command = s.input("command", 1, "N·m")
    uv = Latch(s, "undervoltage")
    motor = Motor(
        s,
        "motor",
        rotor.node,
        command,
        peak=q(1, "N·m"),
        bus=bus.node,
        kt=q(0.05, "V·s"),
        resistance=q(0.5, "Ω"),
        efficiency=0.9,
        enabled=~uv.on,
    )
    # The bus voltage when the latch trips, kept by the event.
    trip_volts = s.discrete("trip_volts", "V", q(0, "V"))
    uv.set_on(
        bus.node.across < q(TRIP_VOLTS, "V"),
        code=1,
        message="bus undervoltage",
        actions=[set_discrete(trip_volts, bus.node.across)],
    )
    s.at("brake", 0.1, [set_input(command, q(-1, "N·m"))])
    s.at("mains_fail", 0.2, [set_input(supply.on, 0), set_input(command, q(0, "N·m"))])
    s.at("drive", 0.25, [set_input(command, q(1, "N·m"))])
    above = bus.node.across > q(48, "V")
    s.monitor("bus_max", "max", bus.node.across, unit="V")
    s.monitor("bus_min", "min", bus.node.across, unit="V")
    s.monitor("supply_min", "min", supply.current)
    s.monitor("supply_when_above", "max", supply.current, when=above)
    s.monitor("time_above", "count_true_time", above)
    limited = (motor.limit < command - q(1e-9, "N·m")) & ~uv.on & (command > q(0, "N·m"))
    s.monitor("time_limited", "count_true_time", limited)
    s.monitor("torque_after_trip", "max", abs(motor.torque), when=uv.on, unit="N·m")
    s.record([bus.node.across, rotor.node.across, motor.torque, supply.current], 0.005)
    return s, bus, supply, rotor, motor, uv, trip_volts


def main():
    s, bus, supply, rotor, motor, uv, trip_volts = build()
    run = s.compile().run()
    run.advance(0.6)
    for k, m in run.monitors().items():
        print(k, m["value"], m["unit"], m.get("time"))
    for e in run.events():
        print("event", e["id"], e["time"])
    print(
        "uv",
        run.value(uv.on),
        "reason",
        run.value(uv.reason),
        "at",
        run.value(uv.time),
        "s,",
        run.value(trip_volts),
        "V",
    )


if __name__ == "__main__":
    main()
