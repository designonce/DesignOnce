# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Builds the parts of parts.mjs with golf_py and prints what is measured of them, one JSON line
each, for check.sh to compare with what parts.mjs prints through golf_js."""

import json
import math
import os
import sys
import warnings

import golf_py as g


def nums(xs):
    return list(xs)


def measured(part):
    box = part.bounding_box()
    return {
        "volume": part.volume(),
        "area": part.area(),
        "centre": nums(part.centre()),
        "box": nums(box.min()) + nums(box.max()),
        "faces": [key.text() for key in part.faces().debug_record_keys()],
        "kinds": [str(f.kind(part)).split(".")[-1] for f in part.faces()],
        "edges": len(part.edges()),
        "issues": [[str(i.kind()).split(".")[-1], i.message()] for i in part.validate()],
        "meshed": error(lambda: part.mesh(0.1, 20)),
        "made": len(part.debug_record().made_keys()) if part.debug_record() is not None else None,
    }


def error(make):
    try:
        make()
    except g.GolfError as e:
        return [e.kind, e.operation, [k.text() for k in e.debug_record_keys]]
    return None


def sheet_values(part, sheets):
    def one(s):
        box = s.bounding_box(part)
        return [
            s.debug_record_key().text(),
            len(s.faces(part)),
            len(s.edges(part)),
            len(s.vertices(part)),
            s.area(part),
            s.is_closed(part),
            nums(box.min()) + nums(box.max()),
            s.colour(part),
        ]

    return [
        [s.debug_record_key().text() for s in part.sheets()],
        [part.num_solids(), part.num_sheets(), part.num_wireframes(), len(part.wireframes())],
        [one(s) for s in sheets],
    ]


def built(make):
    """A new part holding what `make` adds to it."""
    part = g.Part.empty()
    make(part)
    return part


def square_face():
    """A 2 by 2 square sheet about the origin, with the sketch it was made from."""
    return built(lambda p: g.Sketch.rectangle(p, 2, 2).face(p))


def bracket_and_tool():
    """A 2 by 3 by 4 bracket about the origin, and a unit cube about (12, 0, 0)."""
    return g.Part.union([g.Part.cuboid(2, 3, 4), g.Part.cuboid(1, 1, 1, g.Location.translation(12, 0, 0))])


def bracket_and_sheet():
    """The bracket and the cube of `bracket_and_tool`, the cube made a sheet."""
    part = bracket_and_tool()
    part.bodies()[1].into_sheet(part)
    return part


def owner_mesh_values():
    """The product's mesh, then each body's and sheet's own mesh, then their closed meshes."""
    part = bracket_and_sheet()

    def counted(m):
        return [
            sorted(f.debug_record_key().text() for f in m.unique_faces()),
            len(m.triangle_face_indices()),
            len(m.issues()),
            len(m.open_edges()),
        ]

    owners = [*part.bodies(), *part.sheets()]
    return (
        [counted(part.mesh(0.1, 20))]
        + [counted(o.mesh(part, 0.1, 20)) for o in owners]
        + [counted(o.closed_mesh(part, 0.1, 20)) for o in owners]
    )


def split_bracket_mesh():
    part = bracket_and_tool()
    bracket = part.bodies()[0]
    part.cut(g.Part.cuboid(0.2, 10, 10))
    return bracket.mesh(part, 0.1, 20)


def sheet_boolean(name):
    part = square_face()
    getattr(part, name)(built(lambda p: g.Sketch.rectangle(p, 2, 2).translate(p, 1, 1).face(p)))
    return [part.num_sheets(), part.area(), [key.text() for key in part.faces().debug_record_keys()], len(part.edges())]


def diff_totals_values():
    a = g.Part.cuboid(10, 10, 10)
    b = g.Part.cuboid(12, 10, 10, at=g.Location.translation(1, 0, 0))
    values = []
    for method in ("exact", "mesh"):
        totals = g.diff(a, b, chord=0.01, method=method).totals()
        row = [totals.added(), totals.removed(), totals.common(), totals.net()]
        assert row[3] == row[0] - row[1]
        values.append(row)
    return values


def refined_diff_values():
    shell = g.Part.sphere(5)
    shell.cut(g.Part.sphere(4.9, at=g.Location.translation(0.09, 0, 0)))
    delta = shell.diff(g.Part.empty(), chord=0.05, angle=45, method="mesh")
    assert delta.chord() == 0.0125
    region = delta.removed()[0].part_with_sources()
    sources = {face for row in region.sources() for face in row.sources(0)}
    assert sources == set(shell.faces())
    return [delta.chord(), delta.deviation(), delta.fallback(), len(sources), delta.totals().removed()]


def feature_values(part):
    found = part.features()
    assert found.occlusion_status() == g.FeatureStatus.Complete, found.skipped()
    axis = lambda a: [nums(a.origin()), nums(a.direction())]

    def faces(handles):
        return [[face.debug_record_key().text(), face.area(part)] for face in handles]

    return {
        "thin_walls": [
            [
                [f.debug_record_key().text() for f in w.faces()],
                w.thickness(),
                [v for p in w.nearest_points() for v in p],
            ]
            for w in found.thin_walls()
        ],
        "holes": [
            [
                axis(h.axis()),
                h.kind(),
                h.diameter(),
                h.depth(),
                [f.debug_record_key().text() for f in h.faces()],
                h.entry_occluded(),
                h.exit_occluded(),
                [
                    [
                        s.kind(),
                        [f.debug_record_key().text() for f in s.faces()],
                        s.min_radius(),
                        s.max_radius(),
                        s.depth(),
                        s.tip_angle(),
                        s.half_angle(),
                        s.start(),
                        s.length(),
                    ]
                    for s in h.steps()
                ],
                None if h.thread() is None else faces(h.thread().faces()),
            ]
            for h in found.holes()
        ],
        "threads": [
            [
                str(t.kind()).split(".")[-1],
                axis(t.axis()),
                t.major_diameter(),
                t.minor_diameter(),
                faces(t.major_faces()),
                faces(t.minor_faces()),
                faces(t.flanks()),
                faces(t.faces()),
                t.pitch_diameter(),
                str(t.side()).split(".")[-1],
                None if t.hand() is None else str(t.hand()).split(".")[-1],
                t.pitch(),
                t.starts(),
                t.flank_angle(),
                t.taper(),
                t.length(),
                t.designation(),
                None if t.cosmetic() is None else t.cosmetic().debug_record_key().text(),
            ]
            for t in found.threads()
        ],
        "pockets": [[p.region(), faces(p.floors()), nums(p.up()), faces(p.faces())] for p in found.pockets()],
        "fillets": [
            [faces(f.faces()), f.min_radius(), f.max_radius(), f.is_convex(), f.is_concave()] for f in found.fillets()
        ],
        "chamfers": [[faces(c.faces()), c.width()] for c in found.chamfers()],
        "blends": [
            [
                [
                    [faces(f.faces()), f.min_radius(), f.max_radius(), f.is_convex(), f.is_concave()]
                    for f in b.fillets()
                ],
                [[faces(c.faces()), c.width()] for c in b.chamfers()],
                faces(b.others()),
                faces(b.faces()),
            ]
            for b in found.blends()
        ],
        "occluded": [faces(o.faces()) for o in found.occluded()],
        "sharp_corners": [
            [
                [[v.debug_record_key().text(), nums(v.point(part))] for v in c.vertices()],
                faces(c.faces()),
                [[e.debug_record_key().text(), e.length(part)] for e in c.edges()],
            ]
            for c in found.sharp_corners()
        ],
        "skipped": found.skipped(),
        "preparation_skipped": [
            [str(s.stage()).split(".")[-1], s.debug_record_key().text(), s.message()]
            for s in found.preparation_skipped()
        ],
    }


