# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""A 2 kg slider pushed by 10 N from rest: a = F/m, v = a·t and x = a·t²/2."""

from golf_py.system import CurrentSource, Mass, System, q


def build(method="rk4", timestep=1e-3):
    s = System("slider", timestep=timestep, method=method)
    block = Mass(s, "block", q(2, "kg"))
    push = CurrentSource(s, "push", block.node, q(10, "N"))
    s.monitor("top_speed", "max", block.node.across)
    return s, block, push


def main():
    s, block, _ = build()
    run = s.compile().run()
    run.advance(1.0)
    print(
        f"a = {run.value(block.node.accel)} m/s², v = {run.value(block.node.across)} m/s, x = {run.value(block.node.position)} m"
    )
    print("energy", run.energy())


if __name__ == "__main__":
    main()
