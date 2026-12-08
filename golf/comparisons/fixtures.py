# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Parts built with build123d's algebra mode, run on either kernel.

Each fixture takes the API module `b`: `build123d` itself for the reference, or `golf_py.compat` for
this kernel. It returns the part to measure. Fixtures use only the API `golf_py.compat` covers.
"""


def box(b):
    return b.Box(10, 20, 30)


def cylinder(b):
    return b.Cylinder(5, 12)


def sphere(b):
    return b.Sphere(7)


def cone(b):
    return b.Cone(6, 2, 10)


def torus(b):
    return b.Torus(10, 3)


def placed_box(b):
    return b.Pos(5, -3, 2) * b.Rot(30, 0, 45) * b.Box(4, 5, 6)


def extruded_rectangle(b):
    return b.extrude(b.Rectangle(8, 5), 3)


def extruded_circle(b):
    return b.extrude(b.Circle(4), 10)


def extruded_hexagon(b):
    return b.extrude(b.RegularPolygon(5, 6), 2)


def revolved_profile(b):
    profile = b.Plane.XZ * b.Pos(6, 0) * b.Rectangle(2, 4)
    return b.revolve(profile, b.Axis.Z)


def revolved_quarter(b):
    profile = b.Plane.XZ * b.Pos(6, 0) * b.Rectangle(2, 4)
    return b.revolve(profile, b.Axis.Z, 90)


def box_minus_cylinder(b):
    return b.Box(10, 20, 30) - b.Cylinder(4, 30)


def union_of_boxes(b):
    return b.Box(10, 10, 10) + b.Pos(5, 5, 5) * b.Box(10, 10, 10)


def sphere_and_box(b):
    return b.Sphere(6) & b.Box(8, 8, 8)


def plate_with_holes(b):
    plate = b.Box(40, 30, 4)
    for x in (-12, 0, 12):
        for y in (-8, 8):
            plate = plate - b.Pos(x, y, 0) * b.Cylinder(2, 4)
    return plate


def crossed_cylinders(b):
    return b.Cylinder(3, 20) + b.Rot(90, 0, 0) * b.Cylinder(3, 20)


def touching_boxes(b):
    return b.Box(10, 10, 10) + b.Pos(10, 0, 0) * b.Box(10, 10, 10)


def boss_on_box(b):
    return b.Box(10, 10, 10) + b.Pos(0, 0, 7) * b.Box(4, 4, 4)


def pocketed_box(b):
    return b.Box(10, 10, 10) - b.Pos(0, 0, 3) * b.Box(4, 4, 4)


def slotted_box(b):
    return b.Box(10, 10, 10) - b.Pos(0, 0, 3) * b.Box(4, 20, 4)


def filleted_box(b):
    part = b.Box(10, 10, 10)
    return b.fillet(part.edges(), 1)


def filleted_vertical_edges(b):
    part = b.Box(10, 20, 5)
    return b.fillet(part.edges().filter_by(b.Axis.Z), 2)


def chamfered_box(b):
    part = b.Box(10, 10, 10)
    return b.chamfer(part.edges().group_by(b.Axis.Z)[-1], 1)


def offset_box(b):
    return b.offset(b.Box(10, 10, 10), 1)


def shelled_box(b):
    part = b.Box(10, 10, 10)
    return b.offset(part, -1, openings=part.faces().sort_by(b.Axis.Z)[-1])


def drafted_box(b):
    part = b.Box(10, 10, 10)
    return b.draft(part.faces().filter_by(b.Axis.Z, reverse=True), b.Plane.XY.offset(-5), 5)


def lofted_circle_to_square(b):
    return b.loft([b.Circle(4), b.Pos(0, 0, 10) * b.Rectangle(6, 6)])


def swept_circle(b):
    path = b.CenterArc((0, 0, 0), 20, 0, 90)
    profile = b.Plane.YZ.move(b.Location((20, 0, 0))) * b.Circle(2)
    return b.sweep(profile, path)


def box_with_void(b):
    return b.Box(10, 10, 10) - b.Box(4, 4, 4)


def three_section_loft(b):
    return b.loft([b.Circle(4), b.Pos(0, 0, 5) * b.Circle(2), b.Pos(0, 0, 10) * b.Circle(3)])


def sweep_off_path_start(b):
    path = b.CenterArc((0, 0, 0), 20, 0, 90)
    profile = b.Plane.YZ.move(b.Location((20, 0, 0))) * b.Pos(0, 1) * b.Circle(2)
    return b.sweep(profile, path)


def stepped_shell(b):
    """An L-shaped step hollowed open at its highest face. OCCT leaves the part unchanged when it is
    opened at its lower top face, whose edge with the riser is concave."""
    part = b.Box(20, 10, 10) + b.Pos(-5, 0, 7.5) * b.Box(10, 10, 5)
    return b.offset(part, -1, openings=part.faces().sort_by(b.Axis.Z)[-1])


def fillet_beside_arc(b):
    """A D shape, a 10 × 6 rectangle closed by a half circle, with its straight front top edge
    rounded. The rectangle reaches past the circle, so that the two only meet at its ends, and the
    cylinder is turned so that its period cut is not along either line where they meet."""
    part = b.Pos(0, -0.5, 0) * b.Box(10, 6, 5) + b.Pos(0, 2.5, 0) * b.Rot(0, 0, 90) * b.Cylinder(5, 5)
    front = [e for e in part.edges().filter_by(b.Axis.X) if e.center().Y < -3 and e.center().Z > 2]
    return b.fillet(front, 1)


def _circles(part, keep=lambda e: True):
    return [e for e in part.edges() if e.geom_type.name == "CIRCLE" and keep(e)]


def filleted_hole_rims(b):
    """A plate with a hole through it, both rims of the hole rounded: tori."""
    part = b.Box(40, 30, 10) - b.Cylinder(6, 10)
    return b.fillet(_circles(part), 1.5)


def filleted_cylinder_rim(b):
    """A cylinder's top rim rounded with a radius more than half its own: the ball's centre is
    nearer the axis than the radius, so the fillet is no ring torus."""
    part = b.Cylinder(3.6, 10)
    return b.fillet(_circles(part, lambda e: e.center().Z > 0), 2)


def filleted_thin_cylinder_rim(b):
    """A fillet that nearly uses up the end of a thin cylinder."""
    part = b.Cylinder(0.65, 4)
    return b.fillet(_circles(part, lambda e: e.center().Z > 0), 0.6)


def chamfered_cylinder_rims(b):
    part = b.Cylinder(3, 5)
    return b.chamfer(_circles(part), 1)


def filleted_cone_rim(b):
    part = b.Cone(6, 2, 10)
    return b.fillet(_circles(part, lambda e: e.center().Z < 0), 1)


def filleted_boss_foot(b):
    """A cylinder standing on a plate, the concave rim where they meet rounded."""
    part = b.Box(10, 10, 2) + b.Pos(0, 0, 2.5) * b.Cylinder(2, 5)
    return b.fillet(_circles(part, lambda e: abs(e.center().Z - 1) < 1e-6), 1)


def filleted_rounded_box_top(b):
    """An extruded rounded rectangle with its top loop rounded: cylinders and tori meeting
    tangentially."""
    part = b.extrude(b.RectangleRounded(20, 12, 3), 5)
    return b.fillet(part.edges().group_by(b.Axis.Z)[-1], 1)


def chamfered_slot_top(b):
    part = b.extrude(b.SlotOverall(12, 4), 5)
    return b.chamfer(part.edges().group_by(b.Axis.Z)[-1], 0.5)


def _cutting_fillet(b, edges, radius):
    return getattr(b, "fillet_cut", b.fillet)(edges, radius)


def rounded_ring_ends(b):
    """A quarter of a thick ring with the corners where its ends meet its outside rounded: cylinders
    tangent to a plane and a cylinder."""
    profile = b.Plane.XZ * b.Pos(8, 2) * b.Rectangle(4, 4)
    part = b.revolve(profile, b.Axis.Z, 90)
    outside = [
        e for e in part.edges().filter_by(b.Axis.Z) if abs((e.center().X ** 2 + e.center().Y ** 2) ** 0.5 - 10) < 0.01
    ]
    return _cutting_fillet(b, outside, 1)


def rounded_split_ring_top(b):
    """A tube with a slot through its wall and its whole top rounded: tori and cylinders meeting at
    square corners."""
    ring = b.Cylinder(5, 3) - b.Cylinder(4, 3)
    ring = ring - b.Pos(4.75, 0, 0) * b.Box(2.5, 1, 5)
    return _cutting_fillet(b, ring.edges().group_by(b.Axis.Z)[-1], 0.2)


def drafted_rounded_box(b):
    """An extruded rounded rectangle with its sides drafted about its bottom: planes and cones."""
    part = b.extrude(b.RectangleRounded(20, 12, 3), 5)
    return b.draft(part.faces().filter_by(b.Axis.Z, reverse=True), b.Plane.XY, 3)


def shelled_rounded_slot(b):
    """A slot with its top rounded, hollowed open at its bottom."""
    part = b.extrude(b.SlotOverall(20, 8), 5)
    part = b.fillet(part.edges().group_by(b.Axis.Z)[-1], 1)
    return b.offset(part, -0.5, openings=part.faces().sort_by(b.Axis.Z)[0])


def shelled_drafted_box_rounded_top(b):
    """A drafted rounded box hollowed open at its bottom, then its top edge rounded."""
    part = drafted_rounded_box(b)
    part = b.offset(part, -1, openings=part.faces().sort_by(b.Axis.Z)[0])
    return b.fillet(part.edges().group_by(b.Axis.Z)[-1], 0.8)


def offset_rounded_cylinder(b):
    """A cylinder with its top rim rounded, offset out: the rounding moves and the bottom rim
    opens into a new rounding."""
    part = b.Cylinder(3, 5)
    part = b.fillet([e for e in part.edges() if e.center().Z > 0], 1)
    return b.offset(part, 0.5)


def mirrored_rounded_box(b):
    """A rounded box rounded along its top, moved off the plane and reflected in it."""
    part = b.extrude(b.RectangleRounded(20, 12, 3), 5)
    part = b.fillet(part.edges().group_by(b.Axis.Z)[-1], 1)
    return b.mirror(b.Pos(5, 3, 0) * part, about=b.Plane.YZ)


def mirrored_loft(b):
    part = b.loft([b.Circle(4), b.Pos(0, 0, 10) * b.Rectangle(6, 6)])
    return b.mirror(b.Pos(3, 2, 0) * part, about=b.Plane.XZ)


def mirrored_drafted_box(b):
    """The drafted rounded box turned upside down by reflecting it in the XY plane."""
    return b.mirror(b.Pos(2, 1, 0) * drafted_rounded_box(b), about=b.Plane.XY)


def helical_spring(b):
    """Round wire swept along a helix by a Frenet frame, as the vacuum's springs are."""
    path = b.Helix(2, 6, 3)
    return b.sweep(b.Plane(path @ 0, z_dir=path % 0) * b.Circle(0.4), path, is_frenet=True)


