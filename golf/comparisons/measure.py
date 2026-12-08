# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""What is compared for each part, read through build123d's API so it works on either kernel."""

from collections import Counter


def _kind(shape):
    kind = shape.geom_type
    return getattr(kind, "name", str(kind))


def _is_seam(edge, faces):
    """Whether OCCT uses `edge` as a seam: twice by one face, across its period. This kernel has
    no seam edges, so OCCT's are counted apart. Shapes from this kernel have none."""
    wrapped = getattr(edge, "wrapped", None)
    if wrapped is None or not hasattr(wrapped, "TShape"):
        return False
    from OCP.BRep import BRep_Tool

    return any(BRep_Tool.IsClosed_s(wrapped, f.wrapped) for f in faces)


def _edge_kinds(part, seams):
    """The edges' kinds, leaving out OCCT's seams and counting as one the edges of one kind that
    OCCT splits only at a vertex of a seam, which this kernel, with no seams, keeps whole."""
    edges = [e for e in part.edges() if not any(e.is_same(s) for s in seams)]
    if not seams:
        return dict(sorted(Counter(_kind(e) for e in edges).items()))
    group = list(range(len(edges)))

    def root(i):
        while group[i] != i:
            group[i] = group[group[i]]
            i = group[i]
        return i

    for v in part.vertices():
        if not any(any(v.is_same(w) for w in s.vertices()) for s in seams):
            continue
        at = [i for i, e in enumerate(edges) if any(v.is_same(w) for w in e.vertices())]
        if len(at) == 2 and _kind(edges[at[0]]) == _kind(edges[at[1]]):
            group[root(at[0])] = root(at[1])
    kept = {root(i): _kind(e) for i, e in enumerate(edges)}
    return dict(sorted(Counter(kept.values()).items()))


def measure(part):
    box = part.bounding_box()
    faces = part.faces()
    seams = [e for e in part.edges() if _is_seam(e, faces)]
    centre = part.center()
    return {
        "volume": part.volume,
        "area": part.area,
        "centre": [centre.X, centre.Y, centre.Z],
        "box": [[box.min.X, box.min.Y, box.min.Z], [box.max.X, box.max.Y, box.max.Z]],
        "faces": dict(sorted(Counter(_kind(f) for f in faces).items())),
        "edges": _edge_kinds(part, seams),
        "seams": len(seams),
    }
