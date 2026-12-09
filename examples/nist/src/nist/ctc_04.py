# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""NIST CTC 4, a tapered cover plate with an underside boss, modelled in golf.

The part is test case 4 of NIST's MBE PMI combined test cases (CTC), from
https://www.nist.gov/document/nist-pmi-step-files. NIST is the source of the design; this script is
a changed version of it: an agent rebuilt the shape from measurements of NIST's STEP file, without
its PMI. The result matches the STEP file's volume, area, centre and bounding box to 5e-5.

The plate lies on z = 0 with its top at `plate_thickness`, runs from y = 0 and is symmetric about
x = 0. The boss and everything on it hang below z = 0. Every size and position below is in
millimetres (angles in degrees), and every feature is placed from these numbers alone.

    uv run golf build nist.ctc_04:build
    uv run golf export step --model build/ctc_04 --out build/exports/ctc_04.step
"""

import math

from golf_py import Axis, CurveKind, Plane, Sketch

from nist import logo
from nist.features import CLEAR, counterbore, edges_at, hole, level, near, on, prism, slot, within

# Plate: a wide end, a taper and a narrow neck, in that order along y.
plate_width = 500.0
plate_neck_width = 350.0
plate_wide_length = 400.0
plate_taper_length = 130.0
plate_neck_length = 250.0
plate_thickness = 30.0
plate_corner_radius = 25.0

# Countersunk holes round the rim, through the plate from its top.
rim_hole_diameter = 14.0
rim_csk_depth = 3.0  # a 90 degree countersink, as a chamfer of the hole's mouth
rim_margin = 20.0  # hole centres from the plate's edge
rim_pitch = 75.0
rim_row_first_x = 35.0  # the end rows' first holes, from the centre line
rim_side_first_y = 60.0  # the wide sides' first holes, from y = 0
rim_neck_first = 70.0  # the neck sides' first holes, from the far end
rim_taper_1_y = 35.0  # the taper's two holes: along y from the taper's start,
rim_taper_1_margin = 19.755694  # and square in from the tapered edge
rim_taper_2_y = 100.0
rim_taper_2_margin = 20.188787

# Two blind drilled holes in the plate's underside, one at each end.
dowel_diameter = 12.1
dowel_depth = 15.0
dowel_edge = 26.412  # from the plate's side edge
dowel_1_y = 25.0  # the +x one, from y = 0
dowel_2_end = 27.905  # the -x one, from the far end

# Boss under the plate: the plate's outline moved in by `boss_margin`.
boss_margin = 55.0
boss_height = 40.0
boss_corner_radius = 13.0
boss_base_fillet = 5.0  # where the boss meets the plate
boss_edge_fillet = 5.0  # round the boss's free face

# Two pockets in the plate's top, each placed by the walls it leaves.
pocket_web = 80.0  # between the two pockets
pocket_side_wall = 70.0  # to the plate's wide side
pocket_taper_wall = 70.967  # to the plate's tapered side, square to it
pocket_neck_wall = 60.0  # to the neck's side
pocket_start = 87.702  # to the plate's y = 0 edge
pocket_length = 600.0
pocket_depth = 15.811
pocket_radius = 5.0  # of its corners and of its floor fillet

# Slot in the boss's free face, open through the boss's y = 0 side.
slot_width = 50.0
slot_reach = 175.0  # from the boss's side to the slot's round end
slot_depth = 25.125
slot_floor_fillet = 2.5

# Two tapered pockets in the boss's free face.
tpocket_x = 116.5  # centre line, from the part's
tpocket_y = 273.0
tpocket_width = 75.0
tpocket_end_width = 31.0
tpocket_straight = 65.0  # length of the parallel part
tpocket_taper = 65.0  # length of the tapered part
tpocket_depth = 26.25
tpocket_radius = 5.0  # of its corners and of its floor fillet
tpocket_chamfer = 5.0  # round its mouth

# Two blocks on the boss's free face, each with a round-bottomed channel along y.
block_y = 380.0  # the first block's centre
block_pitch = 200.0
block_width = 80.0
block_length = 150.0
block_height = 50.0
block_corner_radius = 4.0
block_base_fillet = 4.0
channel_width = 25.0
channel_depth = 37.5  # to the top of its round floor
block_hole_diameter = 6.647
block_hole_depth = 25.0
block_hole_pitch = 45.0
cross_hole_diameter = 10.0
cross_hole_height = 12.0  # from the block's free face

# Two wedge lugs on the boss's free face, with holes square to their sloping faces.
lug_x = 95.0  # centre line, from the part's
lug_tip_y = 75.0  # the round end's tip
lug_width = 60.0
lug_length = 150.0  # from the tip to where the slope meets the boss
lug_angle = 22.0  # of the slope from the boss's face
lug_base_fillet = 5.0
lug_hole_diameter = 10.106
lug_hole_depth = 30.0
lug_hole_span = 95.0  # between the two drilled holes, along the slope
lug_bore_offset = 30.0  # the first counterbore from the first drilled hole, along the slope
lug_bore_pitch = 35.0
lug_bore_diameter = 20.0
lug_bore_depth = 20.0
lug_bolt_diameter = 12.0
lug_bolt_depth = 40.0  # from the slope to the end of the hole's straight wall

# NIST's logo, engraved in the plate's y = 0 edge. It reads upside down from outside the part, as
# on NIST's part: (logo_x, logo_z) is the N's bottom left corner, and the text runs towards -x.
logo_x = 180.0
logo_z = 22.5
logo_height = 15.0  # cap height
logo_depth = 2.0


# Derived.
half_w = plate_width / 2
half_n = plate_neck_width / 2
y_taper = plate_wide_length  # where the taper starts
y_neck = y_taper + plate_taper_length  # where the neck starts
y_end = y_neck + plate_neck_length  # the plate's far end
top = plate_thickness
face = -boss_height  # the boss's free face
lean = math.atan2(half_w - half_n, plate_taper_length)  # the tapered edge's angle from y
cos_l, sin_l = math.cos(lean), math.sin(lean)


def outline(inset):
    """The plate's outline with sharp corners, moved in by `inset`, and the y of its two inside
    corners where the taper meets the neck."""
    mitre = math.tan(lean / 2)
    a, b = half_w - inset, half_n - inset
    ya, yb = y_taper - inset * mitre, y_neck - inset * mitre
    points = [
        (-a, inset),
        (a, inset),
        (a, ya),
        (b, yb),
        (b, y_end - inset),
        (-b, y_end - inset),
        (-b, yb),
        (-a, ya),
    ]
    return Sketch.polygon(points), yb


def round_corners(solid, radius, y_waist):
    """Rounds a prism's upright edges: its outside corners, then the two inside ones at `y_waist`."""
    upright = list(solid.edges().parallel_to(solid, Axis.Z))
    inner = [e for e in upright if near(e.point_at(solid, 0.5)[1], y_waist)]
    outer = [e for e in upright if not near(e.point_at(solid, 0.5)[1], y_waist)]
    solid.fillet(list(outer), radius)
    solid.fillet(list(inner), radius)