def machined_values():
    depth_rounding = 1e-12  # Rounding of the axis extent against the fixture's closed-form depth.
    block = g.Part.cuboid(10, 10, 10)
    top = [g.Location.translation(0, 0, 5)]
    through, blind, bore, sink, pocket = [block.fork() for _ in range(5)]
    through.hole(top, 1)
    blind.hole(top, 1, 3)
    bore.counter_bore_hole(top, 1, 2, 1)
    sink.counter_sink_hole(top, 1, 2)
    pocket.cut(g.Part.cuboid(4, 4, 4, at=g.Location.translation(0, 0, 4)))
    cavity = g.Part.cuboid(6, 6, 6)
    cavity.cut(g.Part.cuboid(2, 2, 2))
    rounded = block.fork()
    rounded.fillet(rounded.edges()[0], 1)
    chamfered = block.fork()
    chamfered.chamfer(chamfered.edges()[0], 1)
    parts = [g.Part.cuboid(10, 10, 1), through, blind, bore, sink, pocket, cavity, rounded, chamfered]
    values = [feature_values(p) for p in parts]
    for row, kinds, depth in zip(
        values[1:5],
        [["Cylinder"], ["Cylinder", "FlatBase"], ["Counterbore", "Cylinder"], ["Countersink", "Cylinder"]],
        [10, 3, 10, 10],
        strict=True,
    ):
        assert len(row["holes"]) == 1
        hole = row["holes"][0]
        assert [s[0] for s in hole[7]] == kinds
        assert abs(hole[3] - depth) <= depth_rounding, (hole[3], depth)
    assert values[0]["thin_walls"][0][1] == 1
    assert len(values[5]["pockets"]) == 1
    (corner,) = values[5]["sharp_corners"]
    assert [len(handles) for handles in corner] == [4, 5, 8]
    (cavity_faces,) = values[6]["occluded"]
    assert len(cavity_faces) == 6
    (fillet_row,) = values[7]["fillets"]
    assert len(fillet_row[0]) == 1 and fillet_row[1] == 1 and fillet_row[2] == 1 and fillet_row[3] and not fillet_row[4]
    (chamfer_row,) = values[8]["chamfers"]
    assert len(chamfer_row[0]) == 1 and abs(chamfer_row[1] - 2**0.5) <= 1e-9
    return values


def featureless_values():
    values = feature_values(g.Part.cuboid(10, 10, 10))
    assert all(value == [] for value in values.values())
    return values


def feature_coverage_values():
    part = g.Part.cuboid(6, 3, 4)
    part.cut(g.Part.cuboid(1, 5, 2, g.Location.translation(0, 0, 1.5)))
    part.cut(g.Part.cuboid(4, 5, 2))
    part.cut(g.Part.cylinder(0.3, 1, g.Location.translation(-1.4, 0, -1)))
    full = part.features(0.2, 20)
    fast = part.features(0.2, 20, occlusion=False)
    empty = g.Part.empty()
    no_faces = empty.features()
    # A sphere has no planar or cylindrical approach directions.
    with warnings.catch_warnings(record=True) as caught:
        warnings.simplefilter("always")
        failed = g.Part.sphere(2).features(0.2, 20)
    (warning,) = caught
    assert warning.category is g.IncompleteFeatureWarning
    assert failed.status() == g.FeatureStatus.Partial
    assert failed.occlusion_status() == g.FeatureStatus.Failed
    assert failed.skipped()
    (failure,) = failed.stage_failures()
    assert failure.stage() == g.FeatureStage.Approaches
    assert full.occlusion_status() == g.FeatureStatus.Complete
    assert fast.occlusion_status() == g.FeatureStatus.Disabled
    assert fast.status() == no_faces.status() == g.FeatureStatus.Complete
    assert no_faces.occlusion_status() == g.FeatureStatus.Complete and no_faces.occluded() == []
    for found in (full, fast):
        (hole,) = found.holes()
        assert hole.entry_occluded() and not hole.exit_occluded()
        assert found.is_current(part) and hole.is_current(part)
        assert not found.is_current(part.fork())
    part.set_name("edited")
    assert not fast.is_current(part)
    disabled_error = error(fast.occluded)
    failed_error = error(failed.occluded)
    assert disabled_error is not None and disabled_error[0] == "FeatureUnavailable"
    assert failed_error is not None and failed_error[0] == "FeatureUnavailable"
    return [
        [
            str(found.status()).split(".")[-1],
            str(found.occlusion_status()).split(".")[-1],
            found.chord(),
            found.angle(),
            found.occlusion_enabled(),
            found.is_current(part),
        ]
        for found in (full, fast, no_faces, failed)
    ] + [disabled_error, failed_error, failure.message(), str(warning.message)]


def inspection_values():
    part = g.Part.cuboid(2, 2, 2)
    inputs = [
        g.MeasurementInput(part),
        g.MeasurementInput(part, g.Location.translation(10, 0, 0)),
    ]
    options = g.MeasurementOptions(
        inputs=inputs,
        settings=g.MeasurementSettings(properties=False, integrals=False),
    )
    report = g.measure([g.MeasurementSelection.part(0), g.MeasurementSelection.part(1)], options)
    a, b = part.vertices()[:2]
    first = g.MeasurementSelection.vertex(a, 0)
    second = g.MeasurementSelection.vertex(a, 1)
    assert error(lambda: g.measure([first, a], options)) == ["InvalidArgument", "measure", []]
    assert g.measure([first, second], options).minimum_distance == 10
    assert g.measure([a], g.MeasurementOptions(inputs=inputs[:1])).items()[0].position() == a.point(part)
    picked = part.measure([a, g.MeasurementSelection.vertex(b)])
    assert len(picked.minimum_distance_points) == 2
    assert picked.minimum_distance > 0
    assert report.minimum_distance == 8
    minimum = next(m for m in report.pairs()[0].measurements() if m.field() == g.MeasurementField.MinimumDistance)
    return [
        minimum.value(),
        minimum.unit(),
        str(minimum.status()).split(".")[-1],
        list(minimum.sources()),
        [
            [
                w.occurrence(),
                entity.debug_record_key().text() if (entity := w.entity()) is not None else None,
                nums(w.point()),
                nums(w.local()),
            ]
            for w in minimum.witnesses()
        ],
        len(report.diagnostics()),
    ]


def inspection_precision_values():
    rounding = 1e-12
    part = g.Part.cuboid(1, 1, 1)
    settings = g.MeasurementSettings(properties=False, integrals=False)
    report = g.measure(
        [g.MeasurementSelection.point((0, 0, 0), 0), g.MeasurementSelection.point((0.01, 0, 0), 0)],
        g.MeasurementOptions(
            inputs=[g.MeasurementInput(part, g.Location.translation(1e15, 1e15, 1e15))],
            settings=settings,
        ),
    )
    fields = report.pairs()[0].measurements()
    minimum = next(m for m in fields if m.field() == g.MeasurementField.MinimumDistance)
    delta = next(m for m in fields if m.field() == g.MeasurementField.DeltaX)
    points = [nums(w.local()) for w in minimum.witnesses()]
    assert abs(minimum.value() - 0.01) <= rounding
    assert points == [[0, 0, 0], [0.01, 0, 0]]
    assert abs(delta.value() - 0.01) <= rounding

    planes = g.measure(
        [
            g.MeasurementSelection.plane(g.Plane.XY),
            g.MeasurementSelection.plane(g.Plane((1e6, 0, 0), (1, 0, 0), (1e-7, 0, 1))),
        ],
        g.MeasurementOptions(settings=settings, pairs=[(0, 1), (1, 0)]),
    )
    assert error(lambda: planes.minimum_distance)[0] == "Ambiguous"
    assert [list(pair.selections()) for pair in planes.pairs()] == [[0, 1], [1, 0]]
    gaps = [
        next(m for m in p.measurements() if m.field() == g.MeasurementField.PlaneSeparation) for p in planes.pairs()
    ]
    assert abs(gaps[0].value() - 0.05) <= rounding
    assert gaps[0].value() == gaps[1].value()
    assert [nums(w.point()) for w in gaps[0].witnesses()] == [nums(w.point()) for w in reversed(gaps[1].witnesses())]
    return [minimum.value(), points, delta.value(), gaps[0].value(), [nums(w.point()) for w in gaps[0].witnesses()]]


def mirrored_box():
    part = box.placed_at([at(5, 3, 0)])[0]
    part.mirror_by(g.Plane.YZ)
    return part


def colour(value):
    part = box.fork()
    part.set_colour(value)
    return part.colour()


def faces_apart(count):
    """Each of the first `count` faces of the box, in a part of its own."""
    return [g.Sheet.from_faces(box, [face]) for face in box.faces()[:count]]


