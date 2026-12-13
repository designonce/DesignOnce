# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Allied-Signal part 3, a half-round connector housing, modelled in golf.

The part is from NIST's Engineering Design Model Repository (EDMR),
https://github.com/usnistgov/engineering-design-models/tree/dc4ed1c352bfa7fa0976c6abc6074a7a40aa1d5a/models/Allied-Signal/part03.
NIST is the source of the design; this script is a changed version of it: an agent rebuilt the
shape from measurements of NIST's STEP file. The result matches the STEP file's volume, area,
centre and bounding box to 5e-5. The NIST notice and disclaimer are in this project's README.md.

The part is a disc with a flat front, milled from above (lid recess, cavity with bosses and two
raised connector pads), from below (two pockets under the pads, mounting holes) and through the
front wall (one connector). Every size and position below comes from the numbers in the first
block. Positions are held from the datum each feature is made to: the outer radius, the front
face, or the centre line (x = 0).

NIST drew the part in inches. Sizes are in millimetres: `inch` and `thou` (thousandths of an inch)
give the drawn sizes in millimetres, and the sizes written in millimetres are measured ones that are
not whole thousandths of an inch.

    uv run golf build nist.allied_part03:build
    uv run golf export step --model build/allied_part03 --out build/exports/allied_part03.step
