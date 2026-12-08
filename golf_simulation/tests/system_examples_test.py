# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""The five small examples of golf_py.system against their closed forms, and the export of the
arm and slider example."""

import json
import math
import os
import tempfile
import unittest

import arm_slider
import capacitor_bus
import compliant_transmission
import friction_brake
import rotor
import slider

# rk4 integrates a quadratic exactly; what is left is rounding, a few ulps a step over 1e4 steps.
ROUNDING = 1e-11


def run_for(system, seconds):
    run = system.compile().run()
    progress = run.advance(seconds)
    assert progress["complete"], progress
    return run


class SliderTest(unittest.TestCase):
    def test_force_over_mass(self):
        s, block, _ = slider.build()
        run = run_for(s, 1.0)
        self.assertEqual(run.value(block.node.accel), 5.0)
        self.assertLessEqual(abs(run.value(block.node.across) - 5.0), 5.0 * ROUNDING)
        self.assertLessEqual(abs(run.value(block.node.position) - 2.5), 2.5 * ROUNDING)
        energy = run.energy()
        self.assertLessEqual(abs(energy["kinetic"] - 25.0), 25.0 * ROUNDING)
        self.assertLessEqual(abs(energy["residual"]), 25.0 * ROUNDING)
        self.assertEqual(energy["unaccounted"], [])


class RotorTest(unittest.TestCase):
    def test_torque_over_inertia_for_thousands_of_turns(self):
        s, r, _ = rotor.build()
        run = run_for(s, 10.0)
        self.assertEqual(run.value(r.node.accel), 500.0)
        self.assertLessEqual(abs(run.value(r.node.across) - 5000.0), 5000.0 * ROUNDING)
        angle = run.value(r.node.position)
        self.assertLessEqual(abs(angle - 25000.0), 25000.0 * ROUNDING)
        self.assertEqual(math.floor(angle / (2 * math.pi)), 3978)
        # Monitors sample at the end of each 1 ms step, and ω at 0.2 s may round below 100 rad/s:
        # the first sample at or above it is 0.2 s or the step after.
        self.assertLessEqual(abs(run.monitors()["reaches_100"]["value"] - 0.2), 1.5e-3)


class CompliantTransmissionTest(unittest.TestCase):
    def test_two_mass_frequency_and_energy(self):
        s, *_ = compliant_transmission.build()
        run = run_for(s, 0.1)
        times = run.monitors()["unloads"]["times"]
        self.assertEqual(len(times), 7)
        periods = [b - a for a, b in zip(times, times[1:])]
        # Crossings are interpolated linearly within a 10 µs step: an error of about
        # h·(ω·h)²/8 ≈ 3e-11 s against a 14 ms period.
        for period in periods:
            self.assertLessEqual(abs(1 / period / compliant_transmission.frequency() - 1), 1e-6)
        energy = run.energy()
        initial = 0.5 * compliant_transmission.J * compliant_transmission.SPEED**2
        self.assertLessEqual(abs(energy["stored"] / initial - 1), 1e-9)
        self.assertLessEqual(abs(energy["residual"]), initial * 1e-9)
        self.assertEqual(energy["dissipated"], 0.0)

    def test_efficiency_dissipates_what_the_belt_carries(self):
        s, *_ = compliant_transmission.build(efficiency=0.9)
        run = run_for(s, 0.1)
        energy = run.energy()
        initial = 0.5 * compliant_transmission.J * compliant_transmission.SPEED**2
        self.assertGreater(energy["dissipated"], 0.5 * initial)
        # The presliding stiffness limit/z_max of the loss friction adds rk4 error at this step.
        self.assertLessEqual(abs(energy["residual"]), initial * 1e-8)


class FrictionBrakeTest(unittest.TestCase):
    def test_a_push_below_the_limit_holds(self):
        s, body, guide = friction_brake.block(5)
        run = run_for(s, 1.0)
        self.assertEqual(run.value(guide.slip), 0.0)
        # A held block moves only within the presliding displacement, 10 µm.
        self.assertLessEqual(abs(run.value(body.node.position)), 10e-6)

    def test_a_push_above_the_limit_slides_at_the_difference(self):
        s, body, guide = friction_brake.block(15)
        run = run_for(s, 1.0)
        self.assertEqual(run.value(guide.slip), 1.0)
        self.assertEqual(run.value(body.node.accel), 5.0)

    def test_a_friction_brake_engages_after_its_delay_stops_and_holds(self):
        s, r, brake = friction_brake.spindle("friction")
        model = s.compile()
        run = model.run()
        run.advance(0.25)
        self.assertEqual(run.value(r.node.across), friction_brake.SPEED)
        applied = [e for e in run.events() if e["id"] == "brake.apply"]
        self.assertEqual(len(applied), 1)
        # The command comes from a timed event at 0.2 s; its guard is localized just after.
        self.assertLessEqual(abs(applied[0]["time"] - friction_brake.COMMAND_TIME), 1e-6)
        run.advance(0.25)
        self.assertEqual(run.value(brake.engaged), 1.0)
        engaged = [e for e in run.events() if e["id"] == "brake.apply.engage"]
        self.assertEqual(engaged[0]["scheduled_by"], "brake.apply")
        self.assertLessEqual(abs(engaged[0]["time"] - (friction_brake.COMMAND_TIME + friction_brake.BRAKE_DELAY)), 1e-6)
        # 200 rad/s² for 0.25 s less one step: at 100 rad/s the presliding displacement z grows
        # by 0.01 rad a step, far past z_max = 1e-4 rad, so the friction force is 0 in the first
        # step after engagement and the full limit from the next.
        deceleration = friction_brake.TORQUE / friction_brake.J
        expected = friction_brake.SPEED - (0.25 - 1e-4) * deceleration
        self.assertLessEqual(abs(run.value(r.node.across) - expected), 1e-9)
        run.advance(0.5)
        stopped = run.monitors()["stopped_at"]["value"]
        expected = friction_brake.COMMAND_TIME + friction_brake.BRAKE_DELAY + friction_brake.SPEED / deceleration
        self.assertLessEqual(abs(stopped - expected), 2e-4)
        self.assertEqual(run.value(brake.friction.slip), 0.0)

    def test_a_lock_brake_stops_at_once_and_logs_the_energy(self):
        s, r, brake = friction_brake.spindle("lock")
        run = run_for(s, 0.5)
        self.assertEqual(run.value(r.node.across), 0.0)
        lost = run.energy()["event_dissipation"]
        self.assertLessEqual(abs(lost - 0.5 * friction_brake.J * friction_brake.SPEED**2), 50 * 1e-12)


class CapacitorBusTest(unittest.TestCase):
    def test_droop_regeneration_non_sinking_supply_and_trip(self):
        s, bus, supply, r, motor, uv, trip_volts = capacitor_bus.build()
        run = run_for(s, 0.6)
        m = {k: v["value"] for k, v in run.monitors().items()}
        # Regeneration raises the bus above the supply's 48 V, and the supply never sinks.
        self.assertGreater(m["bus_max"], 48.0)
        self.assertGreater(m["time_above"], 0.0)
        self.assertEqual(m["supply_min"], 0.0)
        self.assertEqual(m["supply_when_above"], 0.0)
        # On the bus alone, the voltage limit cuts the torque below the command.
        self.assertGreater(m["time_limited"], 0.0)
        trips = [e for e in run.events() if e["id"] == "undervoltage.set1"]
        self.assertEqual(len(trips), 1)
        self.assertGreater(trips[0]["time"], 0.25)
        # Localized to 1e-9 s while the bus falls at a few hundred V/s.
        self.assertLessEqual(abs(run.value(trip_volts) - capacitor_bus.TRIP_VOLTS), 1e-6)
        self.assertEqual(run.value(uv.reason), 1.0)
        self.assertEqual(m["torque_after_trip"], 0.0)
        self.assertEqual(run.value(motor.torque), 0.0)


class ArmSliderTest(unittest.TestCase):
    def test_export_moves_two_parts_by_recorded_variables(self):
        s, arm, slider = arm_slider.build()
        run = run_for(s, 2.0)
        with tempfile.TemporaryDirectory() as folder:
            path = os.path.join(folder, "arm_slider.json")
            text = arm_slider.export(run, arm, slider, path)
            self.assertEqual(oct(os.stat(path).st_mode & 0o777), oct(0o644))
            with open(path, encoding="utf-8") as f:
                self.assertEqual(f.read(), text)
        file = json.loads(text)
        self.assertEqual((file["format"], file["version"]), ("golf-system-recording", 2))
        self.assertEqual([p["name"] for p in file["parts"]], ["arm", "slider"])
        self.assertEqual([(b["part"], b["parent"]) for b in file["bodies"]], [("arm", None), ("slider", "arm")])
        self.assertEqual([m["scale"] for b in file["bodies"] for m in b["motions"]], [1.0, 1000.0])
        self.assertEqual([e["id"] for e in file["recording"]["events"]], ["one_turn"])
        speed = file["views"]["scopes"][0]
        self.assertEqual(
            [(x["variable"], x.get("style")) for x in speed["series"]],
            [
                ("arm.node.across", None),
                ("steady_speed", "dashed"),
            ],
        )
        self.assertEqual(speed["limits"], [{"value": 12.0, "label": "top speed limit"}])
        self.assertEqual(
            file["views"]["traces"], [{"part": "slider", "point_mm": [0.0, 0.0, 18.0], "label": "slider centre"}]
        )
        self.assertEqual(
            file["views"]["exaggeration"],
            [{"label": "Spring stretch", "motions": [["slider", 0]], "factor": 3.0, "about": 0.0}],
        )

        def decode(column):
            if isinstance(column, list):
                return column
            return [
                v
                for block in column["blocks"]
                for v in (block if isinstance(block, list) else [block["value"]] * block["count"])
            ]

        # The reference line is T/c throughout.
        steady = {x["id"]: x for x in file["recording"]["series"]}["steady_speed"]
        self.assertEqual(
            {v for x in steady["segments"] for v in decode(x["min"]) + decode(x["max"]) + decode(x["last"])},
            {arm_slider.TORQUE / arm_slider.BEARING},
        )
        # ω approaches T/c = 10 rad/s with time constant J/c = 0.5 s: 10·(1 − e⁻⁴) at 2 s, less
        # rk4's error at 1 ms steps.
        top = {m["id"]: m for m in file["monitors"]}["top_speed"]["value"]
        expected = arm_slider.TORQUE / arm_slider.BEARING * (1 - math.exp(-arm_slider.BEARING / arm_slider.J * 2.0))
        self.assertLessEqual(abs(top - expected), 1e-9)


if __name__ == "__main__":
    unittest.main()