def sewn_values():
    sheet = g.Part.sew(faces_apart(6), 1e-3)
    solid = g.Part.sew_solid(faces_apart(6), 1e-3)
    closed = g.Part.sew(faces_apart(6), 1e-3)
    body = closed.sheets()[0].into_solid(closed, 1e-3).body()
    defaulted = g.Part.sew_solid(faces_apart(6))
    given = g.Part.sew(faces_apart(6), g.Tolerance.given(1e-3))
    picked = g.Part.sew(faces_apart(6), g.Tolerance.DEFAULT)
    picked.sheets()[0].into_solid(picked)
    apart = faces_apart(6)
    limited = g.Part.sew_limited(apart, 1e-3, apart[0].vertices(), apart[0].edges())
    return [
        sheet_values(sheet, sheet.sheets()),
        [solid.num_solids(), solid.num_sheets(), solid.volume(), len(solid.faces())],
        [body.debug_record_key().text(), closed.num_solids(), closed.num_sheets()],
        [defaulted.num_solids(), defaulted.volume(), given.num_sheets(), picked.num_solids()],
        len(box.match_faces(box.fork())),
        [limited.num_sheets(), len(limited.edges()), len(limited.vertices())],
    ]


def comparison_values():
    """Entity lookups between a plate and an independent copy with a groove across its top, and
    the issues of an ambiguous automatic alignment."""
    plate = g.Part.cuboid(40, 30, 10)
    grooved = g.Part.cuboid(40, 30, 10)
    grooved.cut(g.Part.cuboid(4, 40, 2, g.Location.translation(0, 0, 5)))
    top = plate.faces().highest(plate, g.Axis.Z)
    matches = plate.compare_entities(grooved, g.Location.IDENTITY)
    forward = matches.forward_faces(top)
    edges = matches.forward_edges(top[0].edges(plate))
    vertices = matches.forward_vertices(top[0].vertices(plate))
    sides = [matches.unmatched_before(), matches.unmatched_after()]
    ambiguous = plate.compare_entities(g.Part.cuboid(40, 30, 10))
    return [
        [matches.complete(), matches.ambiguous(), len(matches.issues())],
        list(matches.transform().position()),
        [key.text() for key in forward.debug_record_keys()],
        [key.text() for key in matches.reverse_faces(forward).debug_record_keys()],
        [
            [key.text() for key in edges.debug_record_keys()],
            [key.text() for key in matches.reverse_edges(edges).debug_record_keys()],
        ],
        [
            [key.text() for key in vertices.debug_record_keys()],
            [key.text() for key in matches.reverse_vertices(vertices).debug_record_keys()],
        ],
        [
            [
                [key.text() for key in u.faces().debug_record_keys()],
                [key.text() for key in u.edges().debug_record_keys()],
                [key.text() for key in u.vertices().debug_record_keys()],
            ]
            for u in sides
        ],
        error(lambda: matches.forward_faces(grooved.faces())),
        [ambiguous.ambiguous(), ambiguous.complete(), list(ambiguous.transform().position())],
        [
            [i.code(), i.side(), i.message(), [key.text() for key in i.faces().debug_record_keys()]]
            for i in ambiguous.issues()
        ],
    ]


def box_and_pin():
    """A box with a pin beside it as a second body, the box alone its product."""
    part = g.Part.union([g.Part.cuboid(20, 20, 10), g.Part.cylinder(2, 10, g.Location.translation(30, 0, 0))])
    part.set_product([part.bodies()[0]], [], [])
    return part


def product_comparison_values():
    """Lookups of a body outside the product, without and with `all_owners`, and of a sliver the
    tolerance cannot decide."""
    before, after = box_and_pin(), box_and_pin()
    pin = [face for face in before.faces() if face.kind(before) == g.SurfaceKind.Cylinder]
    products = before.compare_entities(after, g.Location.IDENTITY)
    every = before.compare_entities(after, g.Location.IDENTITY, g.Tolerance.DEFAULT, True)
    fitted = before.compare_entities(after, None, g.Tolerance.DEFAULT, True)
    block = g.Part.cuboid(10, 10, 10)
    shifted = g.Part.cuboid(10, 10, 10, g.Location.translation(10 - 5e-4, 0, 0))
    sliver = block.compare_entities(shifted, g.Location.IDENTITY, 1e-3)
    return [
        [len(before.bodies()), len(before.product_bodies())],
        error(lambda: products.forward_faces(pin)),
        [key.text() for key in products.unmatched_after().faces().debug_record_keys()],
        [key.text() for key in every.forward_faces(pin).debug_record_keys()],
        [fitted.ambiguous(), [key.text() for key in fitted.forward_faces(pin).debug_record_keys()]],
        sliver.complete(),
        [
            [
                i.code(),
                i.side(),
                [key.text() for key in i.faces().debug_record_keys()],
                [key.text() for key in i.edges().debug_record_keys()],
                [key.text() for key in i.vertices().debug_record_keys()],
            ]
            for i in sliver.issues()
        ],
        error(lambda: sliver.forward_faces(block.faces().highest(block, g.Axis.Z))),
        [key.text() for key in sliver.forward_faces(block.faces().lowest(block, g.Axis.X)).debug_record_keys()],
    ]


def thickened_values():
    thick = faces_apart(1)[0]
    thick.thicken(2)
    moved = faces_apart(1)[0]
    moved.offset(2)
    creased = g.Part.sew(faces_apart(2), 1e-3)
    creased.thicken(1)
    return [
        [thick.num_solids(), thick.num_sheets(), thick.volume(), len(thick.faces())],
        [moved.num_solids(), moved.num_sheets(), moved.area()],
        [creased.num_solids(), creased.num_sheets(), creased.volume(), len(creased.faces())],
    ]


at = g.Location.translation
z = g.Axis.Z
box = g.Part.cuboid(10, 20, 30)


def printed_text(name, handles):
    """The text a list of handles prints, made from their stable IDs."""
    ids = [h.stable_id() for h in handles]
    histories = {i.split("@", 1)[1] for i in ids}
    if not ids:
        return f"{name}([])"
    if len(histories) > 1:
        return f"{name}([{', '.join(ids)}])"
    numbers = ", ".join("#" + i.split("#", 1)[1].split("@", 1)[0] for i in ids)
    return f"{name}([{numbers}], history={histories.pop()})"


def printed_values():
    first = g.Part.cuboid(10, 20, 30)
    second = g.Part.cuboid(10, 20, 30)
    faces = first.faces()
    mixed = first.faces().highest(first, z) + second.faces().lowest(second, z) + first.faces().lowest(first, z)
    empty = faces - faces
    body = first.bodies()[0]
    face, edge, vertex = faces[0], first.edges()[0], first.vertices()[0]
    singles = [face, edge, vertex, body]
    return [
        [repr(h) == h.stable_id() for h in singles],
        [h.stable_id().split("#", 1)[0] for h in singles],
        repr(faces) == printed_text("FaceList", faces),
        repr(first.edges()) == printed_text("EdgeList", first.edges()),
        repr(first.vertices()) == printed_text("VertexList", first.vertices()),
        [
            repr(mixed) == printed_text("FaceList", mixed),
            len(mixed),
            len({h.stable_id().split("@", 1)[1] for h in mixed}),
        ],
        repr(empty),
        faces.stable_ids() == [h.stable_id() for h in faces],
    ]


plate = g.Part.difference(box, [g.Part.cylinder(2, 40)])


def remove_hole_across_edge():
    part = box.fork()
    cut = part.cut(g.Part.cylinder(2, 12, at=at(5, 0, 15)))
    part.remove_faces(cut.tool_faces())
    return part


def remove_fillet():
    part = box.fork()
    edge = part.edges().parallel_to(part, g.Axis.Y).highest(part, z).highest(part, g.Axis.X)
    filleted = part.fillet(edge, 2)
    part.remove_faces(filleted.treatment_faces())
    return part


