# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""A Rust call that runs long while holding the interpreter: meshing a sphere very finely."""

ball = Part.sphere(50)
mesh = ball.mesh(1e-7, 0.5)
show(ball)
