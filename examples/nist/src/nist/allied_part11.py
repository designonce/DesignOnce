# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Allied-Signal part 11, a pocketed cover plate, modelled in golf.

The part is from NIST's Engineering Design Model Repository (EDMR),
https://github.com/usnistgov/engineering-design-models/tree/dc4ed1c352bfa7fa0976c6abc6074a7a40aa1d5a/models/Allied-Signal/part11.
NIST is the source of the design; this script is a changed version of it: an agent rebuilt the
shape from measurements of NIST's STEP file. The result matches the STEP file's volume, area,
centre and bounding box to 1e-5. The NIST notice and disclaimer are in this project's README.md.

NIST drew the part in inches. Sizes are in millimetres: `inch` and `thou` (thousandths of an inch)
give the drawn sizes in millimetres, and the few sizes written in millimetres are measured ones that
are not whole thousandths of an inch.

Coordinates are the real part's: x across the plate's length (symmetric about x = 0), y front (-) to
back (+), z up; the rim recess floor is at z = 0.

    uv run golf build nist.allied_part11:build
    uv run golf export step --model build/allied_part11 --out build/exports/allied_part11.step
"""

import math

from golf_py import Axis, Location, Part, Sketch, SketchCurve

from nist.features import CLEAR, counterbore, inch, on, step, thou

# --- Plate stock -------------------------------------------------------------------------------
plate_length = inch(11.154)  # along x, centred on x = 0
plate_y_front = inch(-1.001)  # front face
plate_y_back = inch(1.797)  # back face
plate_top_z = thou(121)  # top of the rim
plate_thickness = thou(536)  # top to bottom

# --- Notch through the back edge ---------------------------------------------------------------
notch_width = inch(5.202)  # along x, centred
notch_depth = thou(760)  # into the plate from the back face

# --- Rim recess (shallow pocket in the top) ----------------------------------------------------
rim_depth = thou(121)  # recess floor is the z = 0 datum
rim_wall = thou(71)  # rim at the ends and the front
rim_wall_back = thou(72)  # rim along the back face
notch_rim_wall_x = thou(67)  # rim beside the notch's sides
notch_rim_wall_y = thou(72)  # rim along the notch's front
rim_corner_r = thou(135)  # recess inside corners

# --- Deep pockets, one each side of the centre island ------------------------------------------
pocket_depth = thou(305)  # below the recess floor
island_width = inch(1 / 2)  # web between the two deep pockets
island_corner_r = thou(200)  # pocket corners at the island
pocket_y_front = thou(-683)  # front wall of the pockets
pocket_y_back = thou(718)  # back wall of the main part of the pockets
pocket_x_end = inch(4.946)  # outer end of the main part of the pockets
pocket_front_corner_r = thou(200)  # outer front corners
end_relief_y = thou(-58)  # centre y of the arc at the pocket's outer end
end_relief_r = thou(200)  # its radius (tangent to the end wall)
end_step = thou(92)  # how far the end wall steps in above the arc
pocket_end_wall = thou(137)  # plate end to the pocket's wing end
wing_y_front = thou(284)  # wing (part of the pocket behind the end) front wall
wing_y_back = inch(1.481)  # wing back wall
wing_x_inner = inch(3.249)  # wing inner wall
wing_corner_r = thou(360)  # wing outer corners
wing_root_r = thou(385)  # round at the wing root (corner of material)
wing_relief_r = thou(200)  # relief at the wing's inner back corner
wing_relief_overshoot = thou(20)  # how far it passes the wing's back wall
tab_x = inch(1.585)  # centre of the tabs standing into the pockets
tab_width = thou(200)
tab_root_r = thou(200)
front_tab_length = thou(351)
back_tab_length = thou(350)

# --- Centre island: lowered top, square pad and two holes --------------------------------------
centre_depth = thou(110)  # island top below the recess floor
pad_y = thou(18)  # centre of the pad (and its counterbored hole)
pad_width = thou(360)  # along x
pad_length = thou(370)  # along y
pad_corner_r = thou(100)
island_hole_d = thou(281)
island_hole_pitch = thou(360)  # from the pad centre, each way along y
island_hole_apex_depth = thou(215)  # below the island top to the cone's apex
island_hole_apex_offset = thou(20)  # apex off the hole axis, away from the pad
island_hole_point = 135.0  # included angle of the bottom cone

# --- Counterbored holes from the bottom ---------------------------------------------------------
cb_hole_d = thou(172)
cb_d = thou(260)
cb_depth = thou(215)
cb_back_x = inch(5.384)
cb_back_y = inch(1.604)
cb_front_x = inch(5.368)
cb_front_y = thou(-587)
cb_notch_x = inch(2.789)
cb_notch_y = inch(1.382)
blind_hole_depth = thou(321)  # the right front hole stops short of the recess floor

# --- Drilled holes in the recess floor at each end ----------------------------------------------
dowel_x = inch(5.306)
dowel_y = 0.0
dowel_d = 4.94284  # measured
dowel_point_depth = thou(300)  # recess floor to the point's apex
dowel_point = 135.0
dowel_right_apex_offset = thou(1)  # the right hole's apex sits this far off its axis, towards x = 0

# --- Countersunk holes in the back face ---------------------------------------------------------
side_hole_x = inch(3.1)
side_hole_z = thou(-209)
side_hole_d = 3.4163  # measured
side_hole_point_depth = thou(522)  # back face to the point's apex
side_hole_point = 135.0
side_csk_d = 4.341576  # measured
side_csk_angle = 120.0

# --- Derived ------------------------------------------------------------------------------------
half_x = plate_length / 2
floor_z = plate_top_z - rim_depth
bottom_z = plate_top_z - plate_thickness
notch_y = plate_y_back - notch_depth
island_half = island_width / 2
side_hole_depth = side_hole_point_depth - (side_hole_d / 2) / math.tan(math.radians(side_hole_point / 2))
centre_half = island_half + 2 * island_corner_r  # inside the deep pockets: leaves no face


def outline(corners):
    """A closed outline of straight edges between `corners`. Each corner is ("v", point, radius),
    rounded to `radius` where it is above 0, or ("a", centre, start, end), an arc of its own."""
    n = len(corners)

    def before(i):
        c = corners[(i - 1) % n]
        return c[1] if c[0] == "v" else c[3]

    def after(i):
        c = corners[(i + 1) % n]
        return c[1] if c[0] == "v" else c[2]

    ends = []
    for i, c in enumerate(corners):
        if c[0] == "a":
            _, centre, a, b = c
            ends.append((a, b, SketchCurve.arc_through(a, arc_middle(centre, a, b), b)))
            continue
        _, p, r = c
        if r <= 0:
            ends.append((p, p, None))
            continue
        u1 = unit2((before(i)[0] - p[0], before(i)[1] - p[1]))
        u2 = unit2((after(i)[0] - p[0], after(i)[1] - p[1]))
        half = math.acos(max(-1.0, min(1.0, u1[0] * u2[0] + u1[1] * u2[1]))) / 2
        t = r / math.tan(half)
        bisector = unit2((u1[0] + u2[0], u1[1] + u2[1]))
        centre = (p[0] + bisector[0] * r / math.sin(half), p[1] + bisector[1] * r / math.sin(half))
        t1 = (p[0] + u1[0] * t, p[1] + u1[1] * t)
        t2 = (p[0] + u2[0] * t, p[1] + u2[1] * t)
        m = (centre[0] - bisector[0] * r, centre[1] - bisector[1] * r)
        ends.append((t1, t2, SketchCurve.arc_through(t1, m, t2)))
    curves = []
    for i in range(n):
        _, end, curve = ends[i]
        if curve is not None:
            curves.append(curve)
        following = ends[(i + 1) % n][0]
        if math.hypot(following[0] - end[0], following[1] - end[1]) > 1e-9:
            curves.append(SketchCurve.line(end, following))
    return Sketch.from_curves(curves)


def unit2(v):
    """The 2D vector `v` scaled to length 1."""
    n = math.hypot(v[0], v[1])
    return (v[0] / n, v[1] / n)


def arc_middle(centre, a, b):
    """The middle of the shorter arc from `a` to `b` about `centre`."""
    r = math.hypot(a[0] - centre[0], a[1] - centre[1])
    t0 = math.atan2(a[1] - centre[1], a[0] - centre[0])
    t1 = math.atan2(b[1] - centre[1], b[0] - centre[0])
    sweep = (t1 - t0 + math.pi) % (2 * math.pi) - math.pi
    t = t0 + sweep / 2
    return (centre[0] + r * math.cos(t), centre[1] + r * math.sin(t))


def cut_prism(part, sketch, entry_z, depth):
    """Cuts `sketch` (on XY) from `CLEAR` above `entry_z` to `depth` below it."""
    tool = sketch.extrude(depth + CLEAR)
    tool.move_by(Location.translation(0, 0, entry_z - depth))
    part.cut(tool)


def drill_tool(at, diameter, depth, point_angle, csk_diameter=None, csk_angle=None):
    """A drill's tool at `at` (cutting along -z): a straight wall `depth` deep with a cone point of
    `point_angle`, and a countersink at the entry where `csk_diameter` is given."""
    r = diameter / 2
    tip = r / math.tan(math.radians(point_angle / 2))
    if csk_diameter is None:
        profile = [(0.0, CLEAR), (r, CLEAR), (r, -depth), (0.0, -depth - tip)]
    else:
        k = math.tan(math.radians(csk_angle / 2))
        rc = csk_diameter / 2
        profile = [
            (0.0, CLEAR),
            (rc + CLEAR * k, CLEAR),
            (rc, 0.0),
            (r, -(rc - r) / k),
            (r, -depth),
            (0.0, -depth - tip),
        ]
    tool = Sketch.polygon(profile).revolve_about(Axis((0, 0, 0), (0, 0, 1)), (1, 0, 0))
    tool.move_by(at)
    return tool


def offset_point_hole(part, x, y, top_z, diameter, apex_depth, point_angle, apex_dx=0.0, apex_dy=0.0):
    """A blind hole from `top_z` down, `diameter` across, ending in a cone of `point_angle` whose
    apex is `apex_depth` below `top_z` and (`apex_dx`, `apex_dy`) off the hole's axis."""
    slope = math.tan(math.radians(90 - point_angle / 2))  # rise of the cone per unit radius
    apex_z = top_z - apex_depth
    h = apex_depth + CLEAR
    cone = Sketch.polygon([(0.0, 0.0), (h / slope, h), (0.0, h)]).revolve_about(Axis((0, 0, 0), (0, 0, 1)), (1, 0, 0))
    cone.move_by(Location.translation(x + apex_dx, y + apex_dy, apex_z))
    tool = Part.cylinder(diameter / 2, h + CLEAR, at=Location.translation(x, y, apex_z + (h - CLEAR) / 2))
    tool.intersect(cone)
    part.cut(tool)


