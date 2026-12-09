# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""NIST CTC 1, a footed test plate with a hex boss, modelled in golf.

The part is test case 1 of NIST's MBE PMI combined test cases (CTC), from
https://www.nist.gov/document/nist-pmi-step-files. NIST is the source of the design; this script is
a changed version of it: an agent rebuilt the shape from measurements of NIST's STEP file, without
its PMI. The result matches the STEP file's volume, area, centre and bounding box to 4e-5.

Axes as the real part: x along the plate's length, y across, z up; plate top at z = 0, the hex boss
on top, the feet hanging below to z = -total_height.

    uv run golf build nist.ctc_01:build
    uv run golf export step --model build/ctc_01 --out build/exports/ctc_01.step
"""

import math

from golf_py import CurveKind, Location, Part, Plane, Sketch, SketchCurve

from nist import logo
from nist.features import CLEAR, edges_at, hole, near, on, pocket, prism, slot, step, upright_edges

# --- Body -------------------------------------------------------------------------------------
plate_length = 800.0  # along x
plate_width = 450.0  # along y, across the feet
plate_t = 50.0  # the plate between the feet
foot_height = 50.0  # how far the feet hang below the plate
waist_width = 250.0  # the plate's width between the feet, and the channel under it
foot_length = 150.0  # each foot's length along x
corner_radius = 50.0  # three outer corners
corner_chamfer = 50.0  # the +x +y outer corner
waist_fillet = 25.0  # inside corners where the waist meets the feet
foot_fillet = 10.0  # where the feet meet the plate's underside

# --- Holes through the feet -------------------------------------------------------------------
foot_hole_d = 35.0
foot_hole_end_wall = 57.5  # from the hole to the plate's end
foot_hole_side_wall = 32.5  # from the hole to the plate's side

# --- Hex boss ---------------------------------------------------------------------------------
hex_flats = 100.0
hex_height = 50.0
hex_chamfer = 5.0
hex_fillet = 5.0

# --- Notches in the +y side of the waist ------------------------------------------------------
notch_x = 150.0
notch_width = 85.0
notch_depth = 25.0
notch_corner_r = 10.0

# --- Through holes ----------------------------------------------------------------------------
bolt_hole_d = 25.0
bolt_hole_x = 160.0
bolt_hole_wall = 42.5  # from the notch's floor to the hole

# --- V notches in the -y side of the waist ----------------------------------------------------
vnotch_x = 110.0
vnotch_angle = 60.0  # included angle
vnotch_depth = 40.0  # from the side to the bottom of the round
vnotch_tip_r = 10.0

# --- Slot (-x) and pocket (+x), through the plate ---------------------------------------------
slot_length = 120.0
slot_width = 40.0
slot_end_wall = 55.0
pocket_length = 100.0  # along x
pocket_width = 50.0
pocket_corner_r = 10.0
pocket_end_wall = 65.0

# --- Drilled holes into the -y side -----------------------------------------------------------
side_hole_x = 30.0
side_hole_d = 20.0
side_hole_depth = 45.0
side_hole_top_wall = 15.0

# --- Engraved NIST logo on the +x end ---------------------------------------------------------
text_y = -115.0  # the N's bottom left corner
text_z = -36.25
text_height = 22.5
text_depth = 2.0

# --- Derived --------------------------------------------------------------------------------
half_l = plate_length / 2
half_w = plate_width / 2
half_waist = waist_width / 2
total_height = plate_t + foot_height
recess_x = half_l - foot_length  # inner end of each foot


def build():
    # Block, then the recesses beside the waist, through the whole height.
    part = Part.cuboid(plate_length, plate_width, total_height, at=Location.translation(0, 0, -total_height / 2))
    recess_len = 2 * recess_x
    recess_y = (plate_width - waist_width) / 2
    for sy in (-1, 1):
        step(
            part,
            on((0, sy * (half_w - recess_y / 2), 0), (0, 0, 1)),
            width=recess_len,
            length=recess_y,
            depth=total_height,
        )

    # Outer corners of the feet: the four at the plate's ends (but the +x +y one) and the four at
    # the recesses are rounded; the +x +y one is chamfered.
    corners = [(sx * half_l, sy * half_w) for sx, sy in ((-1, -1), (1, -1), (-1, 1))]
    corners += [(sx * recess_x, sy * half_w) for sx in (-1, 1) for sy in (-1, 1)]
    part.fillet([upright_edges(part, x, y)[0] for x, y in corners], corner_radius)
    part.chamfer([upright_edges(part, half_l, half_w)[0]], corner_chamfer)

    # Inside corners where the waist meets the feet, rounded through the whole height before the
    # underside is cut, so each root corner below is a vertex of three edges.
    edges = [e for sx in (-1, 1) for sy in (-1, 1) for e in upright_edges(part, sx * recess_x, sy * half_waist)]
    part.fillet(edges, waist_fillet)

    # Underneath: the channel along the plate between the feet, and the gap between the feet's ends.
    bottom = on((0, 0, -total_height), (0, 0, -1))
    step(part, bottom, width=plate_length, length=waist_width, depth=foot_height)
    step(part, bottom, width=recess_len, length=plate_width, depth=foot_height)

    # Where the feet meet the plate's underside.
    for sx in (-1, 1):
        for sy in (-1, 1):
            part.fuse(foot_root(sx, sy))

    # Holes through the feet.
    foot_hole_r = foot_hole_d / 2
    for sx in (-1, 1):
        for sy in (-1, 1):
            x = sx * (half_l - foot_hole_end_wall - foot_hole_r)
            y = sy * (half_w - foot_hole_side_wall - foot_hole_r)
            hole(part, on((x, y, 0), (0, 0, 1)), diameter=foot_hole_d)

    # Hex boss, chamfered at the top and filleted at its root.
    hex_r = hex_flats / math.sqrt(3)
    hex_pts = [
        (hex_r * math.cos(math.radians(30 + 60 * k)), hex_r * math.sin(math.radians(30 + 60 * k))) for k in range(6)
    ]
    part.fuse(prism(Sketch.polygon(hex_pts), -CLEAR, hex_height))
    part.chamfer(edges_at(part, hex_height), hex_chamfer)
    root_edges = part.edges().filter_by(
        part,
        lambda e: (
            e.kind(part) == CurveKind.Line
            and all(near(p[2], 0) and near(math.hypot(p[0], p[1]), hex_r) for p in e.ends(part))
        ),
    )
    part.fillet(list(root_edges), hex_fillet)

    # Notches in the +y side of the waist.
    for sx in (-1, 1):
        outline = Sketch.rounded_rectangle(notch_width, 2 * notch_depth, notch_corner_r)
        part.cut(prism(outline.translated(sx * notch_x, half_waist), -plate_t - CLEAR, CLEAR))

    # Through holes, placed by the wall they leave below the notches.
    bolt_hole_y = half_waist - notch_depth - bolt_hole_wall - bolt_hole_d / 2
    for sx in (-1, 1):
        for sy in (-1, 1):
            hole(part, on((sx * bolt_hole_x, sy * bolt_hole_y, 0), (0, 0, 1)), diameter=bolt_hole_d)

    # V notches in the -y side of the waist.
    half_angle = math.radians(vnotch_angle / 2)
    for sx in (-1, 1):
        cx = sx * vnotch_x
        cy = -half_waist + vnotch_depth - vnotch_tip_r
        tl = (cx - vnotch_tip_r * math.cos(half_angle), cy + vnotch_tip_r * math.sin(half_angle))
        tr = (cx + vnotch_tip_r * math.cos(half_angle), cy + vnotch_tip_r * math.sin(half_angle))
        y_end = -half_waist - CLEAR
        run = (tl[1] - y_end) / math.cos(half_angle)
        bl = (tl[0] - run * math.sin(half_angle), y_end)
        br = (tr[0] + run * math.sin(half_angle), y_end)
        outline = Sketch.from_curves(
            [
                SketchCurve.arc_through(tl, (cx, cy + vnotch_tip_r), tr),
                SketchCurve.line(tr, br),
                SketchCurve.line(br, bl),
                SketchCurve.line(bl, tl),
            ]
        )
        part.cut(prism(outline, -plate_t - CLEAR, CLEAR))

    # Slot and pocket, through the plate, placed by the walls they leave at the ends.
    slot_x = -(half_l - slot_end_wall - slot_length / 2)
    slot(part, on((slot_x, 0, 0), (0, 0, 1)), length=slot_length, width=slot_width, depth=plate_t)
    pocket_x = half_l - pocket_end_wall - pocket_length / 2
    pocket(
        part,
        on((pocket_x, 0, 0), (0, 0, 1)),
        width=pocket_length,
        length=pocket_width,
        depth=plate_t,
        corner_radius=pocket_corner_r,
    )

    # Drilled holes into the -y side.
    side_hole_z = -(side_hole_top_wall + side_hole_d / 2)
    for sx in (-1, 1):
        hole(
            part,
            on((sx * side_hole_x, -half_waist, side_hole_z), (0, -1, 0)),
            diameter=side_hole_d,
            depth=side_hole_depth,
            bottom="drill-point",
        )

    # Engraved NIST logo on the +x end.
    logo.engrave(part, on((half_l, text_y, text_z), (1, 0, 0), (0, 1, 0)), text_height, text_depth)
    return part


def foot_root(sx, sy):
    """The round where the foot at (`sx`, `sy`) meets the plate's underside: a quarter-round along
    the foot's inner side and one along its inner end, the two meeting at 45 degrees at the foot's
    corner, the end one cut back by the round of the waist corner."""
    r = foot_fillet
    x0, y0, zc = sx * recess_x, sy * half_waist, -plate_t - r
    xi, yi = x0 - sx * r, y0 - sy * r  # where the two quarter-rounds' axes cross
    z_lo = -plate_t - r

    side = prism(Sketch.polygon([(xi, yi), (sx * half_l, yi), (sx * half_l, y0), (x0, y0)]), z_lo, z_lo + r)
    side.cut(rod((-half_l - half_w - CLEAR, yi, zc), (1, 0, 0)))
    end_outline = Sketch.polygon([(xi, yi), (x0, y0), (x0, y0 + sy * waist_fillet), (xi, y0 + sy * waist_fillet)])
    end = prism(end_outline, z_lo, z_lo + r)
    end.cut(rod((xi, -half_l - half_w - CLEAR, zc), (0, 1, 0)))
    waist_corner = Part.cylinder(
        waist_fillet, 2 * (r + CLEAR), at=Location.translation(x0 - sx * waist_fillet, y0 + sy * waist_fillet, z_lo)
    )
    end.cut(waist_corner)
    side.fuse(end)
    return side


def rod(origin, along):
    """A cylinder `foot_fillet` in radius from `origin` along x or y, longer than the part."""
    x_dir = (0, 1, 0) if along[0] else (1, 0, 0)
    circle = Sketch.circle(foot_fillet).moved(Plane(origin, x_dir, along).location())
    return circle.extrude(2 * (half_l + half_w + CLEAR))
