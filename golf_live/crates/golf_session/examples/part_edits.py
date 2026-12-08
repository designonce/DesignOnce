# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import sys

from golf_py import Axis, CurveKind, Location, Part, Run


def main(show):
    run = Run()
    part = Part.cuboid(40, 30, 10)
    for step in range(20):
        top = part.faces().highest(part, Axis.Z)
        if step == 0:
            part.shell(2, top)
        elif step in (3, 6):
            x = -6 if step == 3 else 6
            tool = Part.cylinder(2, 20, at=Location.translation(x, 0, 0))
            part.cut(tool)
        elif step in (4, 7):
            rings = part.edges().of_kind(part, CurveKind.Circle).highest(part, Axis.X).lowest(part, Axis.Z)
            assert len(rings) == 1
            part.fillet(rings, 0.25)
        else:
            part.move_by(Location.translation(0, 0.125, 0))
        if show:
            run.show(part)
    print(f"faces={len(part.faces())} edges={len(part.edges())}")


if __name__ == "__main__":
    case = sys.argv[1]
    assert case in ("script", "script-show")
    main(case == "script-show")
