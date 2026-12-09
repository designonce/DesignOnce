# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""golf_py.system and its native classes: errors with paths and sources, ports, checkpoints,
chunked advances, resets, seeded sensors, parameters, operating points and experiments."""

import base64
import inspect
import json
import os
import tempfile
import unittest

import golf_py as g
from golf_py.system import (
    Body,
    Brake,
    Cancel,
    Capacitor,
    clamp,
    CurrentSource,
    Damper,
    DCMotor,
    Delay,
    Dissipator,
    DynamicSaturation,
    Encoder,
    Exaggeration,
    Experiment,
    Friction,
    Gain,
    HydraulicChamber,
    Inertia,
    Integrator,
    Lag,
    Latch,
    Limit,
    log,
    Lookup,
    Mass,
    Motion,
    Motor,
    PID,
    Piston,
    Product,
    q,
    Quantizer,
    RateLimiter,
    Resistor,
    Rope,
    Saturation,
    Scope,
    ScopeSeries,
    set_input,
    sin,
    Spring,
    StateMachine,
    Stop,
    Subsystem,
    Sum,
    Supply,
    System,
    ThermalAmbient,
    ThermalMass,
    ThermalResistance,
    TIME,
    Trace,
    Transmission,
    ZeroOrderHold,
)


def line():
    """The line of the caller."""
    return inspect.currentframe().f_back.f_lineno


def servo(seed=0, noise=(2, "µm"), timestep=1e-4):
    """A 1 kg carriage on a 1 kHz position loop: an encoder of 1 µm resolution with seeded noise
    and two ticks of delay, a PID whose command is held and delayed one tick, and a sine
    reference."""
    s = System("servo", timestep=timestep, seed=seed)
    carriage = Mass(s, "carriage", q(1, "kg"))
    ctl = s.subsystem("ctl")
    clock = ctl.clock("tick", 1e-3)
    encoder = Encoder(ctl, "encoder", carriage.node.position, resolution=q(1, "µm"), clock=clock, delay=2, noise=noise)
    reference = ctl.signal("reference", q(1, "mm") * sin(q(6.0, "1/s") * TIME), "m")
    error = ctl.signal("error", reference - encoder.out, "m")
    pid = PID(
        ctl,
        "pid",
        error,
        unit="N",
        kp=q(2e4, "N/m"),
        kd=q(300, "N·s/m"),
        filter=q(2, "ms"),
        ki=q(1e5, "N·m^-1·s^-1"),
        integral_unit="m·s",
        integral_limit=q(1e-3, "m·s"),
    )
    command = Delay(ctl, "command", pid.out, samples=1, clock=clock)
    CurrentSource(s, "drive", carriage.node, command.out)
    s.monitor("worst", "max", abs(error), unit="µm")
    s.record([carriage.node.position, encoder.out], 0.01)
    return s, carriage, encoder


def library():
    """One of each library component, in one model."""
    s = System("library", timestep=1e-4)
    clock = s.clock("tick", 1e-3)
    x = s.input("x", 0.5, "m")
    sat = Saturation(s, "sat", x, lo=q(-0.2, "m"), hi=q(0.2, "m"))
    dyn = DynamicSaturation(s, "dyn", x, limit=q(0.1, "m"))
    total = Sum(s, "sum", [sat.out, dyn.out], "+-")
    prod = Product(s, "prod", [total.out, total.out], unit="m²")
    table = s.table("curve", [0, 1], [0, 10], "m", "N")
    look = Lookup(s, "look", x, table)
    Integrator(s, "int", look.out, unit="N·s", min=q(-1, "N·s"), max=q(1, "N·s"))
    lag = Lag(s, "lag", x, tau=q(10, "ms"))
    rate = RateLimiter(s, "rate", x, rate=q(1, "m/s"), clock=clock)
    zoh = ZeroOrderHold(s, "zoh", lag.out, clock=clock)
    Quantizer(s, "quant", zoh.out, step=q(1, "mm"))
    latch = Latch(s, "latch")
    latch.set_on(rate.out > q(0.4, "m"), code=3, message="far")
    latch.clear_on(rate.out > q(0.45, "m"), after=0.01)
    # Mechanics
    cart = Mass(s, "cart", q(1, "kg"))
    hook = Mass(s, "hook", q(0.1, "kg"), position=q(-0.5, "m"))
    Rope(s, "rope", hook.node, cart.node, stiffness=q(1e4, "N/m"), damping=q(5, "N·s/m"))
    Damper(s, "air", cart.node, damping=q(0.1, "N·s/m"))
    Dissipator(s, "drag", cart.node, value=lambda w: q(0.5, "N·s²/m²") * w * abs(w))
    Stop(s, "end", cart.node, lo=q(-1, "m"), hi=q(0.01, "m"), k=q(1e6, "N/m"), c=q(100, "N·s/m"))
    CurrentSource(s, "pull", cart.node, q(5, "N"))
    # Electrical and thermal
    bus = Capacitor(s, "bus", q(0.001, "F"), voltage=q(24, "V"))
    Supply(s, "psu", bus.node, voltage=q(24, "V"), resistance=q(0.1, "Ω"), current_limit=q(5, "A"))
    case = ThermalMass(s, "case", q(50, "J/K"), temperature=q(300, "K"))
    air = ThermalAmbient(s, "air_temp", q(293, "K"))
    ThermalResistance(s, "fins", case.node, air.node, r=q(2, "K/W"))
    Resistor(s, "bleed", bus.node, r=q(100, "Ω"), heat=case.node)
    spindle = Inertia(s, "spindle", q(1e-4, "kg·m²"))
    DCMotor(s, "dc", bus.node, spindle.node, kt=q(0.02, "V·s"), resistance=q(1, "Ω"), inductance=q(0.1, "mH"))
    rotor = Inertia(s, "rotor", q(1e-4, "kg·m²"))
    pullout = s.table("pullout", [0, 1000, 3000], [1, 1, 0.3], "rpm", "N·m", extrapolate="constant_power")
    Motor(s, "servo", rotor.node, q(0.5, "N·m"), curve=pullout, bus=bus.node, efficiency=0.9)
    Brake(s, "hold", rotor.node, latch.on, kind="lock", delay=0.002)
    out = Inertia(s, "out", q(1e-3, "kg·m²"))
    Transmission(s, "gear", rotor.node, out.node, ratio=0.25, efficiency=0.95, load=q(0.1, "N·m"))
    # Hydraulics
    chamber = HydraulicChamber(s, "chamber", q(1e-9, "m^3/Pa"), pressure=q(1, "MPa"))
    rod = Mass(s, "rod", q(1, "kg"))
    Piston(s, "piston", chamber.node, rod.node, area=q(1e-3, "m²"))
    Damper(s, "seal", rod.node, damping=q(60, "N·s/m"))
    s.monitor("peak", "max", prod.out)
    return s


class LibraryTest(unittest.TestCase):
    def test_every_component_compiles_and_runs(self):
        run = library().compile().run()
        self.assertTrue(run.advance(0.5)["complete"])
        fired = [(e["id"], [a["action"] for a in e["actions"]]) for e in run.events()]
        # The rate limiter reaches 0.4 m at the tick before 0.4 s; the lock brake engages 2 ms
        # later; the latch clears 10 ms after 0.45 m and releases the brake 2 ms after that.
        self.assertEqual(fired[0], ("latch.set1", ["set_mode", "set_discrete", "set_discrete", "log"]))
        self.assertEqual(fired[2], ("hold.apply.engage", ["set_mode", "enable"]))
        self.assertEqual(fired[-1], ("hold.release.disengage", ["set_mode", "disable"]))
        times = {(e["id"], e["actions"][-1]["action"]): e["time"] for e in run.events()}
        self.assertLessEqual(abs(times[("hold.apply.engage", "enable")] - times[("latch.set1", "log")] - 0.002), 1e-9)
        self.assertEqual(run.value("latch.reason"), 0.0)
        unaccounted = run.energy()["unaccounted"]
        self.assertIn("int.out", unaccounted)


class ErrorTest(unittest.TestCase):
    def test_a_unit_error_names_the_variable_and_the_line_that_declared_it(self):
        s = System("units")
        axis = s.subsystem("axis")
        x = axis.parameter("x", 1, "m")
        here = line() + 1
        axis.signal("speed", x * 2, "m/s")
        with self.assertRaises(g.InvalidArgumentError) as caught:
            s.compile()
        text = str(caught.exception)
        self.assertIn("axis.speed", text)
        self.assertIn(f"system_test.py:{here}", text)
        self.assertIn("m/s", text)

    def test_an_algebraic_loop_lists_its_cycle(self):
        s = System("loop")
        a = s.signal("a", q(1, "N") + s.signal("b", q(0, "N"), "N"), "N")
        s._spec["signals"][0]["expr"] = (a * 2).node
        with self.assertRaises(g.InvalidArgumentError) as caught:
            s.compile()
        text = str(caught.exception)
        self.assertIn("algebraic loop", text)
        self.assertIn("a (", text)
        self.assertIn("b (", text)
        self.assertIn("system_test.py:", text)

    def test_an_unconnected_input_port_and_a_double_connection_are_rejected(self):
        s = System("ports")
        gain = Gain(s, "gain", k=q(2, "N/m"), unit="N", input_unit="m")
        with self.assertRaisesRegex(ValueError, "gain.in .* is not connected"):
            s.compile()
        x = s.input("x", 1, "m")
        s.connect(x, gain["in"])
        with self.assertRaisesRegex(ValueError, "already connected"):
            s.connect(x, gain["in"])
        run = s.compile().run()
        self.assertEqual(run.value(gain.out), 2.0)

    def test_connected_physical_ports_become_one_node(self):
        s = System("join")
        left = Mass(s, "left", q(1, "kg"))
        right = Mass(s, "right", q(3, "kg"))
        s.connect(left["node"], right["node"])
        CurrentSource(s, "push", right.node, q(8, "N"))
        run = s.compile().run()
        run.advance_steps(1)
        self.assertEqual(run.value(left.node.accel), 2.0)
        self.assertEqual(run.value(right.node.accel), 2.0)
        with self.assertRaisesRegex(ValueError, "cannot connect translational"):
            s.connect(left["node"], s.ground("rotational"))

    def test_a_node_with_initial_values_cannot_join_a_reference_node(self):
        s = System("grounded")
        mass = Mass(s, "mass", q(1, "kg"), velocity=q(1, "m/s"))
        s.connect(mass["node"], s.ground("translational"))
        with self.assertRaisesRegex(ValueError, "has initial_across but is connected to reference node"):
            s.spec()


class RunStateTest(unittest.TestCase):
    def test_chunked_advance_equals_one_advance_bit_for_bit(self):
        model = servo()[0].compile()
        whole = model.run()
        whole.advance(0.5)
        chunked = model.run()
        while chunked.time < 0.5 - 1e-12:
            chunked.advance(min(0.0137, 0.5 - chunked.time))
        ids = [v["id"] for v in model.metadata["variables"]]
        self.assertEqual(whole.values(ids), chunked.values(ids))
        self.assertEqual(whole.monitors(), chunked.monitors())

    def test_a_checkpoint_continues_bit_for_bit_and_reset_starts_again(self):
        model = servo()[0].compile()
        ids = [v["id"] for v in model.metadata["variables"]]
        reference = model.run()
        reference.advance(0.3)
        run = model.run()
        run.advance(0.1)
        at = run.time
        checkpoint = run.checkpoint()
        self.assertEqual(json.loads(checkpoint)["model_digest"], model.model_digest)
        run.advance(0.2)
        self.assertEqual(run.values(ids), reference.values(ids))
        other = model.run()
        other.restore(checkpoint)
        self.assertEqual(other.time, at)
        other.advance(0.2)
        self.assertEqual(other.values(ids), reference.values(ids))
        initial = model.run().values(ids)
        run.reset()
        self.assertEqual(run.time, 0.0)
        self.assertEqual(run.values(ids), initial)
        run.advance(0.3)
        self.assertEqual(run.values(ids), reference.values(ids))

    def test_a_checkpoint_of_another_model_is_rejected(self):
        first = servo()[0].compile().run()
        changed, *_ = servo()
        changed.parameter("extra", 1, "1")
        second = changed.compile().run()
        with self.assertRaisesRegex(g.InvalidArgumentError, "model digest"):
            second.restore(first.checkpoint())

    def test_parameter_values_do_not_change_the_model_digest(self):
        a, *_ = servo()
        b, *_ = servo()
        b._spec["parameters"][0]["value"] = 2.0
        ma, mb = a.compile(), b.compile()
        self.assertEqual(ma.model_digest, mb.model_digest)
        self.assertNotEqual(ma.parameter_digest, mb.parameter_digest)
        mb.run().restore(ma.run().checkpoint())


class SensorTest(unittest.TestCase):
    def test_seeded_encoder_noise_reproduces_and_quantizes(self):
        def history(seed):
            s, carriage, encoder = servo(seed=seed)
            run = s.compile().run()
            values = []
            for _ in range(50):
                run.advance(0.004)
                values.append(run.value(encoder.out))
            return values, run

        a, run = history(1)
        b, _ = history(1)
        c, _ = history(2)
        self.assertEqual(a, b)
        self.assertNotEqual(a, c)
        # Encoder readings in mm are whole micrometres, up to rounding of the mm conversion.
        for v in a:
            self.assertLessEqual(abs(v * 1e6 - round(v * 1e6)), 1e-6)
        worst = run.monitors()["worst"]
        self.assertEqual(worst["unit"], "µm")
        self.assertTrue(worst["complete"])

    def test_without_noise_the_seed_changes_nothing(self):
        def end(seed):
            s, carriage, _ = servo(seed=seed, noise=None)
            run = s.compile().run()
            run.advance(0.2)
            return run.value(carriage.node.position)

        self.assertEqual(end(1), end(2))


class ParameterTest(unittest.TestCase):
    def test_change_classes(self):
        s = System("params")
        live = s.parameter("live", 1, "N")
        reset = s.parameter("reset", 1, "1", change="reinitialize")
        fixed = s.parameter("fixed", 1, "1", change="rebuild", provenance="datasheet p. 4")
        body = Mass(s, "body", q(1, "kg"))
        CurrentSource(s, "push", body.node, live * reset * fixed)
        model = s.compile()
        meta = {p["id"]: p for p in model.metadata["parameters"]}
        self.assertEqual(meta["fixed"]["provenance"], "datasheet p. 4")
        run = model.run()
        run.advance(0.1)
        self.assertEqual(run.set_parameter(live, 2), "live")
        self.assertGreater(run.time, 0.0)
        self.assertEqual(run.set_parameter(reset, 2), "reinitialized")
        self.assertEqual(run.time, 0.0)
        with self.assertRaises(g.UnsupportedError):
            run.set_parameter(fixed, 2)
        with self.assertRaises(g.NotFoundError):
            run.value("nothing")


class OperatingPointTest(unittest.TestCase):
    def test_a_hanging_mass_settles_where_the_spring_carries_its_weight(self):
        s = System("hanging")
        body = Mass(s, "body", q(2, "kg"))
        Spring(s, "spring", body.node, stiffness=q(1000, "N/m"))
        CurrentSource(s, "weight", body.node, q(-19.62, "N"))
        run = s.compile().run()
        point = run.operating_point([body.node.position], [body.node.across], hold={body.node.across: 0})
        solved = {v["id"]: v["value"] for v in point["free"]}
        self.assertLessEqual(abs(solved["body.node.position"] + 0.01962), 1e-12)
        self.assertEqual(run.value(body.node.position), 0.0)
        run.apply_operating_point(point)
        self.assertLessEqual(abs(run.value(body.node.accel)), 1e-9)

    def test_a_point_applied_as_initial_is_where_reset_returns(self):
        s = System("hanging")
        body = Mass(s, "body", q(2, "kg"))
        Spring(s, "spring", body.node, stiffness=q(1000, "N/m"))
        CurrentSource(s, "weight", body.node, q(-19.62, "N"))
        s.monitor("lowest", "min", body.node.position)
        model = s.compile()
        run = model.run()
        no_initial_point = run.checkpoint()
        point = run.operating_point([body.node.position], [body.node.across], hold={body.node.across: 0})
        run.apply_operating_point(point, initial=True)
        solved = run.value(body.node.position)
        self.assertEqual(run.monitors()["lowest"]["value"], solved)
        run.advance(0.1)
        resumed = model.run()
        resumed.restore(run.checkpoint())
        for target in (run, resumed):
            target.reset()
            self.assertEqual(target.value(body.node.position), solved)
            self.assertEqual(target.monitors()["lowest"]["value"], solved)
        resumed.restore(no_initial_point)
        resumed.reset()
        self.assertEqual(resumed.value(body.node.position), model.run().value(body.node.position))


class PIDTest(unittest.TestCase):
    def test_the_integral_starts_at_initial_after_every_reset(self):
        s = System("hold", timestep=1e-3)
        error = s.input("error", 0.0, "rad")
        pid = PID(
            s, "pid", error, unit="N·m", ki=q(100, "N·m/rad/s"), integral_unit="rad·s", initial=q(0.015915, "rad·s")
        )
        run = s.compile().run()
        self.assertEqual(run.value(pid.integral), 0.015915)
        self.assertEqual(run.value(pid.out), 100 * 0.015915)
        run.set_input(error, 1.0)
        run.advance(0.1)
        self.assertNotEqual(run.value(pid.integral), 0.015915)
        run.reset()
        self.assertEqual(run.value(pid.integral), 0.015915)

    def test_initial_must_be_in_the_integral_unit(self):
        s = System("hold")
        error = s.input("error", 0.0, "rad")
        PID(s, "pid", error, unit="N·m", ki=q(100, "N·m/rad/s"), integral_unit="rad·s", initial=q(1, "N"))
        with self.assertRaises(g.InvalidArgumentError) as caught:
            s.compile()
        self.assertIn("pid.integral", str(caught.exception))
        with self.assertRaisesRegex(ValueError, "needs ki"):
            PID(s, "p", error, unit="N·m", kp=q(1, "N·m/rad"), initial=q(1, "rad·s"))


class TransmissionTest(unittest.TestCase):
    def build(self, loss_damping):
        s = System("gear", timestep=1e-4)
        rotor = Inertia(s, "rotor", q(1e-4, "kg·m²"))
        out = Inertia(s, "out", q(1e-3, "kg·m²"))
        Transmission(
            s,
            "gear",
            rotor.node,
            out.node,
            ratio=0.25,
            stiffness=q(100, "N·m/rad"),
            efficiency=0.9,
            loss_damping=loss_damping,
        )
        CurrentSource(s, "drive", rotor.node, q(0.01, "N·m"))
        return s

    def test_loss_damping_is_the_loss_frictions_presliding_damping(self):
        damped = self.build(q(2e-3, "N·m·s/rad"))
        friction = next(e for e in damped._spec["elements"] if e["id"] == "gear.loss.friction")
        self.assertEqual(friction["damping"], {"ref": "gear.loss_damping"})
        run = damped.compile().run()
        self.assertEqual(run.value("gear.loss_damping"), 2e-3)
        run.advance(0.01)
        undamped = self.build(None)
        friction = next(e for e in undamped._spec["elements"] if e["id"] == "gear.loss.friction")
        self.assertNotIn("damping", friction)

    def test_loss_damping_needs_efficiency(self):
        s = System("gear")
        rotor = Inertia(s, "rotor", q(1e-4, "kg·m²"))
        out = Inertia(s, "out", q(1e-3, "kg·m²"))
        with self.assertRaisesRegex(ValueError, "needs `efficiency`"):
            Transmission(s, "gear", rotor.node, out.node, ratio=0.25, loss_damping=q(1, "N·m·s/rad"))


class BaseTransmissionTest(unittest.TestCase):
    def build(self):
        s = System("head drive", timestep=1e-4)
        rotor = Inertia(s, "rotor", q(1e-3, "kg·m²"))
        head = Mass(s, "head", q(4, "kg"), position=q(0.01, "m"))
        carriage = Mass(s, "carriage", q(2, "kg"))
        drive = Transmission(
            s,
            "drive",
            rotor.node,
            carriage.node,
            ratio=q(0.01, "m/rad"),
            stiffness=q(1e4, "N/m"),
            base=head.node,
        )
        return s, drive

    def test_the_spring_acts_on_rotor_output_and_base(self):
        s, drive = self.build()
        element = next(e for e in s.spec()["network"]["elements"] if e["id"] == "drive.compliance")
        self.assertEqual([t["node"] for t in element["terms"]], ["rotor.node", "carriage.node", "head.node"])
        run = s.compile().run()
        # d = 0.01 m/rad · 0 rad − (0 − 0.01 m): F = 100 N, +F on the carriage, −F on the head and
        # −ratio·F on the rotor.
        self.assertEqual(run.value(drive.force), 100.0)
        self.assertEqual(run.value("carriage.node.accel"), 50.0)
        self.assertEqual(run.value("head.node.accel"), -25.0)
        self.assertEqual(run.value("rotor.node.accel"), -1000.0)

    def test_a_base_needs_stiffness(self):
        s = System("ideal")
        rotor = Inertia(s, "rotor", q(1e-3, "kg·m²"))
        head = Mass(s, "head", q(4, "kg"))
        carriage = Mass(s, "carriage", q(2, "kg"))
        with self.assertRaisesRegex(ValueError, "needs `stiffness`"):
            Transmission(s, "drive", rotor.node, carriage.node, ratio=q(0.01, "m/rad"), base=head.node)


class RopeTest(unittest.TestCase):
    def test_preload_adds_to_the_tension_and_a_slack_rope_carries_nothing(self):
        for start, tension in ((0.0, 5.0), (-0.01, 0.0)):
            s = System("rope")
            hook = Mass(s, "hook", q(1, "kg"), position=q(start, "m"))
            Rope(s, "rope", hook.node, stiffness=q(1e3, "N/m"), preload=q(5, "N"))
            run = s.compile().run()
            # max(0, 1000 N/m · start + 5 N).
            self.assertEqual(run.value("rope.spring.through"), tension)
            self.assertEqual(run.value("rope.preload"), 5.0)


class DissipatorTest(unittest.TestCase):
    def test_quadratic_drag_dissipates_the_kinetic_energy_it_takes(self):
        s = System("drag", timestep=1e-4, method="rk4")
        body = Mass(s, "body", q(2, "kg"), velocity=q(3, "m/s"))
        drag = Dissipator(s, "drag", body.node, value=lambda w: q(0.5, "N·s²/m²") * w * abs(w))
        element = next(e for e in s.spec()["network"]["elements"] if e["id"] == "drag.dissipator")
        self.assertEqual(element["kind"], "dissipator")
        run = s.compile().run()
        self.assertEqual(run.value(drag.force), 0.5 * 3 * 3)
        run.advance(1.0)
        v = run.value(body.node.across)
        # m·v' = −0.5·v² gives 1/v = 1/v0 + 0.25·t: 12/7 m/s at 1 s; rk4 at 1e-4 s is far closer
        # than 1e-9.
        self.assertLessEqual(abs(v - 12 / 7), 1e-9)
        self.assertEqual(run.value(drag.force), 0.5 * v * abs(v))
        energy = run.energy()
        self.assertLessEqual(abs(energy["dissipated"] - (9.0 - v * v)), 1e-9)
        self.assertEqual(run.diagnostics()["dissipator_generated_steps"], 0)


class OneSidedFrictionTest(unittest.TestCase):
    def test_friction_without_reaction_drags_the_carriage_and_leaves_the_head(self):
        s = System("z", timestep=1e-5)
        head = Mass(s, "head", q(2, "kg"), velocity=q(0.5, "m/s"))
        carriage = Mass(s, "carriage", q(1, "kg"))
        Friction(
            s,
            "guide",
            carriage.node,
            head.node,
            limit=q(2, "N"),
            z_max=q(1e-4, "m"),
            damping=q(283, "N·s/m"),
            reaction=False,
        )
        element = next(e for e in s.spec()["network"]["elements"] if e["id"] == "guide.friction")
        self.assertEqual(element["terms"][1], {"node": "head.node", "ratio": -1.0, "reaction": False})
        run = s.compile().run()
        run.advance(0.5)
        self.assertEqual(run.value(head.node.across), 0.5)
        # The outside holds the head: its work is v_head times the carriage's momentum.
        energy = run.energy()
        self.assertLessEqual(abs(energy["external_work"] - 0.5 * run.value(carriage.node.across)), 1e-12)

    def test_without_reaction_needs_a_moving_node(self):
        s = System("z")
        carriage = Mass(s, "carriage", q(1, "kg"))
        with self.assertRaisesRegex(ValueError, "needs a node `b` that moves"):
            Friction(s, "guide", carriage.node, limit=q(2, "N"), reaction=False)


class BrakeTest(unittest.TestCase):
    def build(self):
        s = System("brake", timestep=1e-3)
        command = s.input("command", 0, "1")
        rotor = Inertia(s, "rotor", q(1e-3, "kg·m²"), speed=q(10, "rad/s"))
        brake = Brake(
            s,
            "hold",
            rotor.node,
            command,
            torque=q(1, "N·m"),
            delay=q(50, "ms"),
            damping=q(0.01, "N·m·s/rad"),
        )
        s.at("press", 0.1, [set_input(command, 1)])
        return s, brake

    def test_the_delay_is_a_live_parameter_read_when_the_command_changes(self):
        s, brake = self.build()
        run = s.compile().run()
        self.assertEqual(run.set_parameter("hold.delay", 20), "live")
        run.advance(0.2)
        engaged = [e for e in run.events() if e["id"] == "hold.apply.engage"]
        self.assertEqual([e["scheduled_by"] for e in engaged], ["hold.apply"])
        # The queued action fires at the step that reaches 0.12 s within the time snap, 1e-6·dt.
        self.assertLessEqual(abs(engaged[0]["time"] - 0.12), 1e-9)
        self.assertEqual(run.value(brake.engaged), 1.0)

    def test_damping_is_the_friction_brakes_presliding_damping(self):
        s, _ = self.build()
        friction = next(e for e in s.spec()["network"]["elements"] if e["id"] == "hold.friction.friction")
        self.assertEqual(friction["damping"], {"ref": "hold.friction.damping"})

    def test_a_named_delayed_action_with_an_expression_delay(self):
        s = System("named", timestep=1e-3)
        wait = s.parameter("wait", 0.25, "s")
        s.at("go", 0.5, [log("late", after=2 * wait, name="note")])
        run = s.compile().run()
        run.advance(1.5)
        events = [(e["time"], e["id"], e.get("scheduled_by")) for e in run.events()]
        self.assertEqual(events, [(0.5, "go", None), (1.0, "go.note", "go")])
        self.assertEqual(run.events()[0]["actions"][0]["queued_as"], "go.note")


class ExperimentTest(unittest.TestCase):
    def test_invalid_or_nonadvancing_chunks_do_not_complete(self):
        s = System("short chunk", timestep=0.01)
        model = s.compile()
        for chunk in (0, -1, float("nan"), float("inf")):
            with self.assertRaises(ValueError):
                Experiment(model, 1, chunk=chunk)
        result = Experiment(model, 1, chunk=1e-10).run()
        self.assertFalse(result.complete)
        self.assertEqual(result.time, 0)
        self.assertEqual(result.steps, 0)
        self.assertIn("too short", result.error)

    def test_progress_cancel_and_result(self):
        s, carriage, _ = servo(seed=7)
        model = s.compile()
        seen = []
        result = Experiment(model, 0.2, chunk=0.05, progress=seen.append).run()
        self.assertTrue(result.complete)
        self.assertEqual([round(p["time"], 9) for p in seen], [0.05, 0.1, 0.15, 0.2])
        self.assertEqual(result.seed, 7)
        self.assertEqual(result.digests["model"], model.model_digest)
        self.assertEqual(result.digests["parameters"], model.parameter_digest)
        self.assertEqual(result.versions["schema"], 1)
        self.assertTrue(result.recording["complete"])
        cancel = Cancel()

        def stop_after_two(progress):
            if len(stopped) == 1:
                cancel.set()
            stopped.append(progress)

        stopped = []
        partial = Experiment(model, 0.2, chunk=0.05, progress=stop_after_two, cancel=cancel).run()
        self.assertFalse(partial.complete)
        self.assertTrue(partial.cancelled)
        self.assertEqual(len(stopped), 2)


class MachineTest(unittest.TestCase):
    def test_state_machine_and_delayed_actions(self):
        s = System("machine", timestep=1e-3)
        go = s.input("go", 0, "1")
        machine = StateMachine(s, "machine", ["idle", "running", "done"])
        machine.transition("idle", "running", go > 0.5)
        machine.transition("running", "done", go > 0.5, after=0.1)
        s.at("start", 0.2, [set_input(go, 1)])
        run = s.compile().run()
        run.advance(0.25)
        self.assertEqual(run.value(machine.state), 1.0)
        # Entering `running` with `go` already true fires the second transition at once; its
        # action is queued for 0.1 s later.
        run.advance(0.1)
        self.assertEqual(run.value(machine.state), 2.0)
        times = {e["id"]: e["time"] for e in run.events()}
        self.assertLessEqual(abs(times["machine.idle_to_running"] - 0.2), 1e-6)
        self.assertLessEqual(abs(times["machine.running_to_done"] - 0.3), 1e-6)

    def test_metadata_lists_components_with_sources_and_ports(self):
        s, *_ = servo()
        meta = s.compile().metadata
        components = {c["path"]: c for c in meta["components"]}
        self.assertEqual(components["ctl.encoder"]["kind"], "Encoder")
        self.assertEqual(components["ctl.encoder"]["parent"], "ctl")
        self.assertIn("system_test.py:", components["ctl.encoder"]["source"])
        self.assertEqual({p["dir"] for p in components["ctl.encoder"]["ports"]}, {"in", "out"})
        self.assertEqual(meta["settings"]["seed"], 0)
        self.assertEqual(clamp(1, 0, 2).node["op"], "clamp")
        self.assertIsInstance(Subsystem(s, "extra"), Subsystem)


def belt_drive():
    """A rotor turning a carriage through a compliant belt, with the rotor's angle recorded per
    interval, the carriage's position at full rate and a monitor of the belt force."""
    s = System("belt_drive", timestep=1e-4)
    rotor = Inertia(s, "rotor", q(1e-4, "kg·m²"), speed=q(10, "rad/s"))
    carriage = Mass(s, "carriage", q(1, "kg"))
    belt = Transmission(s, "belt", rotor.node, carriage.node, ratio=q(0.01, "m/rad"), stiffness=q(1e5, "N/m"))
    s.element("clamp", "lock", a=carriage.node, b=s.ground("translational"))
    s.monitor("peak_force", "max", belt.force)
    s.monitor("top_speed", "max", rotor.node.across)
    s.record(
        vars=[rotor.node.position, rotor.node.across, rotor.node.position],
        interval=0.01,
        full_rate=[carriage.node.position],
    )
    run = s.compile().run()
    run.advance(0.05)
    return run, rotor, carriage


