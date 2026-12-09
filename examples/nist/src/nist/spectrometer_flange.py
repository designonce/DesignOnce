# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""The flange of NIST's spectrometer (part 201-11), a flanged ring, modelled in golf.

The part is from NIST's Engineering Design Model Repository (EDMR),
https://github.com/usnistgov/engineering-design-models/tree/dc4ed1c352bfa7fa0976c6abc6074a7a40aa1d5a/models/NIST/Manfred_Osti/spectrometer/flange_pt201_11.
NIST is the source of the design; this script is a changed version of it: an agent rebuilt the
shape from measurements of NIST's STEP file. The result matches the STEP file's volume, area,
centre and bounding box to 3e-5. The NIST notice and disclaimer are in this project's README.md.

Axis Z, top face at z = 0, part below it. Every size is a named number here; all positions are
computed from them.

NIST drew the part in inches. Sizes are in millimetres: `inch` and `thou` (thousandths of an inch)
give the drawn sizes in millimetres, and the few sizes written in millimetres are measured ones that
are not whole thousandths of an inch.

    uv run golf build nist.spectrometer_flange:build
    uv run golf export step --model build/spectrometer_flange --out build/exports/spectrometer_flange.step
"""

import math

from nist.features import CLEAR, counterbore, hole, inch, on, slot, thou, turned_profile

# Body
outer_diameter = inch(4.468)
thickness = thou(680)

# Bore and top counterbore (through bore with a counterbore from the top face)
bore_diameter = inch(2.69)
top_cb_step = 3.1369  # measured; radial, from the bore to the counterbore wall (2.937 inches across)
top_cb_depth = thou(140)

# Internal O-ring groove in the bore
groove_depth = inch(1 / 16)  # radial, into the bore wall (2.815 inches across)
groove_top_depth = thou(218)  # from the top face to the groove's upper side
groove_width = thou(62)

# Bottom counterbore, its roof a 10° cone rising towards its wall
bottom_cb_diameter = inch(3.25)
bottom_cb_depth = thou(120)  # at its wall
bottom_cb_flat_depth = thou(90)  # of its flat ring by the bore
bottom_cb_cone_angle = 10.0  # degrees from the face

# Bolt holes, through, on a pitch circle
bolt_hole_diameter = thou(260)
bolt_pcd = 92.151  # measured
bolt_count = 8
bolt_start_angle = 22.5  # degrees from +X

# Cross slot in the bottom face, along X
bottom_slot_width = inch(1 / 8)
bottom_slot_depth = thou(30)

# Radial ports in the rim, flat bottomed, on both +Y and -Y sides
port_offset_x = thou(406)  # each port's distance from the YZ plane
large_port_diameter = inch(1 / 4)
large_port_depth = inch(1 / 2)  # from the rim's tangent plane
large_port_a_drop = thou(432)  # below the top face, at +X
large_port_b_drop = thou(223)  # below the top face, at -X
small_port_diameter = inch(1 / 8)
small_port_depth = thou(400)  # from the rim's tangent plane
small_port_a_drop = thou(520)  # below the top face, at -X
small_port_b_drop = thou(135)  # below the top face, at +X

r_out = outer_diameter / 2
top_cb_diameter = bore_diameter + 2 * top_cb_step
groove_diameter = bore_diameter + 2 * groove_depth
top = 0.0
bottom = top - thickness


def build():
    # Body: a solid disc, turned
    part = turned_profile([(0.0, bottom), (r_out, bottom), (r_out, top), (0.0, top)])

    # Bore with its top counterbore
    counterbore(
        part,
        on((0, 0, top), (0, 0, 1)),
        diameter=bore_diameter,
        bore_diameter=top_cb_diameter,
        bore_depth=top_cb_depth,
    )

    # Internal groove: a ring cut outwards from inside the bore
    r_bore = bore_diameter / 2
    g_top = top - groove_top_depth
    g_bot = g_top - groove_width
    ring = [
        (r_bore - CLEAR, g_bot),
        (groove_diameter / 2, g_bot),
        (groove_diameter / 2, g_top),
        (r_bore - CLEAR, g_top),
    ]
    part.cut(turned_profile(ring))

    # Bottom counterbore with a conical roof
    r_cb = bottom_cb_diameter / 2
    z_wall = bottom + bottom_cb_depth
    z_flat = bottom + bottom_cb_flat_depth
    r_flat = r_cb - (bottom_cb_depth - bottom_cb_flat_depth) / math.tan(math.radians(bottom_cb_cone_angle))
    recess = [
        (0.0, bottom - CLEAR),
        (r_cb, bottom - CLEAR),
        (r_cb, z_wall),
        (r_flat, z_flat),
        (0.0, z_flat),
    ]
    part.cut(turned_profile(recess))

    # Bolt holes
    for i in range(bolt_count):
        a = math.radians(bolt_start_angle + i * 360.0 / bolt_count)
        p = (bolt_pcd / 2 * math.cos(a), bolt_pcd / 2 * math.sin(a), top)
        hole(part, on(p, (0, 0, 1)), diameter=bolt_hole_diameter)

    # Cross slot in the bottom face, open at both ends of the rim
    slot(
        part,
        on((0, 0, bottom), (0, 0, -1), x_dir=(1, 0, 0)),
        length=outer_diameter + 2 * bottom_slot_width,
        width=bottom_slot_width,
        depth=bottom_slot_depth,
    )

    # Radial ports, each entering the rim at its surface and ending at a flat bottom
    ports = [
        (port_offset_x, large_port_a_drop, large_port_diameter, large_port_depth),
        (-port_offset_x, large_port_b_drop, large_port_diameter, large_port_depth),
        (-port_offset_x, small_port_a_drop, small_port_diameter, small_port_depth),
        (port_offset_x, small_port_b_drop, small_port_diameter, small_port_depth),
    ]
    for sy in (1.0, -1.0):
        for x, drop, dia, depth in ports:
            y_entry = math.sqrt(r_out**2 - x**2)
            y_floor = r_out - depth
            hole(
                part,
                on((x, sy * y_entry, top - drop), (0, sy, 0)),
                diameter=dia,
                depth=y_entry - y_floor,
            )

    return part