PARTS = {
    "text": lambda: built(
        lambda p: g.Sketch.text(p, "OA", os.path.join(os.environ["GOLF_TEST_FONTS"], "Abel-Regular.ttf"), 12.7).extrude(
            p, 2
        )
    ),
    "cuboid": lambda: box,
    "fillet": lambda: box.fillet(box.edges().parallel_to(box, z), 2),
    "chamfer": lambda: box.chamfer(box.edges().highest(box, z), 1),
    "cut_all": lambda: box.cut_all([g.Part.cylinder(3, 40), g.Part.cylinder(2, 40, at=at(3, 5, 0))]),
    "fuse_placed": lambda: box.fuse_all(g.Part.cylinder(1, 34).placed_at(g.Location.polar(3, 4))),
    "revolve": lambda: built(
        lambda p: g.Sketch.rectangle(p, 2, 4).translate(p, 6, 0).place_on(p, g.Plane.XZ).revolve(p, z)
    ),
    "revolve_about": lambda: built(
        lambda p: (
            g.Sketch.rectangle(p, 2, 4).translate(p, 4, 2).revolve_about(p, g.Axis((10, 1, 2), (1, 0, 0)), (0, 1, 0))
        )
    ),
    "loft": lambda: built(
        lambda p: p.loft([g.Sketch.circle(p, 4), g.Sketch.rectangle(p, 6, 6).move_by(p, at(0, 0, 10))])
    ),
    "loft_ruled": lambda: built(
        lambda p: p.loft(
            [
                g.Sketch.rectangle(p, 2, 2),
                g.Sketch.rectangle(p, 4, 4).move_by(p, at(0, 0, 1)),
                g.Sketch.rectangle(p, 2, 2).move_by(p, at(0, 0, 2)),
            ],
            True,
            True,
        )
    ),
    "skin": lambda: g.Part.skin(
        [
            g.PathLoop(
                [
                    g.Path.line((-1, 0, h), (1, 0, h)),
                    g.Path.nurbs(
                        2,
                        [(1, 0, h), (1, 2, h + 1), (-1, 2, h - 1), (-1, 0, h)],
                        [1, 0.5, 0.5, 1],
                        [0, 0, 0, 0.5, 1, 1, 1],
                    ),
                ]
            )
            for h in (0, 3)
        ],
        True,
        True,
    ),
    "shell": lambda: box.shell(1, box.faces().highest(box, z)),
    "shell_outward": lambda: box.shell_outward(1, box.faces().highest(box, z)),
    "shell_outward_sharp": lambda: box.shell_outward_sharp(1, box.faces().highest(box, z)),
    "offset_sharp": lambda: box.offset_sharp(1),
    "imprint": lambda: (box.imprint(g.Part.cuboid(10, 20, 30, at=at(5, 5, 5))), box)[1],
    "split_face": lambda: (
        box.split_face(box.faces().highest(box, z)[0], g.Sketch.rectangle(box, 4, 40).move_by(box, at(0, 0, 15))),
        box,
    )[1],
    "project": lambda: box.project(g.Sketch.rectangle(box, 4, 40).move_by(box, at(0, 0, 40))),
    "holes": lambda: box.hole(g.Location.grid(4, 8, 2, 2), 1, None),
    "counter_bore": lambda: box.counter_bore_hole([at(0, 0, 15)], 1, 2, 1, 10),
    "tapped_hole": lambda: box.tapped_hole([at(0, 0, 15)], "M4", 10, 6),
    "threaded_rod": lambda: g.Part.threaded_rod(g.ThreadSpec.named("M3", left_handed=True), 6, at(0, 0, 3)),
    "mirrored": mirrored_box,
    "spring": lambda: built(
        lambda p: (
            g.Sketch.circle(p, 0.4)
            .place_on(p, g.Plane(g.Path.helix(2, 6, 3).start(), (0, 0, 1), (0, 1, 0)))
            .sweep(p, g.Path.helix(2, 6, 3))
        )
    ),
    "spline": lambda: built(
        lambda p: (
            g.Sketch.rectangle(p, 0.6, 2.4)
            .place_on(p, g.Plane((4, 0, 50), (1, 0, 0), (0, 0, -1)))
            .sweep(p, g.Path.spline([(4, 0, 50), (4.6, 0, 44), (6, 0, 30), (5.5, 0, 20)], [(0, 0, -1), (0, 0, -1)]))
        )
    ),
    "builder": lambda: built(
        lambda p: (
            g.Sketch.circle(p, 0.5)
            .place_on(p, g.Plane((0, 0, 0), (0, 1, 0), (1, 0, 0)))
            .sweep(
                p,
                g.Path.spline_from(
                    g.PathSplineBuilder()
                    .points([(0, 0, 0), (5, 1, 0), (10, -1, 2), (15, 0, 3)])
                    .start(g.EndCondition.derivative((5, 0, 0)))
                    .end(g.EndCondition.ESTIMATED)
                ),
            )
        )
    ),
    "aligned": lambda: box.align(g.Align.Min, None, g.Align.Max),
    "split": lambda: box.split(g.Plane.XY, g.Keep.Above),
    "split_by": lambda: box.split_by(sheet_at(0), g.Keep.Above),
    "scaled": lambda: box.scaled(2),
    "sketch corners": lambda: built(
        lambda p: (
            g.Sketch.circle(p, 10)
            .cut(p, g.Sketch.circle(p, 6))
            .split(p, (0, 0), (1, 0), g.Keep.Above)
            .fillet_corners(p, 1)
            .offset(p, 0.5)
            .extrude(p, 2)
        )
    ),
    "sketch extended offset": lambda: built(
        lambda p: g.Sketch.regular_polygon(p, 5, 5).offset_with(p, 1, g.Corners.Extend).extrude(p, 1)
    ),
    "sketch outline": lambda: built(
        lambda p: g.Sketch.rectangle(p, 10, 6).outline(p, 1, g.OutlineSide.Both, g.Corners.Extend).extrude(p, 1)
    ),
    "remove_hole_across_edge": remove_hole_across_edge,
    "remove_fillet": remove_fillet,
}
ERRORS = {
    "negative box": lambda: g.Part.cuboid(-1, 1, 1),
    "large sketch fillet": lambda: built(lambda p: g.Sketch.rectangle(p, 2, 2).fillet_corners(p, 1.5)),
    "missing id": lambda: box.debug_face_by_record_key(g.VolatileRecordKey.parse("Face(999v1)")),
    "bad id": lambda: box.debug_face_by_record_key(g.VolatileRecordKey.parse("a face")),
    "bad stable id": lambda: box.face_by_id("Face#1"),
    "stable id of a fork": lambda: box.fork().face_by_id(box.faces()[0].stable_id()),
    "stable id of another kind": lambda: box.face_by_id(box.edges()[0].stable_id()),
    "two sides": lambda: g.Sketch.regular_polygon(g.Part.empty(), 1, 2),
    "outer face removed": lambda: box.remove_faces(box.faces().highest(box, z)),
    "three tangents": lambda: g.Path.spline([(0, 0, 0), (1, 1, 0)], [(1, 0, 0), (1, 0, 0), (1, 0, 0)]),
    "curved fillet": lambda: (lambda part: part.fillet(part.edges().of_kind(part, g.CurveKind.Circle), 0.5))(
        built(lambda p: g.Sketch.slot(p, 8, 2).extrude(p, 1))
    ),
    "short point": lambda: g.Axis((0, 0), (1, 0, 0)),
    "short colour": lambda: box.fork().set_colour((1, 0)),
    "huge colour": lambda: box.fork().set_colour((1e100, 0, 0)),
    "negative colour": lambda: box.fork().set_colour((-0.1, 0, 0)),
    "opacity above one": lambda: box.fork().set_colour((1, 0, 0, 1.5)),
    "short sketch point": lambda: g.Sketch.polygon(g.Part.empty(), [(0, 0), (1, 0), (1,)]),
    "sheet from no faces": lambda: g.Sheet.from_faces(box, []),
    "sheet of another part": lambda: box.fork().bodies()[0].into_sheet(box),
    "open faces sewn into a solid": lambda: g.Part.sew_solid(faces_apart(5), 1e-3),
    "open sheet into a solid": lambda: (lambda part: part.sheets()[0].into_solid(part, 1e-3))(
        g.Part.sew(faces_apart(5), 1e-3)
    ),
    "sewing tolerance": lambda: g.Part.sew(faces_apart(2), 0),
    "negative sewing tolerance": lambda: g.Part.sew_solid(faces_apart(2), -1e-3),
    "tolerance that is not a number": lambda: (lambda part: part.sheets()[0].into_solid(part, float("nan")))(
        g.Part.sew(faces_apart(6), 1e-3)
    ),
    "matching tolerance of zero": lambda: box.match_faces(box.fork(), 0),
    "comparison tolerance of zero": lambda: box.compare_entities(box.fork(), g.Location.IDENTITY, 0),
    "automatic alignment with an empty part": lambda: box.compare_entities(g.Part.empty()),
    "tolerance that is a string": lambda: box.match_faces(box.fork(), "1e-3"),
    "tolerance that is a part": lambda: g.Part.sew(faces_apart(2), box),
    "given tolerance of zero": lambda: g.Tolerance.given(0),
    "unlisted thread": lambda: g.ThreadSpec.named("M6x1.25"),
    "thread that is a part": lambda: g.Part.threaded_rod(box, 5),
    "mark outside its face": lambda: (
        lambda part: part.add_mark(
            part.faces().highest(part, z)[0], g.Chain.polyline(part, [(20, 0), (30, 0)]).move_by(part, at(0, 0, 15))
        )
    )(box.fork()),
    "sewing limited to another part's vertex": lambda: g.Part.sew_limited(faces_apart(2), 1e-3, box.vertices(), []),
    "thickened solid": lambda: box.fork().thicken(1),
    "thickened closed sheet": lambda: g.Part.sew(faces_apart(6), 1e-3).thicken(1),
    "pieces of a sheet": lambda: box.pieces(square_face()),
    "entities swept along no direction": lambda: box.extrude_entities(
        box.faces().highest(box, z), [], [], (0, 0, 0), 5
    ),
    "sheets not in one plane": lambda: square_face().fuse_sheets(square_face().placed_at([at(0, 0, 1)])[0]),
    "sheet inside a solid": lambda: box.fork().split_by(square_face(), g.Keep.Both),
    "tool that cuts no solid": lambda: box.fork().split_by(sheet_at(100), g.Keep.Above),
    "mesh of a split body": split_bracket_mesh,
}
DEFAULTS = {
    "plane": lambda: nums(g.Plane().z_dir()) + nums(g.Plane().x_dir()),
    "polar": lambda: [nums(loc.position()) for loc in g.Location.polar(5, 3)],
    "revolve": lambda: built(
        lambda p: g.Sketch.rectangle(p, 1, 1).translate(p, 3, 0).place_on(p, g.Plane.XZ).revolve(p, z)
    ).volume(),
    "helix": lambda: nums(g.Path.helix(2, 6, 3).end()),
    "colour": lambda: nums(colour((1, 0.5, 0))[:3]),
    "colour again": lambda: nums(colour(colour((1, 0.5, 0)))[:3]),
}


