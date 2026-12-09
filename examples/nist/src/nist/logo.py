# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""NIST's logo, engraved into a part.

The logo is two closed outlines, the N and the joined I-S-T, measured from NIST's CTC 1 and CTC 4
STEP files, where it is the same shape at two sizes. Points are (u, v) in units of the cap height,
with u along the text from the N's left edge and v up from the baseline. Each step from the last
point is a line ("L", end) or an arc ("A", through, end).
"""

from golf_py import Location, Sketch, SketchCurve

from nist.features import CLEAR

OUTLINES = [
    # N
    (
        (0.0, 0.0),
        [
            ("L", (0.0, 0.810806089)),
            ("A", (0.138144844, 1.013243644), (0.377012356, 0.9584052)),
            ("L", (1.061335778, 0.218376756)),
            ("A", (1.092777244, 0.2118484), (1.109176978, 0.239457022)),
            ("L", (1.109176978, 1.0)),
            ("L", (1.317994622, 1.0)),
            ("L", (1.317994622, 0.234476133)),
            ("A", (1.161154933, 0.013225956), (0.900454178, 0.087961644)),
            ("L", (0.269310489, 0.773934844)),
            ("A", (0.229745556, 0.783096667), (0.206832844, 0.749565644)),
            ("L", (0.206832844, 0.0)),
            ("L", (0.0, 0.0)),
        ],
    ),
    # IST
    (
        (1.452073244, 0.279715867),
        [
            ("L", (1.452073244, 1.0)),
            ("L", (1.660890889, 1.0)),
            ("L", (1.660890889, 0.279715867)),
            ("A", (1.682224489, 0.228212044), (1.733728267, 0.206878444)),
            ("L", (2.714492667, 0.206878444)),
            ("A", (2.796900622, 0.302479911), (2.710659911, 0.394638667)),
            ("L", (2.107203556, 0.394638667)),
            ("A", (1.781377689, 0.6854128), (2.084275378, 1.0)),
            ("L", (3.791159511, 1.0)),
            ("L", (3.791159511, 0.789265956)),
            ("L", (3.363873822, 0.789265956)),
            ("L", (3.363873822, 0.0)),
            ("L", (3.157041022, 0.0)),
            ("L", (3.157041022, 0.789265956)),
            ("L", (2.111036311, 0.789265956)),
            ("A", (2.009423867, 0.699389733), (2.1033708, 0.601528533)),
            ("L", (2.745154844, 0.601528533)),
            ("A", (3.001813733, 0.300764267), (2.745154844, 0.0)),
            ("L", (1.731789067, 0.0)),
            ("A", (1.534000089, 0.081926889), (1.452073244, 0.279715867)),
        ],
    ),
]


def sketch(start, steps, height):
    """One outline at cap height `height`, on XY with u along x and v along y."""

    def scale(p):
        return (p[0] * height, p[1] * height)

    a = scale(start)
    curves = []
    for step in steps:
        b = scale(step[-1])
        if step[0] == "A":
            curves.append(SketchCurve.arc_through(a, scale(step[1]), b))
        else:
            curves.append(SketchCurve.line(a, b))
        a = b
    return Sketch.from_curves(curves)


def engrave(part, at, height, depth):
    """Cuts the logo `depth` into `part`. `at` is a location on the face: its origin at the N's
    bottom left corner, its x along the text, its y up the letters and its z out of the material."""
    for start, steps in OUTLINES:
        cutter = sketch(start, steps, height).extrude(depth + CLEAR)
        cutter.move_by(Location.translation(0, 0, -depth))
        cutter.move_by(at)
        part.cut(cutter)
