# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Engineering workflows through the bundled extension and CinemaJS recording format."""

import base64
import json
import unittest

import golf_py as g


class SimulationTests(unittest.TestCase):
    def test_append_motion_segments(self):
        sim = g.Simulation()
        sim.add_part("body", g.Part.cuboid(2, 2, 2), g.SimulationBody.fixed())
        timestep = 1 / 240
        motion = sim.run_for(timestep)
        next_segment = sim.run_for(timestep)
        motion.append(next_segment)
        self.assertEqual([frame.time_seconds() for frame in motion.frames()], [0, timestep, 2 * timestep])
        with self.assertRaises(g.InvalidArgumentError):
            motion.append(next_segment)

    def test_robot_motion_and_recording(self):
        robot = g.Simulation(g.SimulationSettings().with_meshing(0.1, 10).with_contact_error(0.01))
        arm = g.Part.cuboid(80, 5, 5)
        robot.add_part("base", g.Part.cuboid(5, 5, 5), g.SimulationBody.fixed())
        robot.add_part("arm", arm, g.SimulationBody.dynamic(0.2), g.Location.translation(50, 0, 0))
        robot.add_joint("shoulder", "base", "arm", g.SimulationJoint.revolute(g.Axis.Z, -90, 90))
        robot.drive_joint("shoulder", 60, g.SimulationMotor(10))
        motion = robot.run_for(2)
        motion.check_no_collisions()
        motion.check_joint_position("shoulder", 60, 0.1)
        self.assertEqual(len(motion.frames()), 481)
        self.assertEqual(motion.frames()[-1].joints()[0].kind(), "revolute")
        with self.assertRaises(g.FailedError):
            motion.check_joint_position("shoulder", 0, 0.1)
        with self.assertRaises(g.InvalidArgumentError):
            robot.drive_joint("shoulder", 100, g.SimulationMotor(10))
        recording = json.loads(robot.motion_recording(motion))
        self.assertEqual(recording["version"], 1)
        self.assertEqual(recording["kind"], "motion")
        self.assertEqual(recording["joints"][0]["parent"], "base")
        self.assertEqual(recording["joints"][0]["limits"], [-90, 90])
        self.assertIsNone(recording["frames"][0]["joints"][0]["motor_effort"])
        reading = motion.frames()[-1].joints()[0]
        self.assertEqual(recording["frames"][-1]["joints"][0]["motor_effort"], reading.motor_effort())
        self.assertEqual(reading.max_effort(), 10)
        self.assertAlmostEqual(reading.target(), 60)
        self.assertEqual(len(reading.anchor_mm()), 3)
        self.assertEqual(recording["events"], [])
        self.assertEqual([p["name"] for p in recording["parts"]], ["arm", "base"])
        self.assertEqual(recording["frames"][-1]["time_seconds"], 2)
        final = recording["frames"][-1]["parts"][0]
        self.assertAlmostEqual(final["position_mm"][0], 25, delta=0.1)
        self.assertEqual(len(final["rotation_xyzw"]), 4)
        imported = g.import_transfer(base64.b64decode(recording["parts"][0]["transfer"]))
        self.assertEqual(len(list(imported.assembly.iter_placed_parts())), 1)
        self.assertEqual(next(imported.assembly.iter_unique_parts()).bounding_box().size(), arm.bounding_box().size())
        self.assertEqual(robot.frame().time_seconds(), 2)
        self.assertEqual(robot.part("arm").bounding_box().size(), arm.bounding_box().size())

    def test_assembly_report_and_playback(self):
        assembly = g.Simulation()
        assembly.add_part("wall", g.Part.cuboid(2, 20, 20), g.SimulationBody.fixed())
        assembly.add_part("pin", g.Part.cuboid(2, 2, 2), g.SimulationBody.fixed(), g.Location.translation(-10, 0, 0))
        report = assembly.check_assembly([g.SimulationInsertion("pin", (20, 0, 0), 0.5)])
        self.assertEqual(report.completed_steps(), 0)
        self.assertEqual(report.obstruction().obstacle(), "wall")
        self.assertEqual(report.obstruction().part(), "pin")
        self.assertEqual(report.obstruction().step(), 0)
        with self.assertRaises(g.FailedError):
            report.check_clear()
        recording = json.loads(assembly.assembly_recording(report, 2))
        self.assertEqual(recording["kind"], "assembly")
        self.assertEqual(recording["events"][0]["parts"], ["pin", "wall"])
        self.assertEqual(recording["events"][0]["time_seconds"], 2 * report.obstruction().path_fraction())
        self.assertEqual(len(report.frames()), 2)
        self.assertEqual(assembly.frame().parts()[0].location().position(), (-10, 0, 0))

    def test_slider_and_collision_errors(self):
        sim = g.Simulation()
        cube = g.Part.cuboid(2, 2, 2)
        sim.add_part("base", cube, g.SimulationBody.fixed())
        sim.add_part("slider", cube, g.SimulationBody.dynamic(1), g.Location.translation(10, 0, 0))
        sim.add_joint("slide", "base", "slider", g.SimulationJoint.prismatic(g.Axis.X, 0, 30))
        sim.drive_joint("slide", 20, g.SimulationMotor(10))
        report = sim.run_for(1)
        report.check_joint_position("slide", 20, 0.1)
        self.assertEqual(report.frames()[-1].joints()[0].kind(), "prismatic")
        sim.add_part("overlap", cube, g.SimulationBody.fixed())
        report = sim.run_for(0.01)
        with self.assertRaises(g.FailedError):
            report.check_no_collisions()
        self.assertEqual((report.collisions()[0].first(), report.collisions()[0].second()), ("base", "overlap"))
        sim.allow_contact("base", "overlap")
        sim.run_for(0.01).check_no_collisions()
        with self.assertRaises(g.NotFoundError):
            sim.part("missing")
        with self.assertRaises(g.InvalidArgumentError):
            sim.run_for(-1)
        with self.assertRaises(g.InvalidArgumentError):
            g.Simulation(g.SimulationSettings(timestep_seconds=0))


if __name__ == "__main__":
    unittest.main()