def source_values():
    target = box.fork()
    tool = g.Part.cylinder(2, 40)
    origins = [target.revision_id(), tool.revision_id()]
    assert origins[0] != origins[1]
    target.cut(tool)
    return [
        [s.entity().text(), origins.index(s.part()), s.from_entity().text()] for s in target.debug_record().sources()
    ]


def reset_parts():
    global box, plate
    box = g.Part.cuboid(10, 20, 30)
    plate = g.Part.difference(box, [g.Part.cylinder(2, 40)])


def sheet_at(z):
    """A 40 by 40 square sheet in the plane at height `z`."""
    return built(lambda p: g.Sketch.rectangle(p, 40, 40).face(p)).placed_at([at(0, 0, z)])[0]


# How near a measurement must be to its closed form, relative to the larger of it and 1.
CLOSED_FORM = 1e-9


def close(found, expected):
    assert abs(found - expected) <= CLOSED_FORM * max(1.0, abs(expected)), (found, expected)
    return found


def close_point(found, expected):
    for f, e in zip(found, expected, strict=True):
        close(f, e)
    return nums(found)


def translated_sweep_values():
    # The rectangle keeps its area across z all the way up: 2 * 3 * 12.
    prism = built(lambda p: g.Sketch.rectangle(p, 2, 3).sweep_translated(p, g.Path.line((0, 0, 0), (5, 0, 12))))
    # The open sweeps: a tube of 2 pi * 12 along a spline on one line, and a strip of 3 along x
    # moved up 12 along a bowed spline, whose area is its length times the rise.
    straight = g.Path.spline([(0, 0, 0), (0, 0, 4), (0, 0, 8), (0, 0, 12)])
    tube = built(lambda p: g.Sketch.circle(p, 1).sweep_translated_open(p, straight))
    bowed = g.Path.spline([(0, 0, 0), (2, 0, 4), (5, 0, 8), (6, 0, 12)])
    strip = built(lambda p: g.Chain.polyline(p, [(0, 0), (3, 0)]).sweep_translated_open(p, bowed))
    return [
        close(prism.volume(), 72),
        len(prism.faces()),
        [close(tube.area(), 24 * math.pi), tube.num_sheets(), tube.num_solids()],
        [close(strip.area(), 36), strip.num_sheets(), len(strip.faces())],
    ]


def helical_sweep_values():
    # A 2 by 1 section 4 to 6 out from the z axis, three turns of pitch 2 either way: its area
    # times the length its centre turns through, 2 * 5 * 6 pi.
    def section(p):
        return g.Sketch.rectangle(p, 2, 1).translate(p, 5, 0.5).place_on(p, g.Plane.XZ)

    right = built(lambda p: section(p).sweep_helical(p, z, 2, 6))
    left = built(lambda p: section(p).sweep_helical(p, z, -2, 6))
    tapered = built(lambda p: section(p).sweep_helical_tapered(p, z, 2, 6, 5))
    sides = built(lambda p: section(p).sweep_helical_open(p, z, 2, 6))
    flank = built(
        lambda p: g.Chain.polyline(p, [(4, 0), (6, 1)]).place_on(p, g.Plane.XZ).sweep_helical_open(p, z, 2, 6)
    )
    return [
        close(right.volume(), 60 * math.pi),
        close(left.volume(), 60 * math.pi),
        [str(f.kind(right)).split(".")[-1] for f in right.faces()],
        [tapered.volume(), [str(f.kind(tapered)).split(".")[-1] for f in tapered.faces()]],
        [sides.num_sheets(), sides.num_solids(), len(sides.faces())],
        [flank.num_sheets(), flank.area()],
        error(lambda: built(lambda p: section(p).sweep_helical(p, z, 1, 6))),
    ]


def chain_offset_values(part):
    """Each offset of a chain, and its sheets, added to `part`."""
    chain = g.Chain.polyline(part, [(0, 0), (2, 0), (2, 1)])

    def sheet_area(c):
        return sum(s.area(part) for s in c.extrude_open(part, 1).sheets())

    loops = g.Chain.polyline(
        part, [(-0.5, 4), (-0.5, 2), (-2, 2), (-2, 0), (2, 0), (2, 2), (0.5, 2), (0.5, 4)]
    ).offset_both(part, 0.6, g.Corners.Round)
    return [
        [[len(c.curves(part)), sheet_area(c)] for c in chain.offset(part, d, corners).chains()]
        for d, corners in [(0.5, g.Corners.Round), (-0.5, g.Corners.Round), (-0.5, g.Corners.Extend)]
    ] + [
        [len(c.curves(part)) for c in chain.offset_both(part, 0.5, g.Corners.Extend).chains()],
        [len(loops.chains()), [s.area(part) for s in loops.loops()]],
        len(
            g.trim_offsets(
                part,
                [g.SketchCurve.line((0, 0.5), (2, 0.5)), g.SketchCurve.line((1.5, 0), (1.5, 1))],
                [chain],
                0.5,
            )
        ),
    ]


def rounded_taper_values():
    # A 10 square leaning out 5 degrees over 10: its sections grow by d = z tan 5 with round
    # corners, of area 100 + 40 d + pi d^2.
    lean = math.tan(math.radians(5))
    part = built(lambda p: g.Sketch.rectangle(p, 10, 10).extrude_tapered_rounded(p, 10, -5))
    volume = 1000 + 40 * lean * 50 + math.pi * lean * lean * 1000 / 3
    return [close(part.volume(), volume), len(part.faces()), len(part.edges())]


def edge_moments_values(edge, part):
    # A line: its first moment is its length times its middle.
    m = edge.moments(part)
    a, b = edge.ends(part)
    close_point(m.first(), [m.length() * (p + q) / 2 for p, q in zip(a, b, strict=True)])
    return [
        close(m.length(), edge.length(part)),
        nums(m.first()),
        nums(m.squares()),
        nums(m.products()),
        m.converged(),
    ]


def tapered_helix_values():
    # Three turns from 3 to 4 out from the z axis, each ending on the x axis.
    paths = [
        g.Path.helix_tapered(2, 6, 3, 4),
        g.Path.helix_tapered_placed(3, 4, 2, 6, g.Location.IDENTITY),
        g.Path.helix_tapered_about(g.Axis.Z, (1, 0, 0), 3, 4, 2, 6),
    ]
    ends = [close_point(p.start(), (3, 0, 0)) + close_point(p.end(), (4, 0, 6)) for p in paths]
    report = g.measure([g.MeasurementSelection.path(paths[0])])
    kind = report.items()[0].kind()
    assert kind == g.MeasurementShapeKind.Helix, kind
    return [ends, str(kind).split(".")[-1]]