TRANSFER = b"\x00\x01transfer"


class ExportTest(unittest.TestCase):
    def export(self, run, rotor, carriage, **changes):
        arguments = {
            "parts": [("pulley", TRANSFER), {"name": "carriage", "transfer": "AAE="}],
            "bodies": [
                Body("pulley", [Motion.rotate(rotor.node.position, (0, 0, 1), origin_mm=(5, 0, 0))]),
                {
                    "part": "carriage",
                    "motions": [
                        {"kind": "translate", "variable": carriage.node.position, "axis": (2, 0, 0), "offset": 0.1}
                    ],
                },
            ],
            "views": {
                "scopes": [{"title": "Speed", "variables": [rotor.node.across], "unit": "rad/s"}],
                "measures": [{"label": "Belt force", "monitor": "peak_force", "limit": 500.0, "sense": "max"}],
            },
        }
        arguments.update(changes)
        return run.export(**arguments)

    def test_export_writes_the_version_1_file(self):
        run, rotor, carriage = belt_drive()
        with tempfile.TemporaryDirectory() as folder:
            path = os.path.join(folder, "run.json")
            text = self.export(run, rotor, carriage, path=path, compact=False)
            with open(path, encoding="utf-8") as f:
                self.assertEqual(f.read(), text)
            self.assertEqual(os.listdir(folder), ["run.json"])
        file = json.loads(text)
        self.assertEqual((file["format"], file["version"]), ("golf-system-recording", 1))
        self.assertEqual(file["recording"], run.recording())
        self.assertEqual(file["monitors"], list(run.monitors().values()))
        self.assertEqual(file["energy"], run.energy())
        self.assertEqual(file["metadata"], run.model.metadata)
        self.assertEqual(
            file["metadata"]["groups"], [{"kind": "lock", "members": ["carriage.node"], "elements": ["clamp"]}]
        )
        self.assertEqual(file["parts"][0], {"name": "pulley", "transfer": base64.b64encode(TRANSFER).decode()})
        pulley, belt_carriage = file["bodies"]
        self.assertEqual(
            pulley,
            {
                "part": "pulley",
                "parent": None,
                "motions": [
                    {
                        "variable": "rotor.node.position",
                        "kind": "rotate",
                        "axis": [0.0, 0.0, 1.0],
                        "origin_mm": [5.0, 0.0, 0.0],
                        "scale": 1.0,
                        "offset": 0.0,
                    }
                ],
            },
        )
        self.assertEqual(
            belt_carriage["motions"],
            [
                {
                    "variable": "carriage.node.position",
                    "kind": "translate",
                    "axis": [1.0, 0.0, 0.0],
                    "scale": 1000.0,
                    "offset": 0.1,
                }
            ],
        )
        self.assertEqual(file["views"]["scopes"][0]["variables"], ["rotor.node.across"])

    def test_compact_export_preserves_every_recorded_value(self):
        run, *_ = belt_drive()

        def decode(value):
            if isinstance(value, list):
                return [decode(v) for v in value]
            if not isinstance(value, dict):
                return value
            if set(value) != {"blocks"}:
                return {k: decode(v) for k, v in value.items()}
            out = []
            for block in value["blocks"]:
                if isinstance(block, list):
                    out.extend(block)
                elif "count" in block:
                    out.extend([block["value"]] * block["count"])
                else:
                    integer = block["first"]
                    out.append(float(f"{integer}e{block['exponent']}"))
                    for delta in block["deltas"]:
                        integer += delta
                        out.append(float(f"{integer}e{block['exponent']}"))
            return out

        compact = json.loads(run.export())
        self.assertEqual(compact["version"], 2)
        self.assertEqual(decode(compact["recording"]), run.recording())
        samples = json.loads(run.export(compact=False))
        self.assertEqual(samples["version"], 1)
        compact["version"] = 1
        self.assertEqual(decode(compact), samples)

    def test_export_without_parts_is_the_run_alone(self):
        run, *_ = belt_drive()
        file = json.loads(run.export())
        self.assertEqual(
            (file["parts"], file["bodies"], file["views"]),
            ([], [], {"scopes": [], "measures": [], "traces": [], "exaggeration": []}),
        )

    def test_a_series_is_segments_of_intervals_and_a_variable_recorded_twice_is_one_series(self):
        run, *_ = belt_drive()
        recording = json.loads(run.export())["recording"]
        series = recording["series"]
        self.assertEqual([x["id"] for x in series], ["rotor.node.position", "rotor.node.across"])
        self.assertEqual(recording["timestep"], 1e-4)
        self.assertEqual(sorted(series[0]), ["id", "segments", "unit"])
        [segment] = series[0]["segments"]
        self.assertEqual(sorted(segment), ["last", "max", "max_step", "min", "min_step", "start"])
        # 0.05 s at intervals of 0.01 s, and the sample at 0.05 s opens a sixth interval.
        self.assertEqual((segment["start"], len(segment["last"])), (0, 6))

    def test_a_monitor_of_one_variable_has_its_unit(self):
        run, *_ = belt_drive()
        self.assertEqual(run.monitors()["top_speed"]["unit"], "rad/s")

    def test_precision_rounds_recorded_values(self):
        run, *_ = belt_drive()
        exact = run.recording()
        file = json.loads(run.export(precision=4, compact=False))
        rounded = [float(f"{v:.3e}") for v in exact["full_rate"][0]["values"]]
        self.assertEqual(file["recording"]["full_rate"][0]["values"], rounded)
        self.assertEqual(
            file["recording"]["series"][1]["segments"][0]["max"],
            [float(f"{v:.3e}") for v in exact["series"][1]["segments"][0]["max"]],
        )
        with self.assertRaisesRegex(g.InvalidArgumentError, "precision 0 is not between 1 and 17"):
            run.export(precision=0)

    def test_full_rate_windows_keep_the_steps_inside_them(self):
        s = System("window", timestep=0.01)
        rotor = Inertia(s, "rotor", q(1, "kg·m²"), speed=q(1, "rad/s"))
        s.record(full_rate=[rotor.node.position], windows=[(0.1, 0.2), (0.5, 0.5)])
        run = s.compile().run()
        run.advance(1.0)
        times = run.recording()["full_rate_times"]
        self.assertEqual([round(t * 100) for t in times], [10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 50])
        with self.assertRaisesRegex(ValueError, r"full-rate window \(0.2, 0.1\)"):
            s.record(full_rate=[rotor.node.position], windows=[(0.2, 0.1)])

    def test_full_rate_window_includes_a_rounded_grid_endpoint(self):
        s = System("window", timestep=0.1)
        x = s.signal("x", TIME * TIME, "s²")
        s.record([x], interval=1, full_rate=[x], windows=[(0.1, 0.3)])
        run = s.compile().run()
        run.advance(1)
        recording = json.loads(run.export(compact=False))["recording"]
        self.assertEqual(recording["full_rate_times"], [0.1, 0.2, 3 * 0.1])
        self.assertEqual(recording["full_rate"][0]["values"], [t * t for t in recording["full_rate_times"]])
        self.assertEqual(recording["full_rate_windows"], [[0.1, 0.3]])

    def test_signed_positive_unit_exponents_compile(self):
        s = System("acceleration")
        for i, unit in enumerate(("m/s^+2", "m/s^(+2)")):
            s.input(f"a{i}", 1, unit)
        run = s.compile().run()
        self.assertEqual(run.value("a0"), 1)
        self.assertEqual(run.value("a1"), 1)

    def test_a_part_may_link_its_transfer_file(self):
        run, rotor, carriage = belt_drive()
        file = json.loads(
            self.export(
                run, rotor, carriage, parts=[("pulley", TRANSFER), {"name": "carriage", "transfer_url": "parts/c.txt"}]
            )
        )
        self.assertEqual(file["parts"][1], {"name": "carriage", "transfer_url": "parts/c.txt"})
        with self.assertRaisesRegex(
            ValueError, "part carriage needs a name and exactly one of transfer and transfer_url"
        ):
            self.export(
                run,
                rotor,
                carriage,
                parts=[("pulley", TRANSFER), {"name": "carriage", "transfer": "AA==", "transfer_url": "c"}],
            )

    def test_views_with_series_limits_traces_and_exaggeration(self):
        run, rotor, carriage = belt_drive()
        views = {
            "scopes": [
                Scope(
                    "Rotor",
                    series=[
                        ScopeSeries(rotor.node.across, "speed"),
                        ScopeSeries(rotor.node.position, style="dashed", colour="#888"),
                    ],
                ),
                Scope("Speed", [rotor.node.across], limits=[Limit(12, "limit"), 8]),
            ],
            "traces": [Trace("carriage", (0, 10, 0), label="corner")],
            "exaggeration": [
                Exaggeration("Belt stretch", [("carriage", 0)], 100, about=0.25),
                {"label": "Default", "motions": [("carriage", 0)], "factor": 2},
            ],
        }
        file = json.loads(self.export(run, rotor, carriage, views=views))
        self.assertEqual(
            file["views"],
            {
                "scopes": [
                    {
                        "title": "Rotor",
                        "variables": [],
                        "series": [
                            {"variable": "rotor.node.across", "label": "speed"},
                            {"variable": "rotor.node.position", "style": "dashed", "colour": "#888"},
                        ],
                        "unit": None,
                    },
                    {
                        "title": "Speed",
                        "variables": ["rotor.node.across"],
                        "unit": "rad/s",
                        "limits": [{"value": 12.0, "label": "limit"}, {"value": 8.0}],
                    },
                ],
                "measures": [],
                "traces": [{"part": "carriage", "point_mm": [0.0, 10.0, 0.0], "label": "corner"}],
                "exaggeration": [
                    {"label": "Belt stretch", "motions": [["carriage", 0]], "factor": 100.0, "about": 0.25},
                    {"label": "Default", "motions": [["carriage", 0]], "factor": 2.0, "about": 0.0},
                ],
            },
        )

    def test_views_read_recorded_variables_and_bodies(self):
        run, rotor, carriage = belt_drive()
        cases = [
            (
                {"scopes": [Scope("Accel", series=[rotor.node.accel])]},
                "scope Accel reads rotor.node.accel, which is not recorded",
            ),
            (
                {"scopes": [Scope("Mixed", [rotor.node.across, carriage.node.position], limits=[1])]},
                r"scope Mixed has limits but no unit, and its variables are in \['m', 'rad/s'\]",
            ),
            ({"traces": [Trace("belt", (0, 0, 0))]}, "trace of belt names no body"),
            (
                {"exaggeration": [Exaggeration("Stretch", [("carriage", 1)], 10)]},
                "exaggeration Stretch names motion 1 of body carriage, which has no such motion",
            ),
            ({"plots": []}, r"views has unknown keys \['plots'\]"),
        ]
        for views, message in cases:
            with self.subTest(message), self.assertRaisesRegex(ValueError, message):
                self.export(run, rotor, carriage, views=views)
        with self.assertRaisesRegex(ValueError, "scope Both gives both variables and series"):
            Scope("Both", [rotor.node.across], series=[rotor.node.across])
        with self.assertRaisesRegex(ValueError, "style 'dotted' is not solid or dashed"):
            ScopeSeries(rotor.node.across, style="dotted")
        for colour in ("", "red; top: 0", "red}", 3):
            with self.subTest(colour=colour), self.assertRaisesRegex(ValueError, "is not a CSS colour"):
                ScopeSeries(rotor.node.across, colour=colour)
        self.assertEqual(
            ScopeSeries(rotor.node.across, colour="light-dark(#000, #fff)").colour, "light-dark(#000, #fff)"
        )
        with self.assertRaisesRegex(ValueError, "exaggeration Stretch needs a positive finite factor"):
            Exaggeration("Stretch", [("carriage", 0)], 0)
        with self.assertRaisesRegex(ValueError, "exaggeration Stretch needs a finite about value"):
            Exaggeration("Stretch", [("carriage", 0)], 10, about=float("nan"))

    def test_a_motion_must_read_a_recorded_variable_in_m_or_rad(self):
        run, rotor, carriage = belt_drive()
        with self.assertRaisesRegex(ValueError, "rotor.node.accel, which is not recorded"):
            self.export(run, rotor, carriage, bodies=[Body("pulley", [Motion.rotate(rotor.node.accel, (0, 0, 1))])])
        with self.assertRaisesRegex(
            ValueError, "a rotate motion needs a variable in rad; carriage.node.position in body pulley is in m"
        ):
            self.export(
                run, rotor, carriage, bodies=[Body("pulley", [Motion.rotate(carriage.node.position, (0, 0, 1))])]
            )
        with self.assertRaisesRegex(ValueError, "a translate motion needs a variable in m; rotor.node.across"):
            self.export(run, rotor, carriage, bodies=[Body("pulley", [Motion.translate(rotor.node.across, (1, 0, 0))])])

    def test_a_body_must_name_a_part_and_follow_its_parent(self):
        run, rotor, carriage = belt_drive()
        slide = Motion.translate(carriage.node.position, (1, 0, 0))
        with self.assertRaisesRegex(ValueError, "body arm names no part in parts"):
            self.export(run, rotor, carriage, bodies=[Body("arm", [slide])])
        with self.assertRaisesRegex(
            g.InvalidArgumentError, "the parent pulley of body carriage is not an earlier body"
        ):
            self.export(run, rotor, carriage, bodies=[Body("carriage", [slide], parent="pulley")])
        with self.assertRaisesRegex(g.InvalidArgumentError, "measure Belt force reads unknown monitor nothing"):
            self.export(run, rotor, carriage, views={"measures": [{"label": "Belt force", "monitor": "nothing"}]})


if __name__ == "__main__":
    unittest.main()