def helical_vane(b):
    """A blade standing out from the axis, swept along a helix by a Frenet frame, as the vacuum's
    brush vanes are."""
    path = b.Helix(60, 12, 6, center=(0, 0, -6))
    start = path @ 0
    plane = b.Plane(origin=start, x_dir=(start.X, start.Y, 0), z_dir=path % 0)
    return b.sweep(plane * b.Rectangle(2, 0.6), path, is_frenet=True)


def spline_blade(b):
    """A blade swept along a spline in a plane, standing on it, as the impeller's are."""
    path = b.Spline((8, 0, 1.5), (14, -5, 1.5), (20, -14, 1.5))
    plane = b.Plane(path @ 0, x_dir=(0, 0, 1), z_dir=path % 0)
    return b.sweep(plane * b.Rectangle(6, 1), path)


def spline_arm(b):
    """An arm of a thin wide section swept along a spline with end tangents, as the pencil's clip
    is."""
    path = b.Spline((4, 0, 50), (4.6, 0, 44), (6, 0, 30), (5.5, 0, 20), tangents=[(0, 0, -1), (0, 0, -1)])
    plane = b.Plane(path @ 0, x_dir=(1, 0, 0), z_dir=path % 0)
    return b.sweep(plane * b.Rectangle(0.6, 2.4), path)


