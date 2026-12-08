# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Record a SCARA arm picking up a box and dropping it onto the floor."""

import math
import sys

from golf_py import (
    Axis,
    FailedError,
    Location,
    Part,
    Simulation,
    SimulationBody,
    SimulationJoint,
    SimulationMotor,
    SimulationSettings,
)

WRIST_LIMIT_DEGREES = 90


def link(length, radius, height, x, z):
    part = Part.cuboid(length, 2 * radius, height, Location.translation(x + length / 2, 0, z))
    for end in (x, x + length):
        part.fuse(Part.cylinder(radius, height, Location.translation(end, 0, z)))
    return part


base = Part.cylinder(55, 10, Location.translation(0, 0, 5))
base.fuse(Part.cylinder(26, 88, Location.translation(0, 0, 50)))
base.fuse(Part.cylinder(34, 16, Location.translation(0, 0, 98)))
base.cut(Part.cylinder(23, 140, Location.translation(0, 0, 70)))
for x in (-34, 34):
    for y in (-34, 34):
        base.cut(Part.cylinder(3.5, 14, Location.translation(x, y, 5)))
upper = link(180, 20, 24, 0, 120)
upper.fuse(Part.cylinder(26, 24, Location.translation(0, 0, 120)))
upper.fuse(Part.cylinder(28, 30, Location.translation(180, 0, 123)))
forearm = link(150, 18, 20, 180, 150)
forearm.fuse(Part.cylinder(22, 20, Location.translation(180, 0, 150)))
gripper = Part.cuboid(36, 62, 20, Location.translation(330, 0, 126))
gripper.fuse(Part.cylinder(16, 20, Location.translation(330, 0, 128)))

robot = Simulation(SimulationSettings(gravity_mm_s2=(0, 0, -9810)))
robot.add_part("base", base, SimulationBody.fixed())
for name, part, mass in (("upper_arm", upper, 2), ("forearm", forearm, 2), ("gripper", gripper, 0.1)):
    robot.add_part(name, part, SimulationBody.dynamic(mass), collision_shape="convex_hull")
robot.add_part(
    "lift_carriage",
    Part.cylinder(22, 90, Location.translation(0, 0, 61)),
    SimulationBody.dynamic(2),
    collision_shape="convex_hull",
)
for name, y in (("left_finger", 23), ("right_finger", -23)):
    finger = Part.cuboid(12, 8, 40, Location.translation(330, y, 94))
    finger.fuse(Part.cuboid(24, 8, 8, Location.translation(336, y, 78)))
    robot.add_part(name, finger, SimulationBody.dynamic(0.1), collision_shape="convex_hull")
    robot.add_joint(name, "gripper", name, SimulationJoint.prismatic(Axis((330, y, 114), (0, 1, 0)), -10, 10))
robot.add_joint(
    "shoulder", "lift_carriage", "upper_arm", SimulationJoint.revolute(Axis((0, 0, 120), (0, 0, 1)), -100, 100)
)
robot.add_joint("elbow", "upper_arm", "forearm", SimulationJoint.revolute(Axis((180, 0, 150), (0, 0, 1)), -120, 120))

robot.add_joint(
    "wrist",
    "forearm",
    "gripper",
    SimulationJoint.revolute(Axis((330, 0, 150), (0, 0, 1)), -WRIST_LIMIT_DEGREES, WRIST_LIMIT_DEGREES),
)
robot.add_joint("lift", "base", "lift_carriage", SimulationJoint.prismatic(Axis((0, 0, 120), (0, 0, 1)), 0, 60))
robot.add_part(
    "floor",
    Part.cuboid(900, 800, 10, Location.translation(100, 0, -5)),
    SimulationBody.fixed(),
    collision_shape="convex_hull",
)
robot.add_part(
    "pickup_stand",
    Part.cuboid(14, 14, 82, Location.translation(330, 0, 41)),
    SimulationBody.fixed(),
    collision_shape="convex_hull",
)
robot.add_part(
    "box",
    Part.cuboid(20, 24, 24, Location.translation(330, 0, 94)),
    SimulationBody.dynamic(0.05),
    collision_shape="convex_hull",
)

recording = None
previous = (0, 0, 0, 0)
command_interval = 1 / 60
for shoulder, elbow, closure, lift, seconds in (
    (0, 0, 8, 0, 2),
    (0, 0, 8, 40, 2),
    (-35, -90, 8, 40, 4),
    (-35, -90, 0, 40, 4),
):
    pose = (shoulder, elbow, closure, lift)
    motion = None
    for step in range(math.ceil(seconds / command_interval)):
        elapsed = min((step + 1) * command_interval, seconds)
        fraction = min(elapsed / max(seconds - 1, command_interval), 1)
        eased = fraction * fraction * (3 - 2 * fraction)
        current = tuple(start + (end - start) * eased for start, end in zip(previous, pose))
        targets = (
            ("shoulder", current[0], 40, 30),
            ("elbow", current[1], 18, 4),
            ("wrist", -current[0] - current[1], 3, 30),
            ("left_finger", -current[2], 15, 100),
            ("right_finger", current[2], 15, 100),
            ("lift", current[3], 200, 50),
        )
        for name, target, effort, response_hz in targets:
            motor_target = max(-WRIST_LIMIT_DEGREES, min(WRIST_LIMIT_DEGREES, target)) if name == "wrist" else target
            robot.drive_joint(name, motor_target, SimulationMotor(effort, response_hz=response_hz))
        segment = robot.run_for(min(command_interval, seconds - step * command_interval))
        if motion is None:
            motion = segment
        else:
            motion.append(segment)
    previous = pose
    try:
        motion.check_no_collisions()
    except FailedError as error:
        print(error, file=sys.stderr)
    for name, target, _, _ in targets:
        try:
            motion.check_joint_position(name, target, 0.5)
        except FailedError as error:
            print(error, file=sys.stderr)
    if recording is None:
        recording = motion
    else:
        recording.append(motion)
print(robot.motion_recording(recording))