"""

import math

from golf_py import Axis, Part, Sketch

from nist.features import CLEAR, boss, hole, inch, on, pocket, prism, slot, step, thou, tool, upright_edges

# ------------------------------------------------------------------------------ dimensions
# Body: a disc about the origin, cut off by the flat front face.
body_r = inch(5.687)  # outer radius
body_h = inch(1.107)  # height
front_y = inch(1.076)  # front face, from the axis

# Corner notches, one at each end of the front face.
cnotch_w = thou(647)  # notch wall, in from the outer radius
cnotch_d = thou(479)  # notch floor, back from the front face
cnotch_r = thou(200)  # inside corner

# Chord notch in the rim, left of the centre line.
chord_ang = 24.0  # its axis, degrees left of +y
chord_d = thou(542)  # floor, in from the outer radius
chord_w = inch(2.8)  # width across
chord_r = thou(200)  # inside corners

# Slot in the rim on the centre line.
uslot_w = thou(450)
uslot_d = thou(487)  # floor, in from the outer radius
uslot_r = thou(200)  # inside corners

# Mounting holes from below, behind each corner notch.
mount_dx = thou(160)  # outboard of the notch wall
mount_dy = thou(198)  # behind the notch floor
mount_dia = thou(228)
mount_depth = thou(267)

# Lid recess in the top face, and the lip it leaves round the rim.
lip_t = thou(37.5)  # lip thickness
lip_h = thou(50)  # recess depth
rec_side = thou(210)  # recess edge at each side, outboard of the notch wall
rec_side_r = inch(1 / 4)  # where that edge meets the rim
rec_r = thou(135)  # inside corners of the recess
rec_lip_r = thou(220)  # the lip's outside corner at each corner notch
pin_inset = thou(175)  # pin holes, in from the recess side edge
pin_dy = thou(445)  # pin holes, behind the notch floor
pin_dia = thou(133)
pin_depth = thou(90)

# Cavity.
wall_t = inch(1 / 8)  # side wall
floor_t = inch(1 / 8)  # floor
cav_r = thou(260)  # inside corners (the cutter)
cav_r_tight = thou(200)  # inside corners where that cutter does not fit

# Ears: full-height pads on the front wall for the lid screws.
ear_x = inch(2.21)  # each side of the centre line
ear_w = thou(470)
ear_len = inch(1 / 2)  # from the front face
ear_r = inch(1 / 8)
ear_hole_inset = thou(237)  # hole, from the front face

# Tabs: full-height pads on the round wall for the lid screws.
tab_w = thou(468)
tab_len = thou(497)  # from the outer radius
tab_r = inch(1 / 8)
tabr_ang = 36.0  # right tab's axis, degrees right of +y
tabl_ang = 42.0  # left tab's axis, degrees left of +y
tabr_hole_inset = 6.014215  # measured; hole, in from the outer radius
tabr_hole_off = 0.01385  # measured; hole, clockwise of the tab's axis
tabl_hole_inset = 6.018381  # measured
tabl_hole_off = 0.006864  # measured; hole, anticlockwise of the tab's axis
lid_hole_dia = thou(201)  # the four lid screw holes
lid_hole_depth = thou(662)

# Bosses on the cavity floor, each with a blind hole.
boss_dia = thou(440)
boss_h = thou(400)  # above the cavity floor
boss_hole_dia = thou(201)
boss_hole_floor = thou(25)  # left under each boss hole, down to the bottom face or to pocket 1
cboss_inset = thou(283)  # corner bosses, from the front and side walls
fboss_dx = thou(150)  # front bosses, outboard of the ear's centre
fboss_dy = thou(660)  # front bosses, from the front wall
lboss_inset = 10.410881  # measured; left rim boss, in from the outer radius
lboss_ang = 47.649625  # degrees left of +y
tboss_inset = 8.821173  # measured; top rim boss (it stands on pad 1)
tboss_ang = 6.991925  # degrees right of +y
rboss_inset = 20.185414  # measured; right rim boss
rboss_ang = 34.641823  # degrees right of +y
iboss1_x = inch(1.735)  # free-standing boss, left of the centre line
iboss1_y = inch(3.435)
iboss2_x = thou(300)  # free-standing boss, right of the centre line
iboss2_y = inch(2.45)

# Pads: raised floors under the connectors, each over a pocket in the bottom face.
web_t = inch(1 / 8)  # pad thickness, pocket to pad top

# Pocket 1 (bottom face) and pad 1 (above it): the rectangular connector and D connector 1.
p1_depth = thou(140)
p1_half_w = thou(972)  # side walls of the rectangular part, each side of the centre line
p1_r = thou(200)  # its inside corners
p1_round_r = inch(1 / 4)  # outside corners where its walls turn
p1_left_t = inch(1.05)  # left wall where it runs out to the chord notch, right of the notch's axis
p1_floor = 9.6521  # measured; wall behind D connector 1, inboard of the connector's centre
p1_end_tan = 25.46115  # measured; end wall beyond D connector 1: its corner, clockwise of the connector's axis
p1_end_ang = 12.4  # end wall, degrees clockwise of the connector's axis
p1_end_r = thou(260)  # inside corner at the end wall

# Rectangular connector cutout in pad 1.
rc_x = thou(50)  # centre, left of the centre line
rc_inset = inch(1.082)  # centre, in from the outer radius
rc_w = thou(964)
rc_h = thou(648)
rc_r = thou(100)
rc_hole_dx = thou(607)  # screw holes, each side of the centre
rc_hole_dy = thou(174)
rc_margin = thou(470)  # pocket 1's front wall, inboard of the connector's centre

# D connector cutouts: two long flats joined by leaning sides, all corners round.
dsub_h = thou(316)  # across the flats
dsub_r = thou(100)  # corners
dsub_slant = 41.0  # sides, degrees from square
screw_dia = thou(170)  # connector screw holes
cbore_w = thou(234)  # slot joining each pair of screw holes, on the far side of the wall
cbore_d = thou(67)

# D connector 1 (pad 1).
d1_ang = 21.0  # axis, degrees right of +y
d1_inset = thou(487)  # centre, in from the outer radius
d1_flat = inch(1.124)  # long flat, between its corner centres
d1_holes = inch(1.574)  # screw hole spacing

# D connector 2, with pocket 2 (bottom face) and pad 2 (above it).
d2_ang = 51.0
d2_inset = inch(1 / 2)
d2_flat = inch(1.244)
d2_holes = inch(1.694)
p2_depth = thou(497)
p2_w = inch(2.238)
p2_floor = thou(380)  # wall behind the connector, inboard of its centre
p2_r = thou(260)  # inside corners
pad2_front = thou(931)  # pad 2's front edge, from the front wall

# D connector in the front wall.
fc_x = thou(877)  # centre, left of the centre line
fc_z = inch(1 / 2)  # centre, above the bottom face
fc_flat = thou(404)
fc_holes = thou(854)

# ------------------------------------------------------------------------------ derived sizes
FAR = 2.0 * body_r  # further than the part reaches
side_x = body_r - cnotch_w  # half width of the front face
notch_y = front_y + cnotch_d
ledge_z = body_h - lip_h  # the recess floor, which the lid sits on
rec_x = side_x + rec_side
inner_r = body_r - wall_t
inner_front = front_y + wall_t
inner_side = side_x - wall_t
floor_z = floor_t
boss_z = floor_z + boss_h
pad1_z = p1_depth + web_t
pad2_z = p2_depth + web_t
rc_cx = -rc_x
rc_cy = body_r - rc_inset
d1_rho = body_r - d1_inset
d2_rho = body_r - d2_inset
UP = Axis.Z.direction()
DOWN = tuple(-c for c in UP)
FRONT = tuple(-c for c in Axis.Y.direction())


# ------------------------------------------------------------------------------ helpers
def dirs(bearing):
    """Unit vectors out along and clockwise across an axis `bearing` degrees right of +y."""
    b = math.radians(bearing)
    return (math.sin(b), math.cos(b)), (math.cos(b), -math.sin(b))


def at_bearing(bearing, across, out):
    """The point `out` along and `across` clockwise of an axis `bearing` degrees right of +y."""
    (rx, ry), (tx, ty) = dirs(bearing)
    return (across * tx + out * rx, across * ty + out * ry)


# The helpers below draw in the part `d` they are given. Those that combine or offset sketches give a
# new sketch and leave the ones they are given as they are.
def spoke(d, sketch, bearing):
    """Turns `sketch`, drawn about +y, to an axis `bearing` degrees right of +y, and returns it."""
    return sketch.rotate(d, -bearing)


def box(d, x0, x1, y0, y1):
    """A rectangle from (x0, y0) to (x1, y1)."""
    return Sketch.rectangle(d, x1 - x0, y1 - y0).translate(d, (x0 + x1) / 2, (y0 + y1) / 2)


def rbox(d, x0, x1, y0, y1, r):
    """A rectangle from (x0, y0) to (x1, y1) with its corners rounded to `r`."""
    return Sketch.rounded_rectangle(d, x1 - x0, y1 - y0, r).translate(d, (x0 + x1) / 2, (y0 + y1) / 2)


def plus(d, sketch, *others):
    """A new sketch of `sketch` with each of `others` added."""
    return sketch.copy(d).fuse_all(d, list(others))


def minus(d, sketch, *others):
    """A new sketch of `sketch` less each of `others`."""
    return sketch.copy(d).cut_all(d, list(others))


def common(d, sketch, other):
    """A new sketch of what is in both `sketch` and `other`."""
    return sketch.copy(d).intersect(d, other)


def opened(d, sketch, r):
    """What a cutter of radius `r` reaches of a region: its inside corners rounded to `r`."""
    return sketch.copy(d).offset(d, -r).offset(d, r)


def closed(d, sketch, r):
    """A region with its outside corners (where material points in) rounded to `r`."""
    return sketch.copy(d).offset(d, r).offset(d, -r)


def reached(d, region, tight):
    """What the cavity cutters reach of a region: the larger cutter everywhere, and the smaller one
    within `tight`."""
    return plus(d, opened(d, region, cav_r), common(d, opened(d, region, cav_r_tight), tight))


def drawn(d, sketch):
    """The outline that copies `sketch`, of `d`, into the part it is passed."""
    return lambda p: sketch.copy_to(d, p)


def dsub(p, flat):
    """A D connector cutout about the origin, its long flat `flat` towards +y, drawn in `p`."""
    dv = dsub_h / 2 - dsub_r
    short = flat / 2 - 2 * dv * math.tan(math.radians(dsub_slant))
    return Sketch.polygon(p, [(-flat / 2, dv), (-short, -dv), (short, -dv), (flat / 2, dv)]).offset(p, dsub_r)


def cut_pad_connector(part, bearing, rho, top_z, pocket_z, flat, holes):
    """A D connector through a pad, its axis `bearing` degrees right of +y and its centre `rho`
    out along it: the cutout and two screw holes from the pad's top at `top_z`, and the slot
    joining the holes from the pocket's roof at `pocket_z`."""
    _, (tx, ty) = dirs(bearing)
    cx, cy = at_bearing(bearing, 0, rho)
    entry = on((cx, cy, top_z), UP, (tx, ty, 0))
    part.cut(tool(lambda p: dsub(p, flat), web_t, entry))
    slot(part, on((cx, cy, pocket_z), DOWN, (tx, ty, 0)), length=holes + cbore_w, width=cbore_w, depth=cbore_d)
    hole(part, [on(entry.point((s * holes / 2, 0, 0)), UP) for s in (-1, 1)], diameter=screw_dia)


