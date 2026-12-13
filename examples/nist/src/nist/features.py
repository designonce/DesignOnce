# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Machining features the NIST parts share, each cut into or added to a golf part.

A feature is placed by a `Location`, which `on(point, normal)` makes: its origin is on the face
the tool enters, and its +z points out of the material, towards the tool. A cut goes along -z from
the origin; a boss grows along +z from it. Sizes are in millimetres; `inch` and `thou` give
millimetres from inches.

A part keeps the sketches drawn in it. An outline is given as a function that draws its sketch in
the part it is passed and returns the sketch's handle.
"""

import math

from golf_py import Axis, Location, Part, Plane, Sketch

# How far a shape runs on past a face it must clear, such as a curved rim, or past where a later cut
# trims it.
CLEAR = 1.0
# The included angle of a twist drill's point, in degrees.
DRILL_POINT = 118.0


def inch(x):
    """`x` inches, in millimetres."""
    return x * 25.4


def thou(n):
    """`n` thousandths of an inch, in millimetres."""
    return inch(n / 1000)


def unit(v):
    """`v` scaled to length 1."""
    n = math.sqrt(sum(float(c) ** 2 for c in v))
    if n == 0:
        raise ValueError("a direction cannot be zero")
    return tuple(float(c) / n for c in v)


def on(point, normal, x_dir=None):
    """A location at `point` whose +z is `normal` (out of the material), and whose +x is `x_dir`,
    or a direction across `normal` where `x_dir` is not given."""
    z = unit(normal)
    if x_dir is None:
        x_dir = (1.0, 0.0, 0.0) if abs(z[0]) < 0.9 else (0.0, 1.0, 0.0)
    d = sum(float(x_dir[i]) * z[i] for i in range(3))
    x = unit(tuple(float(x_dir[i]) - d * z[i] for i in range(3)))
    return Plane(tuple(point), x, z).location()


def near(a, b, tol=1e-6):
    """Whether two lengths agree, to well under any size in the parts."""
    return abs(a - b) < tol


def made(build):
    """A new part holding what `build(part)` adds to it."""
    part = Part.empty()
    build(part)
    return part


def prism(outline, z0, z1):
    """A new part: the sketch `outline` draws on XY, extruded from height `z0` to `z1`."""
    return made(lambda p: outline(p).move_by(p, Location.translation(0, 0, z0)).extrude(p, z1 - z0))


def level(part, edge, z):
    """Whether an edge lies at height `z`: both its ends and its middle."""
    a, b = edge.ends(part)
    return near(a[2], z) and near(b[2], z) and near(edge.point_at(part, 0.5)[2], z)


def edges_at(part, z, inside=None):
    """The part's edges at height `z` whose middles `inside(x, y)` accepts (all of them when
    `inside` is `None`)."""
    found = []
    for edge in part.edges():
        if level(part, edge, z):
            x, y, _ = edge.point_at(part, 0.5)
            if inside is None or inside(x, y):
                found.append(edge)
    return found


def within(x0, x1, y0, y1, grow=0.0):
    """A test of whether a point (x, y) is in the rectangle from (x0, y0) to (x1, y1), grown by
    `grow` on each side."""
    return lambda x, y: x0 - grow <= x <= x1 + grow and y0 - grow <= y <= y1 + grow


def upright_edges(part, x, y, tol=1e-4):
    """The part's straight edges along z whose ends are both at (x, y)."""
    found = []
    for edge in part.edges().parallel_to(part, Axis.Z):
        a, b = edge.ends(part)
        if math.hypot(a[0] - x, a[1] - y) < tol and math.hypot(b[0] - x, b[1] - y) < tol:
            found.append(edge)
    return found


def tool(outline, depth, at):
    """A cutting tool from the sketch `outline` draws: a prism from the location to `depth` below
    it."""
    return made(lambda p: outline(p).move_by(p, at * Location.translation(0, 0, -depth)).extrude(p, depth))


def drill(diameter, depth, at):
    """A drill: a cylinder `depth` long below the location, with a `DRILL_POINT` cone past it."""
    r = diameter / 2
    tip = r / math.tan(math.radians(DRILL_POINT / 2))
    profile = [(0.0, 0.0), (r, 0.0), (r, -depth), (0.0, -depth - tip)]
    solid = made(lambda p: Sketch.polygon(p, profile).revolve_about(p, Axis((0, 0, 0), (0, 0, 1)), (1, 0, 0)))
    solid.move_by(at)
    return solid


def hole(part, at, diameter, depth=None, bottom="flat"):
    """A hole `diameter` across along the -z of `at`, one location or a list: `depth` deep to the
    end of its straight wall, or through the part when `depth` is `None`. `bottom` is "flat" or
    "drill-point"; a through hole is always cut flat."""
    spots = at if isinstance(at, list) else [at]
    if depth is not None and bottom == "drill-point":
        part.cut_all([drill(diameter, depth, a) for a in spots])
    else:
        part.hole(spots, radius=diameter / 2, depth=depth)


def counterbore(part, at, diameter, bore_diameter, bore_depth, depth=None, bottom="flat"):
    """A hole as `hole` cuts it, with a counterbore `bore_diameter` across and `bore_depth` deep
    at its entry."""
    spots = at if isinstance(at, list) else [at]
    if depth is not None and bottom == "drill-point":

        def bore(p):
            return Sketch.circle(p, bore_diameter / 2)

        part.cut_all([drill(diameter, depth, a) for a in spots] + [tool(bore, bore_depth, a) for a in spots])
    else:
        part.counter_bore_hole(
            spots, radius=diameter / 2, bore_radius=bore_diameter / 2, bore_depth=bore_depth, depth=depth
        )


def pocket(part, at, width, length, depth, corner_radius=0.0):
    """A pocket `width` along the location's x, `length` along its y and `depth` deep, with
    `corner_radius` at its four upright corners (0 for sharp ones)."""

    def outline(p):
        if corner_radius > 0:
            return Sketch.rounded_rectangle(p, width, length, corner_radius)
        return Sketch.rectangle(p, width, length)

    part.cut(tool(outline, depth, at))


def step(part, at, width, length, depth):
    """A rectangle `width` by `length` cut `depth` deep, open on at least one side of the part."""
    part.cut(tool(lambda p: Sketch.rectangle(p, width, length), depth, at))


def slot(part, at, length, width, depth):
    """A slot with round ends, `length` overall along the location's x and `width` across, `depth`
    deep."""
    part.cut(tool(lambda p: Sketch.slot_overall(p, length, width), depth, at))


def boss(part, at, diameter, height):
    """A round boss `diameter` across, standing `height` along the location's +z from its origin."""
    solid = made(lambda p: Sketch.circle(p, diameter / 2).extrude(p, height))
    solid.move_by(at)
    part.fuse(solid)


def across(direction):
    """A unit vector at right angles to `direction`."""
    z = unit(direction)
    x = (1.0, 0.0, 0.0) if abs(z[0]) < 0.9 else (0.0, 1.0, 0.0)
    d = sum(x[i] * z[i] for i in range(3))
    return unit(tuple(x[i] - d * z[i] for i in range(3)))


def turned_profile(profile, axis_origin=(0.0, 0.0, 0.0), axis_direction=(0.0, 0.0, 1.0)):
    """A new part turned about an axis from `profile`, a closed list of `(radius, z)` points with
    z along the axis."""
    axis = Axis(tuple(axis_origin), unit(axis_direction))
    points = [(float(r), float(z)) for r, z in profile]
    return made(lambda p: Sketch.polygon(p, points).revolve_about(p, axis, across(axis_direction)))