def build():
    up, down = (0.0, 0.0, 1.0), (0.0, 0.0, -1.0)
    sides = (1.0, -1.0)  # +x and -x

    # Plate.
    sketch, y_waist = outline(0.0)
    part = prism(sketch, 0.0, top)
    round_corners(part, plate_corner_radius, y_waist)

    # Boss, fused from inside the plate so that no face of it lies on the plate's.
    sketch, y_waist = outline(boss_margin)
    body = prism(sketch, face, CLEAR)
    round_corners(body, boss_corner_radius, y_waist)
    part.fuse(body)
    below = [e for e in edges_at(part, 0.0) if any(f.bounding_box(part).min()[2] < -CLEAR / 2 for f in e.faces(part))]
    part.fillet(list(below), boss_base_fillet)
    part.fillet(list(edges_at(part, face)), boss_edge_fillet)

    # Pockets in the top.
    x_in = pocket_web / 2
    x_out = half_w - pocket_side_wall
    x_neck = half_n - pocket_neck_wall
    y0, y1 = pocket_start, pocket_start + pocket_length
    ya = y_taper - (pocket_taper_wall - pocket_side_wall * cos_l) / sin_l
    yb = y_taper - (pocket_taper_wall - (half_w - x_neck) * cos_l) / sin_l
    floor = top - pocket_depth
    for sx in sides:
        points = [(x_in, y0), (x_out, y0), (x_out, ya), (x_neck, yb), (x_neck, y1), (x_in, y1)]
        sketch = Sketch.polygon([(sx * x, y) for x, y in points]).fillet_corners(pocket_radius)
        part.cut(prism(sketch, floor, top + CLEAR))
        part.fillet(list(edges_at(part, floor, lambda x, y: sx * x > 0)), pocket_radius)

    # Rim holes, each a through hole with a countersink.
    row = [rim_row_first_x + i * rim_pitch for i in range(3)]
    spots = []
    for sx in sides:
        spots += [(sx * x, rim_margin) for x in row]
        spots += [(sx * (half_w - rim_margin), rim_side_first_y + i * rim_pitch) for i in range(5)]
        for dy, margin in ((rim_taper_1_y, rim_taper_1_margin), (rim_taper_2_y, rim_taper_2_margin)):
            spots.append((sx * (half_w - dy * sin_l / cos_l - margin / cos_l), y_taper + dy))
        spots += [(sx * (half_n - rim_margin), y_end - rim_neck_first - i * rim_pitch) for i in reversed(range(3))]
        spots += [(sx * x, y_end - rim_margin) for x in reversed(row[:2])]
    for x, y in spots:
        hole(part, on((x, y, top), up), diameter=rim_hole_diameter)
    mouths = [[] for _ in spots]
    for edge in part.edges().of_kind(part, CurveKind.Circle):
        if level(part, edge, top) and near(edge.radius(part), rim_hole_diameter / 2):
            cx, cy, _ = edge.axis(part).origin()
            for i, (x, y) in enumerate(spots):
                if near(cx, x) and near(cy, y):
                    mouths[i].append(edge)
    for edges in mouths:
        part.chamfer(list(edges), rim_csk_depth)

    # Dowel holes, drilled up into the plate's underside.
    x = half_w - dowel_edge
    hole(part, on((x, dowel_1_y, 0.0), down), diameter=dowel_diameter, depth=dowel_depth, bottom="drill-point")
    x = -(half_n - dowel_edge)
    hole(
        part, on((x, y_end - dowel_2_end, 0.0), down), diameter=dowel_diameter, depth=dowel_depth, bottom="drill-point"
    )

    # Slot. Its tool starts a slot's width outside the boss, so its other round end cuts nothing.
    length = slot_reach + slot_width
    y_mid = boss_margin + slot_reach - length / 2
    slot(part, on((0.0, y_mid, face), down, (0, 1, 0)), length=length, width=slot_width, depth=slot_depth)
    floor = face + slot_depth
    part.fillet(
        list(edges_at(part, floor, lambda x, y: y > boss_margin and not near(y, boss_margin))), slot_floor_fillet
    )

    # Tapered pockets.
    half, half_end = tpocket_width / 2, tpocket_end_width / 2
    y0, ys = tpocket_y, tpocket_y + tpocket_straight
    y1 = ys + tpocket_taper
    floor = face + tpocket_depth
    for sx in sides:
        cx = sx * tpocket_x
        points = [
            (cx - half, y0),
            (cx + half, y0),
            (cx + half, ys),
            (cx + half_end, y1),
            (cx - half_end, y1),
            (cx - half, ys),
        ]
        sketch = Sketch.polygon(points).fillet_corners(tpocket_radius)
        part.cut(prism(sketch, face - CLEAR, floor))
        around = within(cx - half, cx + half, y0, y1, 1.0)
        part.chamfer(list(edges_at(part, face, around)), tpocket_chamfer)
        part.fillet(list(edges_at(part, floor, around)), tpocket_radius)

    # Blocks.
    free = face - block_height
    x_hole = (block_width + channel_width) / 4  # the middle of each wall beside the channel
    for i in (1, 2):
        yc = block_y + (i - 1) * block_pitch
        sketch = Sketch.rounded_rectangle(block_width, block_length, block_corner_radius).translated(0, yc)
        part.fuse(prism(sketch, free, face + CLEAR))
        around = within(-block_width / 2, block_width / 2, yc - block_length / 2, yc + block_length / 2, 1.0)
        part.fillet(list(edges_at(part, face, around)), block_base_fillet)

        # The channel: a slot's outline on XZ, its lower round end outside the block, cut along y.
        z_round = free + channel_depth - channel_width / 2
        z_out = free - channel_width / 2 - CLEAR
        outline_xz = (
            Sketch.slot_overall(z_round - z_out + channel_width, channel_width)
            .rotated(90)
            .translated(0, (z_round + z_out) / 2)
        )
        plane = Plane((0.0, yc + block_length / 2 + CLEAR, 0.0), (1, 0, 0), (0, -1, 0))
        part.cut(outline_xz.placed_on(plane).extrude(block_length + 2 * CLEAR))
        for sx in sides:
            for k in (-1, 0, 1):
                at = on((sx * x_hole, yc + k * block_hole_pitch, free), down)
                hole(part, at, diameter=block_hole_diameter, depth=block_hole_depth, bottom="drill-point")
        at = on((block_width / 2, yc + block_hole_pitch / 2, free + cross_hole_height), (1, 0, 0))
        hole(part, at, diameter=cross_hole_diameter)

    # Lugs: a round-ended prism with a fillet round its foot, cut to a wedge whose slope meets the
    # boss's face at the lug's far end. The prism runs on past that end into a cross wall, which
    # gives the fillet a square face to end on; the slope's cut takes both away.
    slope = math.radians(lug_angle)
    cos_s, sin_s, tan_s = math.cos(slope), math.sin(slope), math.tan(slope)
    radius = lug_width / 2
    y_axis = lug_tip_y + radius
    y_far = lug_tip_y + lug_length
    drop = lug_length * tan_s
    out = (0.0, sin_s, -cos_s)  # out of the slope
    for sx in sides:
        cx = sx * lug_x
        y_back = y_far + 2 * lug_base_fillet
        y_wall = y_back + lug_base_fillet
        sketch = Sketch.circle(radius).translated(cx, y_axis)
        sketch = sketch + Sketch.rectangle(lug_width, y_back - y_axis).translated(cx, (y_axis + y_back) / 2)
        sketch = sketch + Sketch.rectangle(lug_width + 4 * lug_base_fillet, y_wall - y_back).translated(
            cx, (y_back + y_wall) / 2
        )
        part.fuse(prism(sketch, face - drop - CLEAR, face + CLEAR))
        around = within(cx - radius, cx + radius, lug_tip_y, y_back - 1.0, 0.5)
        part.fillet(list(edges_at(part, face, around)), lug_base_fillet)
        y_low = lug_tip_y - 2 * lug_base_fillet
        z_low = face - (y_far - y_low) * tan_s - CLEAR
        y_high = y_wall + CLEAR
        wedge = Sketch.polygon(
            [(y_far, face), (y_low, face - (y_far - y_low) * tan_s), (y_low, z_low), (y_high, z_low), (y_high, face)]
        )
        reach = radius + 3 * lug_base_fillet
        part.cut(wedge.placed_on(Plane((cx - reach, 0.0, 0.0), (0, 1, 0), (1, 0, 0))).extrude(2 * reach))

        def on_slope(along):
            """A location on the slope, `along` it from the round end's axis, for a hole square to it."""
            y = y_axis + along * cos_s
            return on((cx, y, face - (y_far - y) * tan_s), out)

        hole(part, on_slope(0.0), diameter=lug_hole_diameter, depth=lug_hole_depth, bottom="drill-point")
        hole(part, on_slope(lug_hole_span), diameter=lug_hole_diameter, depth=lug_hole_depth, bottom="drill-point")
        for k in (1, 2):
            counterbore(
                part,
                on_slope(lug_bore_offset + (k - 1) * lug_bore_pitch),
                diameter=lug_bolt_diameter,
                bore_diameter=lug_bore_diameter,
                bore_depth=lug_bore_depth,
                depth=lug_bolt_depth,
                bottom="drill-point",
            )

    # Logo, engraved from the y = 0 edge.
    logo.engrave(part, on((logo_x, 0.0, logo_z), (0, -1, 0), (-1, 0, 0)), logo_height, logo_depth)
    return part