def mirrored_spring(b):
    """A spring mirrored, as the vacuum's left wheel module is."""
    return b.mirror(b.Pos(5, 0, 0) * helical_spring(b), b.Plane.YZ)


def bladed_disc(b):
    """Three blades swept along a spline in a plane, standing on a disc and fused to it, as the
    impeller's are."""
    disc = b.Pos(0, 0, 0.75) * b.Cylinder(14, 1.5)
    path = b.Spline((4, 0, 1.5), (7, -2.5, 1.5), (10, -7, 1.5))
    plane = b.Plane(path @ 0, x_dir=(0, 0, 1), z_dir=path % 0)
    for i in range(3):
        blade = b.sweep(plane * b.Pos(1.5, 0) * b.Rectangle(3, 0.5), path)
        disc = disc + b.Rot(0, 0, 120 * i) * blade
    return disc


def clip_arm(b):
    """A strip swept along a spline from inside a ring's wall to a pin whose ends are flush with its
    sides, all fused, as the pencil's clip is."""
    ring = b.Pos(0, 0, 111) * (b.Cylinder(4.2, 6) - b.Cylinder(3.6, 6))
    path = b.Spline(
        (4.05, 0, 113.5),
        (4.65, 0, 106),
        (5.4, 0, 95),
        (4.9, 0, 86),
        (4.85, 0, 81),
        tangents=[(0, 0, -1), (0, 0, -1)],
    )
    arm = b.sweep(b.Plane(path @ 0, x_dir=(1, 0, 0), z_dir=path % 0) * b.Rectangle(0.6, 2.4), path)
    # Turned about its axis so that OCCT's seam is not along the line where the arm's end meets it.
    pad = b.Pos(4.55, 0, 81) * b.Rot(90, 0, 0) * b.Rot(0, 0, 45) * b.Cylinder(0.55, 2.4)
    return ring + arm + pad


