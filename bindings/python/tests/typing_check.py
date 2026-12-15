# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Calls a type checker must accept with golf_py.pyi: one value, a list and a selection where several
are taken, and a selection used as a sequence. Checked by this target's `[typecheck]`."""

from golf_py import FeatureReport, FeatureStatus, Part, Plane

part = Part.cuboid(10, 20, 30)
edges = part.edges()
faces = part.faces()

part.fillet(edges, 1)
part.fillet(edges[0], 1)
part.fillet([edges[0], edges[1]], 1)
part.shell(1, faces)
part.draft(faces, Plane.XY, 2)

areas = [face.area(part) for face in faces]
first = faces.index(faces[0])
seen = faces[0] in faces

report = FeatureReport()
report.add(part.features(occlusion=False))
features = report.for_part(part)
if features.is_current(part) and features.status() == FeatureStatus.Complete:
    for corner in features.sharp_corners():
        for edge in corner.edges():
            length = edge.length(part)
    for hole in features.holes():
        for step in hole.steps():
            pieces = [piece for face in step.faces() for piece in face.resolve(part)]
