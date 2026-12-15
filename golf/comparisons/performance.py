# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Times golf_py on a few small workloads and prints them as JSON: ./run.sh performance.py

Run each build in its own process. Making the bodies is outside each timed interval; mesh times
include the conversion to Python lists. The torus accuracy checks are not timed.
"""

import argparse
import gc
import json
import math
import statistics
import time

import golf_py as g


def mass(body):
    return body.volume(), body.area(), body.centre()


def sample(setup, operation, repeats):
    times = []
    for i in range(repeats + 2):
        args = setup()
        start = time.perf_counter_ns()
        result = operation(args)
        elapsed = (time.perf_counter_ns() - start) / 1e6
        if i >= 2:
            times.append(elapsed)
        del result
    return {"median_ms": statistics.median(times), "samples_ms": times}


def box():
    return g.Part.cuboid(10, 20, 30)


def fresh_box():
    """A box whose faces have no measure yet: moving a body drops its measures."""
    body = box()
    body.move_by(g.Location.translation(1, 2, 3))
    return body


def ready_mass():
    body = box()
    mass(body)
    return body


def ready_bounds():
    body = box()
    body.bounding_box()
    return body


def boxes():
    a = g.Part.cuboid(10, 10, 10)
    return a, g.Part.cuboid(10, 10, 10, at=g.Location.translation(5, 5, 5))


def torus_mesh(body):
    mesh = body.mesh(0.05, math.degrees(0.2))
    return mesh.points(), mesh.triangles(), mesh.unique_faces(), mesh.triangle_face_indices(), mesh.open_edges()


def ready_torus():
    body = g.Part.torus(10, 2)
    body.mesh(0.05, math.degrees(0.2))
    return body


def sub(a, b):
    return tuple(x - y for x, y in zip(a, b))


def dot(a, b):
    return sum(x * y for x, y in zip(a, b))


def cross(a, b):
    return (a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0])


def unit(a):
    length = math.sqrt(dot(a, a))
    return tuple(x / length for x in a)


def angle(a, b):
    return math.acos(max(-1.0, min(1.0, dot(a, b))))


def torus_accuracy(requested_angle):
    mesh = g.Part.torus(10, 2).mesh(0.05, math.degrees(requested_angle))
    points, triangles = mesh.points(), mesh.triangles()
    normals = [unit((x - 10 * x / math.hypot(x, y), y - 10 * y / math.hypot(x, y), z)) for x, y, z in points]
    most_edge = most_facet = most_distance = 0.0
    uses = {}
    for t in triangles:
        a, b, c = (points[i] for i in t)
        facet = unit(cross(sub(b, a), sub(c, a)))
        for i in t:
            most_facet = max(most_facet, angle(facet, normals[i]))
        for i, j in ((t[0], t[1]), (t[1], t[2]), (t[2], t[0])):
            key = tuple(sorted((i, j)))
            uses[key] = uses.get(key, 0) + 1
            most_edge = max(most_edge, angle(normals[i], normals[j]))
        # A barycentric grid checks the triangle interiors as well as their edges.
        for i in range(5):
            for j in range(5 - i):
                p = tuple((i * x + j * y + (4 - i - j) * z) / 4 for x, y, z in zip(a, b, c))
                distance = abs(math.hypot(math.hypot(p[0], p[1]) - 10, p[2]) - 2)
                most_distance = max(most_distance, distance)
    return {
        "requested_angle": requested_angle,
        "triangles": len(triangles),
        "max_edge_normal_angle": most_edge,
        "max_facet_normal_angle": most_facet,
        "max_sampled_distance_mm": most_distance,
        "edges_without_two_triangles": sum(n != 2 for n in uses.values()),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repeats", type=int, default=15)
    args = parser.parse_args()
    gc.disable()
    cases = {
        "box_mass_first": (fresh_box, mass),
        "box_mass_repeat": (ready_mass, mass),
        "box_bounds_first": (box, lambda b: b.bounding_box()),
        "box_bounds_repeat": (ready_bounds, lambda b: b.bounding_box()),
        "box_union": (boxes, lambda ab: ab[0].fuse(ab[1])),
        "torus_mesh_first": (lambda: g.Part.torus(10, 2), torus_mesh),
        "torus_mesh_repeat": (ready_torus, torus_mesh),
    }
    result = {name: sample(setup, operation, args.repeats) for name, (setup, operation) in cases.items()}
    result["torus_accuracy"] = [torus_accuracy(a) for a in (0.2, 0.4)]
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