def extruded_arc_with_hole(b):
    """A face of two lines and an arc through three points, with a circle cut out of it."""
    outer = b.make_face(
        [b.Line((0, 0), (10, 0)), b.ThreePointArc((10, 0), (13, 5), (10, 10)), b.Line((10, 10), (0, 0))]
    )
    return b.extrude(outer - b.Pos(7, 3) * b.Circle(1.5), 2)


def extruded_full_arc_both_ways(b):
    """A face of one arc turned through a whole circle, extruded 5 each way."""
    return b.extrude(b.make_face(b.CenterArc((1, 2), 3, 0, 360)), 5, both=True)


def extruded_downwards(b):
    """A negative amount extrudes against the sketch's normal."""
    return b.extrude(b.Plane.XY.offset(2) * b.Circle(2), -4)


def tilted_arc_with_hole_cut_from_box(b):
    """A profile with an arc through three points and a hole, on a tilted plane, extruded both ways
    and cut from a box."""
    plane = b.Plane((3, -2, 5), x_dir=(1, 1, 0), z_dir=(-1, 1, 2))
    outer = b.make_face([b.Line((-3, -3), (3, -3)), b.ThreePointArc((3, -3), (5, 0), (3, 3)), b.Line((3, 3), (-3, -3))])
    cutter = b.extrude(plane * (outer - b.Pos(1, 0) * b.Circle(0.8)), 2.5, both=True)
    return b.Box(14, 14, 14) - cutter


def joined_and_intersected_extrusions(b):
    """Two extrusions joined, then intersected with a sphere."""
    slab = b.extrude(b.Rectangle(10, 6), 4)
    post = b.extrude(b.Plane.XY.offset(-1) * b.Pos(2, 0) * b.Circle(2), 8)
    return (slab + post) & (b.Pos(0, 0, 1) * b.Sphere(7))


FIXTURES = {
    f.__name__: f
    for f in [
        box,
        cylinder,
        sphere,
        cone,
        torus,
        placed_box,
        extruded_rectangle,
        extruded_circle,
        extruded_hexagon,
        revolved_profile,
        revolved_quarter,
        box_minus_cylinder,
        union_of_boxes,
        sphere_and_box,
        plate_with_holes,
        crossed_cylinders,
        touching_boxes,
        boss_on_box,
        pocketed_box,
        slotted_box,
        filleted_box,
        filleted_vertical_edges,
        chamfered_box,
        offset_box,
        shelled_box,
        drafted_box,
        lofted_circle_to_square,
        swept_circle,
        box_with_void,
        three_section_loft,
        sweep_off_path_start,
        stepped_shell,
        fillet_beside_arc,
        filleted_hole_rims,
        filleted_cylinder_rim,
        filleted_thin_cylinder_rim,
        chamfered_cylinder_rims,
        filleted_cone_rim,
        filleted_boss_foot,
        filleted_rounded_box_top,
        chamfered_slot_top,
        rounded_ring_ends,
        rounded_split_ring_top,
        drafted_rounded_box,
        shelled_rounded_slot,
        shelled_drafted_box_rounded_top,
        offset_rounded_cylinder,
        mirrored_rounded_box,
        mirrored_loft,
        mirrored_drafted_box,
        helical_spring,
        helical_vane,
        spline_blade,
        spline_arm,
        mirrored_spring,
        bladed_disc,
        clip_arm,
        extruded_arc_with_hole,
        extruded_full_arc_both_ways,
        extruded_downwards,
        tilted_arc_with_hole_cut_from_box,
        joined_and_intersected_extrusions,
    ]
}