def build():
    # --- Plate and notch ----------------------------------------------------------------------------
    part = Part.cuboid(
        plate_length,
        plate_y_back - plate_y_front,
        plate_thickness,
        at=Location.translation(0, (plate_y_front + plate_y_back) / 2, plate_top_z - plate_thickness / 2),
    )
    step(
        part,
        on((0, plate_y_back - notch_depth / 2, plate_top_z), (0, 0, 1)),
        width=notch_width,
        length=notch_depth,
        depth=plate_thickness,
    )

    # --- Rim recess ---------------------------------------------------------------------------------
    rx = half_x - rim_wall
    ry0 = plate_y_front + rim_wall
    ry1 = plate_y_back - rim_wall_back
    nx = notch_width / 2 + notch_rim_wall_x
    ny = notch_y - notch_rim_wall_y
    rim = outline(
        [
            ("v", (-rx, ry0), rim_corner_r),
            ("v", (rx, ry0), rim_corner_r),
            ("v", (rx, ry1), rim_corner_r),
            ("v", (nx, ry1), rim_corner_r),
            ("v", (nx, ny), 0.0),
            ("v", (-nx, ny), 0.0),
            ("v", (-nx, ry1), rim_corner_r),
            ("v", (-rx, ry1), rim_corner_r),
        ]
    )
    cut_prism(part, rim, plate_top_z, rim_depth)

    # --- Deep pockets -------------------------------------------------------------------------------
    wing_x = half_x - pocket_end_wall
    step_x = pocket_x_end - end_step
    relief_cx = pocket_x_end - end_relief_r
    relief_top_y = end_relief_y + math.sqrt(end_relief_r**2 - (step_x - relief_cx) ** 2)
    wing_relief_cx = wing_x_inner + wing_relief_r
    wing_relief_cy = wing_y_back + wing_relief_overshoot - wing_relief_r
    wing_relief_x = wing_relief_cx + math.sqrt(wing_relief_r**2 - (wing_y_back - wing_relief_cy) ** 2)
    for s in (-1, 1):
        tab_in = s * (tab_x - tab_width / 2)
        tab_out = s * (tab_x + tab_width / 2)
        pocket = outline(
            [
                ("v", (s * island_half, pocket_y_front), island_corner_r),
                ("v", (tab_in, pocket_y_front), tab_root_r),
                ("v", (tab_in, pocket_y_front + front_tab_length), 0.0),
                ("v", (tab_out, pocket_y_front + front_tab_length), 0.0),
                ("v", (tab_out, pocket_y_front), tab_root_r),
                ("v", (s * pocket_x_end, pocket_y_front), pocket_front_corner_r),
                ("a", (s * relief_cx, end_relief_y), (s * pocket_x_end, end_relief_y), (s * step_x, relief_top_y)),
                ("v", (s * step_x, wing_y_front), 0.0),
                ("v", (s * wing_x, wing_y_front), wing_corner_r),
                ("v", (s * wing_x, wing_y_back), wing_corner_r),
                (
                    "a",
                    (s * wing_relief_cx, wing_relief_cy),
                    (s * wing_relief_x, wing_y_back),
                    (s * wing_x_inner, wing_relief_cy),
                ),
                ("v", (s * wing_x_inner, pocket_y_back), wing_root_r),
                ("v", (tab_out, pocket_y_back), tab_root_r),
                ("v", (tab_out, pocket_y_back - back_tab_length), 0.0),
                ("v", (tab_in, pocket_y_back - back_tab_length), 0.0),
                ("v", (tab_in, pocket_y_back), tab_root_r),
                ("v", (s * island_half, pocket_y_back), island_corner_r),
            ]
        )
        cut_prism(part, pocket, floor_z, pocket_depth)

    # --- Centre: island top lowered round a square pad ----------------------------------------------
    centre_y = (pocket_y_front + pocket_y_back) / 2
    centre = Sketch.rectangle(2 * centre_half, pocket_y_back - pocket_y_front).translated(
        0, centre_y
    ) - Sketch.rounded_rectangle(pad_width, pad_length, pad_corner_r).translated(0, pad_y)
    cut_prism(part, centre, floor_z, centre_depth)

    # Island holes: a straight wall ending in a 135° cone whose apex sits off the hole's axis, away from the pad.
    island_top_z = floor_z - centre_depth
    for sign in (1, -1):
        offset_point_hole(
            part,
            0.0,
            pad_y + sign * island_hole_pitch,
            island_top_z,
            island_hole_d,
            island_hole_apex_depth,
            island_hole_point,
            apex_dy=sign * island_hole_apex_offset,
        )

    # --- Counterbored holes from the bottom ---------------------------------------------------------
    up_from_bottom = (0, 0, -1)
    for x, y, depth in (
        (-cb_back_x, cb_back_y, None),
        (cb_back_x, cb_back_y, None),
        (-cb_front_x, cb_front_y, None),
        (cb_front_x, cb_front_y, blind_hole_depth),
        (-cb_notch_x, cb_notch_y, None),
        (cb_notch_x, cb_notch_y, None),
        (0.0, pad_y, None),
    ):
        counterbore(
            part,
            on((x, y, bottom_z), up_from_bottom),
            diameter=cb_hole_d,
            bore_diameter=cb_d,
            bore_depth=cb_depth,
            depth=depth,
            bottom="flat",
        )

    # --- Drilled holes with 135° points in the recess floor -----------------------------------------
    offset_point_hole(part, -dowel_x, dowel_y, floor_z, dowel_d, dowel_point_depth, dowel_point)
    offset_point_hole(
        part, dowel_x, dowel_y, floor_z, dowel_d, dowel_point_depth, dowel_point, apex_dx=-dowel_right_apex_offset
    )

    # --- Countersunk holes in the back face ---------------------------------------------------------
    for x in (-side_hole_x, side_hole_x):
        at = on((x, plate_y_back, side_hole_z), (0, 1, 0))
        part.cut(drill_tool(at, side_hole_d, side_hole_depth, side_hole_point, side_csk_d, side_csk_angle))
    return part