def varying_fillet_values():
    part = g.Part.cuboid(10, 10, 10)
    edge = part.edges()[0]
    start, end = edge.ends(part)
    part.fillet_varying(edge, 1, 3)
    points = [v.point(part) for v in part.vertices()]

    def at(origin, r):
        return sum(abs(math.dist(p, origin) - r) <= CLOSED_FORM * r for p in points)

    # The fillet meets each face its radius back from the edge's vertex at each end.
    counts = [at(start, 1), at(end, 3)]
    assert counts == [2, 2], counts
    return [counts, len(part.faces())]


def law_fillet_values():
    part = g.Part.cuboid(10, 10, 10)
    edge = part.edges()[0]
    start, end = edge.ends(part)
    part.fillet_law(edge, [0, 0, 0, 1, 1, 1], [1, 2, 3])
    points = [v.point(part) for v in part.vertices()]

    def at(origin, r):
        return sum(abs(math.dist(p, origin) - r) <= CLOSED_FORM * r for p in points)

    # The fillet meets each face its radius back from the edge's vertex at each end.
    counts = [at(start, 1), at(end, 3)]
    assert counts == [2, 2], counts
    return [counts, len(part.faces())]


def law_chamfer_values():
    part = g.Part.cuboid(10, 10, 10)
    part.chamfer_law(part.edges()[0], [0, 0, 1, 1], [1, 3])
    # Each slice loses half the square of its setback, which goes from 1 to 3 along 10.
    return [close(part.volume(), 1000 - 10 * 13 / 6), len(part.faces())]


def fillet_between_values():
    part = g.Part.cuboid(2, 3, 4, at=g.Location.translation(10, 0, 0))
    top, side = part.faces().highest(part, z)[0], part.faces().highest(part, g.Axis.X)[0]
    back = g.FilletSide.Back
    round_ = g.Part.fillet_between(part, top, part, side, 0.5, back, back)
    flat = g.Part.fillet_between(part, top, part, side, 0.5, back, back, g.FilletSection.Flat)
    # A quarter of a cylinder of radius 0.5 along the 3 long edge, and the chord across it.
    areas = [close(round_.area(), math.pi / 2 * 0.5 * 3), close(flat.area(), math.sqrt(0.5) * 3)]
    kinds = [str(p.faces()[0].kind(p)).split(".")[-1] for p in (round_, flat)]
    # The quarter mirrored about the chord is about the edge; the longer arc is three quarters.
    mirror = g.Part.fillet_between(part, top, part, side, 0.5, back, back, arc=g.FilletArc.Mirror)
    longer = g.Part.fillet_between(part, top, part, side, 0.5, back, back, arc=g.FilletArc.Complement)
    edge = (11, 0, 2)
    arcs = [
        close(mirror.area(), math.pi / 2 * 0.5 * 3),
        close(math.dist(mirror.faces()[0].closest_point(mirror, edge), edge), 0.5),
        close(longer.area(), 3 * math.pi / 2 * 0.5 * 3),
    ]
    return [areas, kinds, [p.num_sheets() for p in (round_, flat)], arcs]


def offset_chamfer_values():
    part = g.Part.cuboid(10, 10, 10)
    part.chamfer_offsets(part.edges()[0], 1, 1)
    single = close(part.volume(), 1000 - 0.5 * 10)
    part = g.Part.cuboid(10, 10, 10)
    top = part.faces().highest(part, z)[0]
    part.chamfer_offsets(top.edges(part), 2, 1, top)
    # The top 2 of the box become a prismatoid from 8 square up top to 10 square, 9 square between.
    return [single, close(part.volume(), 800 + 2 / 6 * (64 + 100 + 4 * 81))]


def marked_box():
    """A 10 by 20 by 30 box, its top at z = 15 marked from (-2, -3) to (3, 4)."""
    part = g.Part.cuboid(10, 20, 30)
    top = part.faces().highest(part, z)[0]
    made = part.add_mark(top, g.Chain.polyline(part, [(-2, -3), (3, 4)]).move_by(part, at(0, 0, 15)))
    assert len(made) == 1, made
    return part


def mark_ends(part):
    """Each mark's ends, the lower x first, sorted."""
    return sorted(sorted(nums(p) for p in m.ends(part)) for m in part.marks())


def marks_values():
    part = marked_box()
    top = part.faces().highest(part, z)[0]
    mark = part.marks()[0]
    assert repr(mark) == mark.stable_id()
    assert mark == top.marks(part)[0] and mark.face(part) == top, (mark, top)
    ends = [close_point(p, e) for p, e in zip(mark.ends(part), [(-2, -3, 15), (3, 4, 15)], strict=True)]
    middle = close_point(mark.point_at(part, 0.5), (0.5, 0.5, 15))
    # Splitting across x = 0 cuts the mark where it crosses, at y = -0.2.
    split = part.fork()
    split.split(g.Plane.YZ, g.Keep.Both)
    halves = mark_ends(split)
    for (a, b), expected in zip(halves, [((-2, -3, 15), (0, -0.2, 15)), ((0, -0.2, 15), (3, 4, 15))], strict=True):
        close_point(a, expected[0])
        close_point(b, expected[1])
    # A circle marks the face as one closed mark; the face keeps its area.
    ring = g.Part.cuboid(10, 20, 30)
    ring_top = ring.faces().highest(ring, z)[0]
    circle = ring.add_mark_sketch(ring_top, g.Sketch.circle(ring, 2).move_by(ring, at(0, 0, 15)))
    # An offset moves the top off its surface, so its mark is dropped and recorded.
    grown = part.fork()
    grown.offset(1)
    record = grown.debug_record()
    return [
        ends,
        middle,
        [mark.is_closed(part), len(part.faces()), len(part.edges()), part.is_valid()],
        [split.num_solids(), len(split.marks()), len(mark.resolve(split)), split.is_valid()],
        [len(circle), circle[0].is_closed(ring), close(ring.area(), 2 * (200 + 300 + 600))],
        [len(grown.marks()), [s.from_entity().text() for s in record.dropped_marks()], record.dropped_mark_counts()],
    ]


def cosmetic_thread_values():
    part = g.Part.cuboid(20, 10, 10)
    taps = part.tapped_hole([at(-5, 0, 5), at(5, 0, 5)], "M4", None, 6).groups()
    holes = [group.thread() for group in taps]
    rod = g.Part.threaded_rod("M3", 6, at(0, 0, 3))
    (thread,) = rod.threads()

    def facts(t, p):
        a = t.axis(p)
        return [
            t.debug_record_key().text(),
            t.spec(p).designation(),
            str(t.side(p)).split(".")[-1],
            nums(a.origin()) + nums(a.direction()),
            nums(t.band(p)),
            t.length(p),
            [f.debug_record_key().text() for f in t.faces(p)],
        ]

    recorded = [facts(t, part) for t in holes]
    cut = part.model_threads([holes[0]])
    changes = cut.changes()
    chamfered = g.Part.threaded_rod("M3", 6, at(0, 0, 3), g.ThreadEnd.Chamfer)
    plate = g.Part.cuboid(10, 10, 6)
    plate.tapped_hole([at(0, 0, 3)], "M3")
    bolt = g.Part.threaded_rod("M3", 10)
    shaft = g.Part.cylinder(1.5, 6)
    cylinder = shaft.faces().of_kind(shaft, g.SurfaceKind.Cylinder)
    shaft_group = shaft.thread(cylinder, "M3", None, g.ThreadEnd.Chamfer).groups()[0]
    shaft_thread = shaft_group.thread()
    m4 = g.ThreadSpec.named("M4")
    drilled = g.Part.cuboid(10, 10, 6)
    drilled.hole([at(0, 0, 3)], m4.minor_diameter(g.ThreadSide.Internal) / 2, None)
    (hole,) = drilled.features().holes()
    hole_thread = drilled.thread(hole, m4).groups()[0].thread()
    opened = g.Part.cuboid(20, 10, 6)
    tapped = [group.thread() for group in opened.tapped_hole([at(-5, 0, 3), at(5, 0, 3)], "M3").groups()]
    opening = opened.bore_clearance([tapped[0], tapped[0]])
    cleared = opening.changes()
    widened = opened.bore_clearance([tapped[1]], g.ClearanceFit.Medium, 3.6).changes()
    cut_plate = g.Part.cuboid(10, 10, 6)
    made = cut_plate.cut(bolt).threads_made()
    for fit in plate.overlap(bolt).thread_fits():
        assert all(t.stable_id() in repr(fit) for t in fit.threads())
    return [
        recorded,
        [len(group.drill_faces()) for group in taps],
        len(shaft_group.chamfer_faces()),
        [[f.debug_record_key().text() for f in group.clearance_faces()] for group in opening.groups()],
        [[len(group.major_faces()), len(group.minor_faces()), len(group.run_out())] for group in cut.groups()],
        facts(thread, rod),
        [t.debug_record_key().text() for t in changes.removed().threads()],
        [f.debug_record_key().text() for f in cut.groups()[0].flanks()],
        [t.debug_record_key().text() for t in part.threads()],
        len(holes[0].resolve(part)),
        [len(chamfered.threads()), len(chamfered.faces()), len(rod.with_threads_modelled().faces())],
        [repr(shaft_thread) == shaft_thread.stable_id(), len(shaft.threads()), len(shaft.faces())],
        [hole_thread.debug_record_key().text(), [f.debug_record_key().text() for f in hole_thread.faces(drilled)]],
        [
            [t.debug_record_key().text() for t in cleared.dropped_threads()],
            [t.debug_record_key().text() for t in widened.dropped_threads()],
            len(opened.threads()),
            len(opened.faces()),
        ],
        [
            m4.clearance_diameter(),
            m4.clearance_diameter(g.ClearanceFit.Fine),
            m4.clearance_diameter(g.ClearanceFit.ExtraCoarse),
            m4.tap_drill_diameter(),
        ],
        [t.debug_record_key().text() for t in made],
        ["SHAPE_ASPECT(" in g.step_text([rod]), "SHAPE_ASPECT(" in g.step_text([rod], g.ThreadOutput.Modelled)],
        [t.debug_record_key().text() for f in plate.overlap(bolt).thread_fits() for t in f.threads()],
    ]


