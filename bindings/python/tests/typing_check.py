# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Calls a type checker must accept with golf_py.pyi: one value, a list and a selection where several
are taken, and a selection used as a sequence. Checked by this target's `[typecheck]`."""

from golf_py import FeatureReport, FeatureStatus
from golf_py import EdgeList, EntityMatches, FaceList, Location, MatchIssue, Part, Plane, UnmatchedEntities, VertexList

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
other = Part.cuboid(10, 20, 30)
vertices = part.vertices()
matches: EntityMatches = part.compare_entities(other, include_freeform=True)
placed = part.compare_entities(other, Location.IDENTITY, 1e-3, all_owners=True)
forward_faces: FaceList = matches.forward_faces(faces)
forward_faces = matches.forward_faces(faces[0])
forward_faces = matches.reverse_faces([faces[0], faces[1]])
forward_edges: EdgeList = matches.forward_edges(edges)
forward_edges = matches.forward_edges(edges[0])
forward_edges = matches.reverse_edges([edges[0], edges[1]])
forward_vertices: VertexList = matches.forward_vertices(vertices)
forward_vertices = matches.forward_vertices(vertices[0])
forward_vertices = matches.reverse_vertices([vertices[0], vertices[1]])
unmatched: UnmatchedEntities = placed.unmatched_after()
issues: list[MatchIssue] = matches.issues()
summary = (
    matches.transform(),
    matches.ambiguous(),
    matches.complete(),
    unmatched.faces(),
    unmatched.edges(),
    unmatched.vertices(),
)
codes = [
    (issue.code(), issue.side(), issue.message(), issue.faces(), issue.edges(), issue.vertices()) for issue in issues
]