def build():
    # ------------------------------------------------------------------------------ body and rim
    part = prism(lambda p: Sketch.circle(p, body_r).intersect(p, box(p, -FAR, FAR, front_y, FAR)), 0.0, body_h)
    d = Part.empty()  # the part the recess's and the cavity's outlines are worked out in

    for sx in (1, -1):
        entry = on((sx * (side_x + cnotch_w / 2), front_y, body_h / 2), (0, -1, 0), (1, 0, 0))
        step(part, entry, width=cnotch_w, length=body_h, depth=cnotch_d)
        part.fillet(upright_edges(part, sx * side_x, notch_y), cnotch_r)

    (crx, cry), (ctx, cty) = dirs(-chord_ang)
    entry = on((body_r * crx, body_r * cry, body_h / 2), (crx, cry, 0), (ctx, cty, 0))
    step(part, entry, width=chord_w, length=body_h, depth=chord_d)
    corners = [at_bearing(-chord_ang, s * chord_w / 2, body_r - chord_d) for s in (-1, 1)]
    part.fillet([e for c in corners for e in upright_edges(part, *c)], chord_r)

    entry = on((0, body_r, body_h / 2), (0, 1, 0), (1, 0, 0))
    step(part, entry, width=uslot_w, length=body_h, depth=uslot_d)
    corners = [(s * uslot_w / 2, body_r - uslot_d) for s in (-1, 1)]
    part.fillet([e for c in corners for e in upright_edges(part, *c)], uslot_r)

    # ------------------------------------------------------------------------------ lid recess
    # The recess follows the rim one lip thickness in, stops short of each side, and goes round the
    # corner notches square; its inside corners take the cutter and the lip's corner is rounded.
    rec = Sketch.circle(d, body_r - lip_t).intersect(d, box(d, -rec_x, rec_x, -FAR, FAR))
    rec.fillet_corners(d, rec_side_r)
    rec.intersect(d, box(d, -FAR, FAR, front_y + lip_t, FAR))
    rec.cut(
        d,
        spoke(
            d,
            rbox(d, -chord_w / 2 - lip_t, chord_w / 2 + lip_t, body_r - chord_d - lip_t, FAR, chord_r + lip_t),
            -chord_ang,
        ),
    )
    rec.cut(d, rbox(d, -uslot_w / 2 - lip_t, uslot_w / 2 + lip_t, body_r - uslot_d - lip_t, FAR, uslot_r + lip_t))
    for sx in (1, -1):
        x0, x1 = sorted((sx * (side_x - lip_t), sx * FAR))
        rec.cut(d, box(d, x0, x1, -FAR, notch_y + lip_t))
    rec = closed(d, opened(d, rec, rec_r), rec_lip_r)
    part.cut(prism(drawn(d, rec), ledge_z, body_h))

    # ------------------------------------------------------------------------------ cavity regions
    # The cavity before its corners are rounded: inside the walls, less everything that stands to the
    # full height.
    cav = Sketch.circle(d, inner_r).intersect(d, box(d, -inner_side, inner_side, inner_front, FAR))
    # The wall behind the chord notch: square corners, which the left tab and the solid by the slot hide.
    cav.cut(
        d, spoke(d, box(d, -chord_w / 2 - wall_t, chord_w / 2 + wall_t, body_r - chord_d - wall_t, FAR), -chord_ang)
    )
    cav.cut(d, box(d, -FAR, 0, body_r - uslot_d - wall_t, FAR))  # solid between that notch and the slot
    cav.cut(d, rbox(d, -uslot_w / 2 - wall_t, uslot_w / 2 + wall_t, body_r - uslot_d - wall_t, FAR, uslot_r + wall_t))
    for sx in (1, -1):
        cav.cut(d, rbox(d, sx * ear_x - ear_w / 2, sx * ear_x + ear_w / 2, front_y - ear_len, front_y + ear_len, ear_r))
    cav.cut(d, spoke(d, rbox(d, -tab_w / 2, tab_w / 2, body_r - tab_len, FAR, tab_r), tabr_ang))
    # The left tab runs on into the wall behind the chord notch, so only its left corner shows. That
    # corner is round above the bosses; below, the boss beside it blends into the tab's flat end.
    cav_low = minus(d, cav, spoke(d, box(d, -tab_w / 2, body_r, body_r - tab_len, FAR), -tabl_ang))
    cav.cut(d, spoke(d, rbox(d, -tab_w / 2, body_r, body_r - tab_len, FAR, tab_r), -tabl_ang))

    # Bosses. The one named "tboss" stands on pad 1, the rest on the cavity floor.
    bosses = {
        "cboss_r": (inner_side - cboss_inset, inner_front + cboss_inset),
        "cboss_l": (-(inner_side - cboss_inset), inner_front + cboss_inset),
        "fboss_r": (ear_x + fboss_dx, inner_front + fboss_dy),
        "fboss_l": (-(ear_x + fboss_dx), inner_front + fboss_dy),
        "lboss": at_bearing(-lboss_ang, 0, body_r - lboss_inset),
        "tboss": at_bearing(tboss_ang, 0, body_r - tboss_inset),
        "rboss": at_bearing(rboss_ang, 0, body_r - rboss_inset),
        "iboss1": (-iboss1_x, iboss1_y),
        "iboss2": (iboss2_x, iboss2_y),
    }
    discs = [Sketch.circle(d, boss_dia / 2).translate(d, bx, by) for bx, by in bosses.values()]
    boss_discs = discs[0].fuse_all(d, discs[1:])

    # Pocket 1's outline: the rectangular part, the part behind D connector 1 out to its leaning end
    # wall, and the left wall running out to the chord notch.
    p1_y0 = rc_cy - rc_margin
    p1_rect = rbox(d, -p1_half_w, p1_half_w, p1_y0, FAR, p1_r)
    rho0 = d1_rho - p1_floor
    lean = math.radians(p1_end_ang)
    p1_dsub = spoke(
        d,
        Sketch.polygon(
            d,
            [
                (-rho0 * math.tan(math.radians(d1_ang)), rho0),
                (p1_end_tan, rho0),
                (p1_end_tan + FAR * math.sin(lean), rho0 + FAR * math.cos(lean)),
                (-rho0 * math.tan(math.radians(d1_ang)), rho0 + FAR * math.cos(lean)),
            ],
        ),
        d1_ang,
    )
    p1_dsub = opened(d, p1_dsub, p1_end_r)
    turn_y = (p1_left_t + p1_half_w * math.cos(math.radians(chord_ang))) / math.sin(math.radians(chord_ang))
    turn_rho = -p1_half_w * crx + turn_y * cry  # where the left wall turns, out along the chord notch's axis
    p1_left = spoke(d, box(d, p1_left_t, p1_left_t + p1_half_w, turn_rho - 2 * p1_round_r, FAR), -chord_ang)
    p1_sketch = closed(d, plus(d, p1_rect, p1_dsub, p1_left), p1_round_r)
    pad1 = p1_sketch.copy(d).offset(d, web_t)
    # The right rim boss blends into pad 1's straight edge, carried on a little past where the edge
    # turns round the pocket's end corner.
    turn_tan = p1_end_tan - p1_end_r / math.tan(math.radians((90 + p1_end_ang) / 2))
    pad1.fuse(d, spoke(d, box(d, turn_tan - CLEAR, turn_tan + CLEAR, rho0 - web_t, rho0 - web_t + CLEAR), d1_ang))

    # Pad 2: the web over pocket 2, squared off at the front.
    pad2_r = p2_r + web_t
    pad2_s0 = -p2_w / 2 - web_t  # its edge beside the right rim boss, across the connector's axis
    pad2_rho0 = d2_rho - p2_floor - web_t  # its edge towards the middle of the cavity
    pad2_square = spoke(d, box(d, pad2_s0, FAR, pad2_rho0, FAR), d2_ang)
    pad2_square.intersect(d, box(d, -FAR, FAR, inner_front + pad2_front, FAR))
    pad2 = opened(d, pad2_square, pad2_r)
    # Below the bosses' tops its corner by the right rim boss is square: the boss blends into its edge.
    pad2_corner = spoke(
        d, box(d, pad2_s0 - CLEAR, pad2_s0 + 2 * pad2_r, pad2_rho0 - CLEAR, pad2_rho0 + 2 * pad2_r), d2_ang
    )
    pad2_low = plus(d, pad2, common(d, pad2_square, pad2_corner))

    # Where the smaller cutter is used: the inner side of each ear, and the right wall between the
    # corner boss and pad 2.
    windows = []
    for sx in (1, -1):
        x0, x1 = sorted((sx * (ear_x - ear_w / 2 - 2 * cav_r), sx * ear_x))
        windows.append(box(d, x0, x1, inner_front - CLEAR, front_y + ear_len - 0.6 * ear_r))
    cbx, cby = bosses["cboss_r"]
    windows.append(
        box(
            d,
            cbx - 0.75 * boss_dia,
            inner_side + CLEAR,
            cby + 0.25 * boss_dia,
            inner_front + pad2_front + 0.2 * (p2_r + web_t),
        )
    )
    tight = windows[0].fuse_all(d, windows[1:])

    level_pad2 = minus(d, cav, pad2)  # open down to the bosses' tops
    level_boss = minus(d, cav_low, pad2_low, boss_discs)  # open down to pad 1
    level_floor = minus(d, level_boss, pad1)  # open down to the floor

    # ------------------------------------------------------------------------------ cavity
    # Cut level by level, each cutter pass inside the one above it: down to pad 2, to the bosses'
    # tops, to pad 1, and to the floor.
    part.cut(prism(drawn(d, reached(d, cav, tight)), pad2_z, body_h))
    part.cut(prism(drawn(d, reached(d, level_pad2, tight)), boss_z, pad2_z))
    part.cut(prism(drawn(d, reached(d, level_boss, tight)), pad1_z, boss_z))
    part.cut(prism(drawn(d, reached(d, level_floor, tight)), floor_z, pad1_z))

    # The pads and bosses are what those passes leave standing, with the corners between a boss and
    # a wall left round by the cutter.
    for name, (bx, by) in bosses.items():
        base = pad1_z if name == "tboss" else floor_z
        boss(part, on((bx, by, base), UP), diameter=boss_dia, height=boss_z - base)

    # ------------------------------------------------------------------------------ holes from above
    lid_holes = [
        (ear_x, front_y + ear_hole_inset),
        (-ear_x, front_y + ear_hole_inset),
        at_bearing(tabr_ang, tabr_hole_off, body_r - tabr_hole_inset),
        at_bearing(-tabl_ang, -tabl_hole_off, body_r - tabl_hole_inset),
    ]
    hole(part, [on((hx, hy, ledge_z), UP) for hx, hy in lid_holes], diameter=lid_hole_dia, depth=lid_hole_depth)
    pins = [on((sx * (rec_x - pin_inset), notch_y + pin_dy, ledge_z), UP) for sx in (1, -1)]
    hole(part, pins, diameter=pin_dia, depth=pin_depth)
    for name, (bx, by) in bosses.items():
        under = p1_depth if name == "tboss" else 0.0  # what the hole stops short of
        depth = boss_z - under - boss_hole_floor
        hole(part, on((bx, by, boss_z), UP), diameter=boss_hole_dia, depth=depth)

    # ------------------------------------------------------------------------------ bottom face
    mounts = [on((sx * (side_x + mount_dx), notch_y + mount_dy, 0), DOWN) for sx in (1, -1)]
    hole(part, mounts, diameter=mount_dia, depth=mount_depth)

    # Pocket 1: under pad 1, open to the rim.
    part.cut(prism(drawn(d, p1_sketch), 0.0, p1_depth))

    # Pocket 2: a step in from the rim under pad 2.
    (d2rx, d2ry), (d2tx, d2ty) = dirs(d2_ang)
    p2_len = d2_inset + p2_floor  # from the outer radius in to the pocket's back wall
    p2_mid = body_r - p2_len / 2 + CLEAR / 2
    step(
        part,
        on((p2_mid * d2rx, p2_mid * d2ry, 0), DOWN, (d2tx, d2ty, 0)),
        width=p2_w,
        length=p2_len + CLEAR,
        depth=p2_depth,
    )
    corners = [at_bearing(d2_ang, s * p2_w / 2, body_r - p2_len) for s in (-1, 1)]
    part.fillet([e for c in corners for e in upright_edges(part, *c)], p2_r)

    # ------------------------------------------------------------------------------ connectors
    # Rectangular connector in pad 1: the cutout, four screw holes, and a slot joining each pair of
    # holes on the pocket side.
    pocket(part, on((rc_cx, rc_cy, pad1_z), UP), width=rc_w, length=rc_h, depth=web_t, corner_radius=rc_r)
    for sy in (-1, 1):
        cy = rc_cy + sy * rc_hole_dy
        slot(
            part,
            on((rc_cx, cy, p1_depth), DOWN, (1, 0, 0)),
            length=2 * rc_hole_dx + cbore_w,
            width=cbore_w,
            depth=cbore_d,
        )
        hole(part, [on((rc_cx + sx * rc_hole_dx, cy, pad1_z), UP) for sx in (-1, 1)], diameter=screw_dia)

    # D connectors 1 and 2, through pads 1 and 2.
    cut_pad_connector(part, d1_ang, d1_rho, pad1_z, p1_depth, d1_flat, d1_holes)
    cut_pad_connector(part, d2_ang, d2_rho, pad2_z, p2_depth, d2_flat, d2_holes)

    # D connector in the front wall. Its screw holes go through that wall only, not on across the
    # cavity into the wall behind.
    entry = on((-fc_x, front_y, fc_z), FRONT, (1, 0, 0))
    part.cut(tool(lambda p: dsub(p, fc_flat), wall_t, entry))
    slot(part, entry, length=fc_holes + cbore_w, width=cbore_w, depth=cbore_d)
    hole(part, [on(entry.point((s * fc_holes / 2, 0, 0)), FRONT) for s in (-1, 1)], diameter=screw_dia, depth=wall_t)
    return part