def possible_thread_values():
    plate = g.Part.cuboid(20, 20, 20)
    plate.hole([at(0, 0, 10)], 2.5, None)
    rod = g.Part.cylinder(4, 20)

    def facts(part):
        return [
            [
                t.diameter(),
                str(t.side()).split(".")[-1],
                t.length(),
                [f.debug_record_key().text() for f in t.faces()],
                [
                    [
                        guess.spec().designation(),
                        str(guess.strength()).split(".")[-1],
                        guess.length(),
                        [[str(r.kind()).split(".")[-1], r.text()] for r in guess.reasons()],
                    ]
                    for guess in t.guesses()
                ],
            ]
            for t in part.possible_threads()
        ]

    found = facts(plate)
    bolt = g.Part.cylinder(3, 30)
    pair = g.Assembly("pair")
    pair.place(plate)
    pair.place(bolt)
    placed = [
        [
            [guess.spec().designation(), str(guess.strength()).split(".")[-1]]
            for t in report.threads
            for guess in t.guesses()
        ]
        for report in pair.possible_threads()
    ]
    (thread,) = plate.possible_threads()
    plate.thread(thread.faces(), thread.guesses()[0].spec())
    source = plate.source()
    return [
        found,
        facts(rod),
        placed,
        len(plate.possible_threads()),
        [source.name(), source.program()],
        [len(f.notes(plate)) for f in plate.faces()],
    ]


def split_change_values():
    part = g.Part.cuboid(12, 8, 4)
    before = part.bodies()[0]
    split = part.split(g.Plane.YZ, g.Keep.Both)
    change = split.changes()
    row = next(row for row in change.continuations() if row.before() == before)
    removed = part.remove_body(split.below()[0]).removed().bodies()[0]
    return [
        len(split.above()),
        len(split.below()),
        len(change.created().faces()),
        len(change.modified().bodies()),
        len(row.after().bodies()),
        len(change.unresolved().bodies()),
        len(removed.resolve(part)),
    ]


VALUES = {
    "split changes": split_change_values,
    "cosmetic threads": cosmetic_thread_values,
    "possible threads": possible_thread_values,
    "owner meshes": owner_mesh_values,
    "sweep_translated": translated_sweep_values,
    "sweep_helical": helical_sweep_values,
    "extrude_tapered_rounded": rounded_taper_values,
    "helix_tapered": tapered_helix_values,
    "fillet_varying": varying_fillet_values,
    "fillet_law": law_fillet_values,
    "chamfer_law": law_chamfer_values,
    "fillet_between": fillet_between_values,
    "chamfer_offsets": offset_chamfer_values,
    "marks": marks_values,
    "diff_totals_values": diff_totals_values,
    "refined_diff_values": refined_diff_values,
    "machined_values": machined_values,
    "featureless_values": featureless_values,
    "feature_coverage_values": feature_coverage_values,
    "inspection": inspection_values,
    "printed identity": printed_values,
    "inspection precision": inspection_precision_values,
    "matrix": lambda: [x for row in g.Location.about(z, 30).matrix() for x in row],
    "ends": lambda: [x for end in box.edges()[0].ends(box) for x in end],
    "edge moments": lambda: edge_moments_values(box.edges()[0], box),
    "normal": lambda: [nums(f.normal(box)) for f in box.faces()],
    "groups": lambda: [[key.text() for key in g_.debug_record_keys()] for g_ in box.faces().group_along(box, z)],
    "colour ends": lambda: nums(colour((0, 0, 0, 0))) + nums(colour((1, 1, 1, 1))),
    "sources": lambda: source_values(),
    "step": lambda: [
        p.volume()
        for p in g.import_step(g.export_step([box, box.placed_at([at(20, 0, 0)])[0]])).assembly.iter_unique_parts()
    ],
    "distance": lambda: (
        lambda d: [d.distance(), [x for p in d.points() for x in p], [h.debug_record_key().text() for h in d.faces()]]
    )(box.distance_to(box.placed_at([at(20, 0, 0)])[0])),
    "face distance": lambda: box.faces()[0].distance_to(box, box.faces()[1]).distance(),
    "sketch face": lambda: (
        lambda part: [
            part.area(),
            part.num_solids(),
            [key.text() for key in part.faces().debug_record_keys()],
            len(part.edges()),
        ]
    )(
        built(
            lambda p: (
                g.Sketch.rectangle(p, 4, 4)
                .cut(p, g.Sketch.circle(p, 1))
                .fuse(p, g.Sketch.circle(p, 1).translate(p, 6, 0))
                .face(p)
            )
        )
    ),
    "open builders": lambda: [
        (
            lambda part: [
                part.area(),
                part.num_solids(),
                part.num_sheets(),
                [key.text() for key in part.faces().debug_record_keys()],
                len(part.edges()),
            ]
        )(part)
        for part in [
            built(lambda p: g.Sketch.rectangle(p, 4, 4).cut(p, g.Sketch.circle(p, 1)).extrude_open(p, 3)),
            built(
                lambda p: g.Sketch.rectangle(p, 2, 4).translate(p, 6, 0).place_on(p, g.Plane.XZ).revolve_open(p, z, 90)
            ),
            built(
                lambda p: (
                    g.Sketch.rectangle(p, 2, 2)
                    .place_on(p, g.Plane.YZ)
                    .sweep_open(p, g.Path.polyline([(0, 0, 0), (10, 0, 0)]))
                )
            ),
            built(lambda p: p.loft_open([g.Sketch.circle(p, 4), g.Sketch.rectangle(p, 6, 6).move_by(p, at(0, 0, 10))])),
        ]
    ],
    "open chains": lambda: [
        (
            lambda part: [
                part.area(),
                part.num_solids(),
                part.num_sheets(),
                [key.text() for key in part.faces().debug_record_keys()],
                len(part.edges()),
            ]
        )(part)
        for part in [
            built(lambda p: g.Chain.polyline(p, [(0, 0), (3, 0), (3, 2)]).extrude_open(p, 5)),
            built(
                lambda p: (
                    g.Chain.from_curves(p, [g.SketchCurve.arc((3, 0), (3, -1), 180)])
                    .place_on(p, g.Plane.XZ)
                    .revolve_open(p, z, 90)
                )
            ),
            built(
                lambda p: (
                    g.Chain.polyline(p, [(0, 0), (1, 0), (1, 1)])
                    .place_on(p, g.Plane.YZ)
                    .sweep_open(p, g.Path.polyline([(0, 0, 0), (10, 0, 0)]))
                )
            ),
            built(
                lambda p: p.loft_open_chains(
                    [
                        g.Chain.polyline(p, [(-2, 0), (2, 0)]),
                        g.Chain.polyline(p, [(1, 0), (-1, 0)]).move_by(p, at(0, 0, 10)),
                    ]
                )
            ),
        ]
    ],
    "chain offsets": lambda: chain_offset_values(g.Part.empty()),
    "closest point": lambda: nums(box.faces()[0].closest_point(box, (100, 100, 100))),
    "axis": lambda: [
        nums(g.Axis((1, 2, 3), (0, 0, 1)).closest_point((5, 6, 7))),
        g.Axis.X.angle_to(g.Axis((0, 0, 0), (1, 1, 0))),
    ],
    "difference": lambda: [k.text() for k in (box.edges() - box.edges().parallel_to(box, z)).debug_record_keys()],
    "overlap": lambda: (lambda c: [c.method(), c.volume(), c.uncertainty(), [r.volume() for r in c.regions()]])(
        box.overlap(box.placed_at([at(5, 0, 0)])[0])
    ),
    "region sources": lambda: [
        [f.face().debug_record_key().text(), *[[h.debug_record_key().text() for h in f.sources(i)] for i in (0, 1)]]
        for f in box.diff(box.placed_at([at(5, 0, 0)])[0], 1.0, 15.0, "mesh").removed()[0].part_with_sources().sources()
    ],
    "step placements": lambda: len(
        list(g.import_step(g.export_step([box, box.placed_at([at(20, 0, 0)])[0]])).assembly.iter_placed_parts())
    ),
    "face shape": lambda: [
        [
            *f.extent_along(plate, z),
            f.angular_range(plate),
            None if f.curvature(plate) is None else str(f.curvature(plate)).split(".")[-1],
        ]
        for f in plate.faces()
    ],
    "coaxial": lambda: (
        [plate.faces().of_kind(plate, g.SurfaceKind.Cylinder)[0].is_coaxial(plate, f) for f in plate.faces()]
        + [
            plate.edges()
            .of_kind(plate, g.CurveKind.Circle)[0]
            .is_coaxial(plate, plate.edges().of_kind(plate, g.CurveKind.Circle)[1])
        ]
    ),
    "sheets": lambda: sheet_values(box, box.bodies()[0].into_sheet(box).sheets()),
    "trimmed sheet": lambda: (
        lambda part: sheet_values(
            part,
            part.sheets()[0].trim(part, g.Sketch.rectangle(part, 4, 40).move_by(part, at(0, 0, 5)), (3, 0, 0)).sheets(),
        )
    )(built(lambda p: g.Sketch.rectangle(p, 10, 20).face(p))),
    "sheet from faces": lambda: (
        lambda part: [
            part.num_solids(),
            [key.text() for key in part.faces().debug_record_keys()],
            [[s.debug_record_key().text(), s.is_closed(part), s.area(part)] for s in part.sheets()],
            [[e.is_boundary(part), e.is_free(part)] for e in part.edges()],
        ]
    )(g.Sheet.from_faces(box, box.faces()[:5])),
    "sewn": sewn_values,
    "thickened": thickened_values,
    "entity comparison": comparison_values,
    "entity comparison of products": product_comparison_values,
    "sheet booleans": lambda: [sheet_boolean(name) for name in ["fuse_sheets", "cut_sheets", "intersect_sheets"]],
    "pieces": lambda: (
        lambda pieces: [
            pieces.part().num_solids(),
            pieces.part().volume(),
            (lambda part: (part.cut(g.Part.cuboid(2, 2, 2)), part.volume())[1])(pieces.part()),
            [[p.body().debug_record_key().text(), p.in_target(), p.in_tool()] for p in pieces.pieces()],
            [[s.a().debug_record_key().text(), s.b().debug_record_key().text()] for s in pieces.shared()],
        ]
    )(box.pieces(g.Part.cuboid(10, 20, 30, at=at(5, 5, 5)))),
    "entities swept": lambda: [
        (
            lambda pieces: [
                pieces.part().num_solids(),
                pieces.part().volume(),
                [[p.body().debug_record_key().text(), p.in_target(), p.in_tool()] for p in pieces.pieces()],
                [[s.a().debug_record_key().text(), s.b().debug_record_key().text()] for s in pieces.shared()],
            ]
        )(box.extrude_entities(box.faces().highest(box, z), [], [], (0, 0, 1), 5)),
        (lambda pieces: [pieces.part().num_wireframes(), len(pieces.part().edges())])(
            box.revolve_entities([], [], box.vertices().highest(box, z)[:1], z, 90)
        ),
        (lambda pieces: [pieces.part().num_sheets(), pieces.part().area()])(
            box.extrude_entities(box.faces().highest(box, z), [], [], (1, 0, 0), 5)
        ),
    ],
    "imprinted": lambda: (
        lambda made: [
            [key.text() for key in made.edges().debug_record_keys()],
            [key.text() for key in made.faces().debug_record_keys()],
            box.num_faces(),
        ]
    )(box.imprint(g.Part.cuboid(10, 20, 30, at=at(5, 5, 5)))),
    "imprinted by a sheet": lambda: (
        lambda part: [[key.text() for key in part.imprint(sheet_at(0)).edges().debug_record_keys()], part.num_faces()]
    )(box.fork()),
    "pieces by a sheet": lambda: (
        lambda pieces: [
            pieces.part().num_solids(),
            pieces.part().volume(),
            [[p.body().debug_record_key().text(), p.in_target(), p.in_tool()] for p in pieces.pieces()],
            [[s.a().debug_record_key().text(), s.b().debug_record_key().text()] for s in pieces.shared()],
            [s.debug_record_key().text() for s in pieces.sheets()],
            pieces.part().area(),
        ]
    )(box.pieces(sheet_at(0))),
    "cookie cut": lambda: [
        (
            lambda part: [
                [
                    s.debug_record_key().text()
                    for s in part.cookie_cut(g.Part.cuboid(10, 20, 30, at=at(5, 5, 5)), op).sheets()
                ],
                part.num_solids(),
                [key.text() for key in part.faces().debug_record_keys()],
                part.area(),
            ]
        )(box.fork())
        for op in [g.Combine.Fuse, g.Combine.Cut, g.Combine.Intersect]
    ],
}

# Slicing a selection is Python's alone; it gives the same class.
faces = box.faces()
assert type(faces[1:3]) is g.FaceList and len(faces[1:3]) == 2
assert faces[::-1][0] == faces[-1] and len(faces[::2]) == 3
assert list(faces) == [faces[i] for i in range(len(faces))]
assert list(reversed(faces)) == list(faces)[::-1]
assert faces.index(faces[2]) == 2 and faces.index(faces[2], -4) == 2 and faces.count(faces[0]) == 1
assert faces[0] in faces and "a face" not in faces and box.edges()[0] not in faces

# A selection filters by a function in Python alone, keeping the shapes it returns a true value
# for; an exception the function raises is raised as it is.
edges = box.edges()
along_x = g.Filter.parallel(g.Axis.X)
assert edges.filter_by(box, lambda e: e.length(box) > 15) == edges.filter_out(box, along_x)
assert edges.filter_out(box, lambda e: e.length(box) > 15) == edges.filter_by(box, along_x)
assert faces.filter_by(box, lambda f: f.area(box) == 200) == faces.parallel_to(box, g.Axis.Z)


class Raised(Exception):
    pass


def raises(_):
    raise Raised


for wrong, raised in [(raises, Raised), (3, TypeError)]:
    try:
        edges.filter_by(box, wrong)
        raise AssertionError(f"filter_by({wrong!r}) did not raise")
    except raised:
        pass

# An argument with a default takes its default only where it is left out, not for `None`.
try:
    g.Plane(None)
    raise AssertionError("Plane(None) did not raise")
except TypeError:
    pass

for name, make in PARTS.items():
    reset_parts()
    try:
        part = make()
        if not isinstance(part, g.Part):
            part = box
    except g.GolfError as e:
        print(json.dumps({"part": name, "raised": [e.kind, e.operation, [k.text() for k in e.debug_record_keys]]}))
    else:
        print(json.dumps({"part": name, **measured(part)}))
for name, make in ERRORS.items():
    reset_parts()
    print(json.dumps({"error": name, "raised": error(make)}))
for name, make in DEFAULTS.items():
    reset_parts()
    print(json.dumps({"default": name, "value": make()}))
for name, make in VALUES.items():
    reset_parts()
    print(json.dumps({"value": name, "is": make()}))
sys.stdout.flush()
