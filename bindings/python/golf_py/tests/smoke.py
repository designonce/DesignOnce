# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Imports golf_py and makes a part with it, so a golf_py that does not load or link fails, and
checks the bindings' own checks of what they are given."""

import copyreg
import math
import pickle

import golf_py
from golf_py.compat import Axis, Box, Helix, Kind, Pos, fillet, mirror, offset


def feature_names_preserve_existing_exports():
    names = [
        "Features",
        "ThinWall",
        "Hole",
        "HoleStep",
        "Thread",
        "Pocket",
        "SharpCorner",
        "FeatureFaces",
        "FeatureDiagnostic",
        "FeatureStage",
    ]
    classes = [getattr(golf_py, name) for name in names]
    assert [cls.__name__ for cls in classes] == names
    assert len(set(classes)) == len(names)
    block = golf_py.Part.cuboid(10, 10, 10)
    top = [golf_py.Location.translation(0, 0, 5)]
    drilled = block.fork()
    drilled.hole(top, 1)
    found = drilled.features()
    assert isinstance(found, golf_py.Features)
    hole = found.holes()[0]
    assert isinstance(hole, golf_py.Hole)
    assert hole.kind() == "Through"
    assert isinstance(hole.steps()[0], golf_py.HoleStep)
    assert hole.steps()[0].kind() == "Cylinder"
    counterbored = block.fork()
    counterbored.counter_bore_hole(top, 1, 2, 1)
    bored = counterbored.features()
    bore, shaft = bored.holes()[0].steps()
    assert bore.kind() == "Counterbore"
    assert abs(bore.start()) < 1e-6
    assert abs(bore.length() - 1) < 1e-6
    assert bore.max_radius() == 2
    assert abs(shaft.start() - 1) < 1e-6
    assert abs(shaft.length() - 9) < 1e-6
    assert shaft.max_radius() == 1
    assert block.features(chord=0.2, angle=20).belongs_to(block)
    try:
        block.features(chord=0)
    except golf_py.InvalidArgumentError:
        pass
    else:
        raise AssertionError("invalid feature chord was accepted")
    assert isinstance(golf_py.Inspection(), golf_py.Inspection)
    assert isinstance(block.diff(block), golf_py.Diff)
    for name in ["Session", "Run", "Rendered", "RenderedView", "Renderer", "Reply", "Output"]:
        assert getattr(golf_py, name).__name__ == name
    for name in ["render", "default_renderer", "set_default_renderer"]:
        assert callable(getattr(golf_py, name))
    assert golf_py.Image.__name__ == "Image"
    for name in ["show", "set_show_handler", "current_run", "RunHandler", "ShowHandler"]:
        assert not hasattr(golf_py, name), name


def session_parts_are_forked_per_call():
    """Each fork of a session's part is edited apart from the others, and the session's part
    stays as it was."""
    block = golf_py.Part.cuboid(10, 10, 10)
    run = golf_py.Run()
    run.show(block, "a")
    # The run keeps two versions of the same box: before its move as "a", after it as "b".
    block.move_by(golf_py.Location.translation(20, 0, 0))
    run.show(block, "b")
    session = golf_py.Session()
    session.commit(run)
    first, second = session.fork_part("a"), session.fork_part("a")
    assert first.part_key() != second.part_key()
    first.set_face_colour(first.faces()[0], (1, 0, 0))
    second.set_face_colour(second.faces()[0], (0, 0, 1))
    both = session.fork_part("a"), session.fork_part("b")
    for fork in both:
        fork.set_colour((0, 1, 0))
    unchanged = session.fork_part("a")
    assert unchanged.colour() is None
    assert unchanged.faces()[0].colour(unchanged) is None
    # Faces selected from a fork stay usable after its edits, and each fork shells on its own.
    painted = session.fork_part("a")
    for face in painted.faces():
        painted.set_face_colour(face, (1, 0, 0))
    for _ in range(2):
        shelled = session.fork_part("a")
        shelled.shell(1, [shelled.faces()[0]])
    try:
        session.fork_part("c")
    except golf_py.NotFoundError as error:
        assert error.operation == "fork_part", error
    else:
        raise AssertionError("a name the session has no part for is refused")
    extras = golf_py.Run()
    extras.show(golf_py.Part.sphere(1), "marker")
    reply = golf_py.Session.extras(session, extras)
    assert [o.name() for o in reply.outputs()] == ["extras.golf-transfer"], reply.json()


def body_handles_follow_their_part():
    block = golf_py.Part.cuboid(4, 4, 4)
    (body,) = block.bodies()
    assert isinstance(body, golf_py.Body)
    assert body.id().startswith("Body(")
    assert body.colour(block) is None
    try:
        body.colour(block.fork())
    except golf_py.WrongPartError as error:
        assert error.entities == [body.id()]
    else:
        raise AssertionError("a fork accepted the original body")
    block.cut(golf_py.Part.cuboid(1, 8, 8))
    bodies = block.bodies()
    assert len(bodies) == 2 and bodies[0].id() != bodies[1].id()
    assert [b.id() for b in bodies] == [b.id() for b in block.bodies()]
    try:
        body.colour(block)
    except golf_py.NotFoundError as error:
        assert error.entities == [body.id()]
    else:
        raise AssertionError("a split part accepted a retired body")


feature_names_preserve_existing_exports()
session_parts_are_forked_per_call()
body_handles_follow_their_part()

box = golf_py.Part.cuboid(10, 20, 30)
assert box.is_valid(), box.validate()
assert len(box.faces()) == 6, len(box.faces())
assert abs(box.volume() - 6000) < 1e-9, box.volume()

# A box matched with itself: each face is the same face of the other, and a part other than the
# first (0) or the second (1) is refused.
matches = box.match_faces(box, 1e-6)
assert [m.change() for m in matches] == [golf_py.FaceChange.Identical] * 6, matches
assert all(m.faces(0) == m.faces(1) and len(m.faces(0)) == 1 for m in matches), matches
try:
    matches[0].faces(2)
except golf_py.InvalidArgumentError as error:
    assert str(error) == "faces: part 2; give 0 for the first part or 1 for the second", error
else:
    raise AssertionError("faces(2) is refused")
print("golf_py loads, makes a valid box and matches its faces")

original = Box(2, 3, 4)
independent = original.fork()
moved = Pos(5, 0, 0) * original
assert moved.inner.bounding_box().min()[0] == 4
assert original.inner.bounding_box().min()[0] == -1
assert (Pos(1, 0, 0) * original).inner.bounding_box().min()[0] == 0
other = Pos(-5, 0, 0) * independent
assert other.inner.bounding_box().min()[0] == -6

alias = original.inner
before = alias.part_key()
faces = alias.faces()
face, untouched = faces[0], faces[1]
assert alias.set_face_colour(face, (1, 0, 0)) is None
assert before != alias.part_key()
assert alias.record().changed() == [face.id()]
assert alias.set_face_colour(face, (0, 0, 1)) is None
assert face.colour(alias) == (0, 0, 1, None)
assert alias.set_face_colour(untouched, (0, 0, 1)) is None
assert alias.set_name("painted") is None
assert original.inner.name() == "painted"
assert independent.inner.part_key() != alias.part_key()


def compound_cubes(centres):
    translate = golf_py.Location.translation
    cubes = golf_py.Part.union([golf_py.Part.cuboid(2, 2, 2, translate(100 * i, 0, 0)) for i in range(4)])
    for i, (x, body) in enumerate(zip(centres, cubes.bodies())):
        body.move_by(cubes, translate(x - 100 * i, 0, 0))
    return cubes


def body_inputs(part):
    return [(part.part_key(), body.id()) for body in part.bodies()]


def check_body_history(part, targets, tools):
    record = part.record()
    for body, expected in zip(part.bodies(), targets, strict=True):
        for rows, inputs in [(record.target_bodies(), expected), (record.tool_bodies(), tools)]:
            assert [(row.part(), row.from_entity()) for row in rows if row.entity() == body.id()] == inputs


shift = golf_py.Location.translation(1, 0, 0)
tool = alias.placed_at([shift])[0]
source_keys = alias.part_key(), tool.part_key()
union, cut, common = (
    golf_py.Part.union([alias, tool]),
    golf_py.Part.difference(alias, [tool]),
    golf_py.Part.intersection(alias, tool),
)
assert (alias.part_key(), tool.part_key()) == source_keys
assert [round(p.volume(), 9) for p in (union, cut, common)] == [36, 12, 12]
assert {s.part() for s in cut.record().sources()} == set(source_keys)
for result in (union, cut, common):
    check_body_history(result, [body_inputs(alias)], body_inputs(tool))

for result in (golf_py.Part.union([alias, alias]), golf_py.Part.intersection(alias, alias)):
    check_body_history(result, [body_inputs(alias)], body_inputs(alias))
empty = golf_py.Part.difference(alias, [alias])
assert empty.bodies() == []
assert empty.record().target_bodies() == []
assert empty.record().tool_bodies() == []

pieces = compound_cubes((20, 30, 21, 40))
stock = golf_py.Part.cuboid(32, 10, 10, golf_py.Location.translation(30, 0, 0))
joined = golf_py.Part.union([pieces, stock])
check_body_history(joined, [body_inputs(pieces)], body_inputs(stock))
for result, count in [(golf_py.Part.difference(stock, [pieces]), 1), (golf_py.Part.intersection(stock, pieces), 3)]:
    check_body_history(result, [body_inputs(stock)] * count, body_inputs(pieces))

operand = golf_py.Assembly("operand")
operand.place(alias)
model = golf_py.export_transfer(operand)
for result, volume in ((union, 36), (cut, 12), (common, 12)):
    change = golf_py.transfer_change(alias, result)
    replay = next(golf_py.import_transfer(golf_py.apply_transfer_change(model, change)).assembly.iter_unique_parts())
    assert round(replay.volume(), 9) == volume
    assert replay.bounding_box().min() == result.bounding_box().min()
    assert replay.bounding_box().max() == result.bounding_box().max()
for part in (alias, tool, union, cut, common):
    assert part.move_by(shift) is None
assert alias.intersect(alias) is None
volume = alias.volume()
assert alias.fuse_all([alias, alias]) is None
assert abs(alias.volume() - volume) < 1e-8
assert abs(golf_py.Part.intersection(alias, alias).volume() - volume) < 1e-8
assert fillet(original.edges()[0], 0.1) is original
print("named edits advance aliases, and independent Booleans preserve their inputs")

# The default mirror plane is XZ. Start with the half on its positive Y side.
half = Pos(0, 5, 0) * Box(10, 10, 10)
alias = half
source = half.inner.part_key()
reflected = half.copy().mirror()
assert half.inner.part_key() == source
assert alias.bounding_box().min.Y == 0
assert reflected.bounding_box().max.Y == 0
assert abs((half + reflected).volume - 2000) < 1e-8
assert mirror(half) is half
assert alias.inner.part_key() != source
assert alias.bounding_box().max.Y == 0

# A positive offset with openings walls the box outside its faces, rounded round its edges, up to
# its open top.
walled = Box(10, 10, 10)
assert offset(walled, 1, openings=walled.faces().sort_by(Axis.Z)[-1]) is walled
assert abs(walled.volume - (500 + 20 * math.pi + 2 / 3 * math.pi)) < 1e-6
# With Kind.INTERSECTION the wall is the box 1 bigger on each side but the open top, less the box.
walled = Box(10, 10, 10)
assert offset(walled, 1, openings=walled.faces().sort_by(Axis.Z)[-1], kind=Kind.INTERSECTION) is walled
assert abs(walled.volume - (12 * 12 * 11 - 1000)) < 1e-6

sheets = golf_py.Sketch.rectangle(4, 3).fuse(golf_py.Sketch.circle(1).translated(5, 0)).face()
assert sheets.num_solids() == 0
assert sheets.num_faces() == 2
assert sheets.validate() == []
assert abs(sheets.area() - (12 + 3.141592653589793)) < 1e-8

sides = golf_py.Sketch.rectangle(2, 2).extrude_open(3)
assert (sides.num_solids(), sides.num_sheets(), sides.num_faces()) == (0, 1, 4)
assert sides.validate() == []
assert abs(sides.area() - 24) < 1e-8

strip = golf_py.Chain.polyline([(0, 0), (3, 0), (3, 2)]).extrude_open(5)
assert (strip.num_solids(), strip.num_sheets(), strip.num_faces()) == (0, 1, 2)
assert strip.validate() == []
assert abs(strip.area() - 25) < 1e-8

part = golf_py.Part.cuboid(2, 2, 2)
warm_face, cold_face = part.faces()[:2]
assert abs(warm_face.area(part) - 4) < 1e-9
assert part.intersect(golf_py.Part.cuboid(1, 1, 1)) is None
assert abs(part.faces()[0].area(part) - 1) < 1e-9
for stale in (warm_face, cold_face):
    try:
        stale.area(part)
    except golf_py.NotFoundError as error:
        assert error.entities == [stale.id()]
    else:
        raise AssertionError("the intersection replaced the face")


part = golf_py.Part.cuboid(2, 2, 2)
saved = golf_py.Assembly("before")
before = part.fork()
saved.place(before)
model = golf_py.export_transfer(saved)
alias = part
part.move_by(golf_py.Location.translation(10, 0, 0))
delta = golf_py.transfer_change(before, part)
updated = golf_py.import_transfer(golf_py.apply_transfer_change(model, delta))
assert next(updated.assembly.iter_unique_parts()).bounding_box().min()[0] == part.bounding_box().min()[0] == 9
try:
    golf_py.transfer_change(alias, part)
except ValueError as error:
    assert "earlier state" in str(error)
else:
    raise AssertionError("a Python alias advanced with the edit")


def record_edit_states():
    import json

    golf_py.record_operations()
    box = golf_py.Part.cuboid(2, 4, 6)
    box.set_name("plate")
    box.move_by(golf_py.Location.translation(3, 0, 0))
    edge = box.edges()[0]
    try:
        box.fillet(edge, 0)
    except golf_py.InvalidArgumentError:
        pass
    else:
        raise AssertionError("the zero radius was accepted")
    ops = json.loads(golf_py.take_operations())
    assert [op["name"] for op in ops] == ["cuboid", "set_name", "move_by", "fillet"]
    assert [(op["inputs"], op["output"]) for op in ops] == [([], 0), ([0], 1), ([1], 2), ([2], None)]
    assert ops[-1]["error"] and ops[-1]["made"] is None
    states = golf_py.recorded_parts()
    assert [p.name() for p in states] == [None, "plate", "plate"]
    states[-1].move_by(golf_py.Location.translation(4, 0, 0))
    assert [p.bounding_box().min()[0] for p in golf_py.recorded_parts()] == [-1, -1, 2]
    box.fillet_cut(edge, 0.1)

    golf_py.record_operations()
    body = box.bodies()[0]
    same = body.move_by(box, golf_py.Location.translation(0, 0, 0))
    assert same == body
    moved = body.move_by(box, golf_py.Location.translation(2, 3, 4))
    assert moved != body
    steps = json.loads(golf_py.take_operations())
    assert [(s["owner"], s["name"], s["inputs"], s["output"]) for s in steps] == [("Body", "move_by", [0], 1)]


def placed_primitives():
    location = golf_py.Location.translation(4, 7, 9) * golf_py.Location.rotation(30, 20, 45)
    for make, sizes in [
        (golf_py.Part.cuboid, (2, 3, 4)),
        (golf_py.Part.cylinder, (2, 7)),
        (golf_py.Part.cone, (3, 1, 6)),
        (golf_py.Part.sphere, (2,)),
        (golf_py.Part.torus, (5, 2)),
    ]:
        placed = make(*sizes, at=location)
        centred = make(*sizes)
        centred.move_by(location)
        assert max(abs(x - y) for x, y in zip(centred.centre(), placed.centre())) < 1e-8
        assert max(abs(x - y) for x, y in zip(centred.bounding_box().min(), placed.bounding_box().min())) < 1e-8
        assert set(placed.faces().ids() + placed.edges().ids() + placed.vertices().ids()) <= set(placed.record().made())


def imported_parts_are_independent():
    source = golf_py.Part.cuboid(2, 2, 2)
    group = golf_py.Assembly("assembly")
    group.place(source)
    read = golf_py.import_transfer(golf_py.export_transfer(group))
    original = next(read.assembly.iter_unique_parts())
    first, second = original.fork(), original.fork()
    for part in (first, second):
        for entity in read.entity_ids((0,)):
            if entity.startswith("Face("):
                assert part.face(entity).id() == entity
        part.move_by(golf_py.Location.translation(5, 0, 0))
    assert list(read.assembly.iter_unique_parts()) == [original]
    assert original.bounding_box().min()[0] == -1


def step_import_limits():
    data = golf_py.export_step([golf_py.Part.cuboid(2, 2, 2)])
    assert golf_py.import_step(data, max_length=1e3, search_limit=1000).warnings() == []
    small = golf_py.import_step(data, max_length=0.5)
    past = "a length of 2 mm is larger than the limit of 0.5 mm"
    named = {f"#{i}: {past}" for i in (25, 41, 63, 94)}
    placed = [p.part.num_faces() for p in small.assembly.iter_placed_parts()]
    result = (placed, small.faces_skipped(), set(small.warnings()))
    assert result == ([0], 6, named), result
    try:
        golf_py.import_step(data, max_length=0.0)
    except golf_py.InvalidArgumentError as error:
        assert str(error) == "import_step: max_length must be positive, not 0", str(error)
    else:
        raise AssertionError("a max_length of 0 was accepted")
    try:
        golf_py.import_step_file("missing-parent/part.step", max_length=0.0)
    except golf_py.InvalidArgumentError as error:
        expected = "import_step_file: max_length must be positive, not 0"
        assert str(error) == expected, str(error)
    else:
        raise AssertionError("a max_length of 0 was accepted by import_step_file")


record_edit_states()
placed_primitives()
imported_parts_are_independent()
step_import_limits()


def offset_circle_loft_survives_transfer():
    sections = [
        golf_py.Sketch.circle(r).moved(golf_py.Location.translation(x, y, z))
        for r, x, y, z in [(10, 0, 0, 0), (8, 1, 2, 10), (12, 3, 1, 22)]
    ]
    loft = golf_py.Part.loft(sections)
    group = golf_py.Assembly("loft")
    group.place(loft)
    restored = golf_py.import_transfer(golf_py.export_transfer(group))
    assert next(restored.assembly.iter_unique_parts()).num_faces() == loft.num_faces() == 3


offset_circle_loft_survives_transfer()


def common_motion_preserves_modelling_results():
    motion = golf_py.Location.translation(9, -5, 11) * golf_py.Location.rotation(19, 37, -23)
    tool_pose = golf_py.Location.translation(2, 1, 0)
    hole_pose = golf_py.Location.translation(0, 0, 4)

    def tool(pose):
        other = golf_py.Part.cuboid(4, 3, 9, at=tool_pose)
        other.move_by(pose)
        return other

    def remove_hole(part, pose):
        part.hole(pose * hole_pose, 0.6)
        wall = next(face for face in part.faces() if face.kind(part) == golf_py.SurfaceKind.Cylinder)
        part.remove_faces(wall)

    def bevel_edge(part, _):
        edge = part.edges()[0]
        part.chamfer_two_distances(edge, 0.25, 0.4, edge.faces(part)[0])

    def draft_wall(part, pose):
        wall = max(part.faces(), key=lambda f: pose.inverse().point(f.centre(part))[0])
        part.draft(wall, golf_py.Plane.XY.offset(-4).moved(pose), 3)

    def edit(action, pose):
        part = golf_py.Part.cuboid(6, 5, 8)
        part.move_by(pose)
        action(part, pose)
        return part

    for name, action in {
        "fuse": lambda p, m: p.fuse(tool(m)),
        "cut": lambda p, m: p.cut(tool(m)),
        "intersect": lambda p, m: p.intersect(tool(m)),
        "fillet": lambda p, _: p.fillet(p.edges()[0], 0.25),
        "fillet_cut": lambda p, _: p.fillet_cut(p.edges()[0], 0.25),
        "chamfer": lambda p, _: p.chamfer(p.edges()[0], 0.25),
        "chamfer_two_distances": bevel_edge,
        "shell": lambda p, _: p.shell(0.3, p.faces()[0]),
        "shell_outward": lambda p, _: p.shell_outward(0.3, p.faces()[0]),
        "offset": lambda p, _: p.offset(0.25),
        "shell_outward_sharp": lambda p, _: p.shell_outward_sharp(0.3, p.faces()[0]),
        "offset_sharp": lambda p, _: p.offset_sharp(0.25),
        "heal": lambda p, _: p.heal(),
        "remove_faces": remove_hole,
        "draft": draft_wall,
        "split": lambda p, m: p.split(golf_py.Plane.YZ.moved(m), golf_py.Keep.Above),
        "mirror_by": lambda p, m: p.mirror_by(golf_py.Plane.YZ.offset(1).moved(m)),
        "hole": lambda p, m: p.hole(m * hole_pose, 0.6, 3),
        "counter_bore_hole": lambda p, m: p.counter_bore_hole(m * hole_pose, 0.4, 0.8, 1, 3),
        "counter_sink_hole": lambda p, m: p.counter_sink_hole(m * hole_pose, 0.4, 0.8, 3),
    }.items():
        expected = edit(action, golf_py.Location.IDENTITY)
        expected.move_by(motion)
        actual = edit(action, motion)
        assert actual.num_faces() == expected.num_faces(), name
        assert abs(actual.volume() - expected.volume()) < 1e-6, name
        assert max(abs(a - b) for a, b in zip(actual.centre(), expected.centre())) < 1e-6, name
        expected_planes = [
            (f.centre(expected), f.normal(expected))
            for f in expected.faces()
            if f.kind(expected) == golf_py.SurfaceKind.Plane
        ]
        for face in actual.faces():
            if face.kind(actual) == golf_py.SurfaceKind.Plane:
                centre, normal = face.centre(actual), face.normal(actual)
                assert any(
                    max(abs(x - y) for x, y in zip(centre + normal, c + n)) < 1e-6 for c, n in expected_planes
                ), name
        for bound in ("min", "max"):
            a = getattr(actual.bounding_box(), bound)()
            b = getattr(expected.bounding_box(), bound)()
            assert max(abs(x - y) for x, y in zip(a, b)) < 1e-6, name


common_motion_preserves_modelling_results()


def boolean_body_frames():
    translation = golf_py.Location.translation
    identity = golf_py.Location.IDENTITY
    cube = golf_py.Part.cuboid(6, 6, 6)
    small = golf_py.Part.cuboid(2, 2, 2)
    for query, tool in [(cube.intersection_at, cube), (cube.intersection_at, small), (cube.difference_at, small)]:
        record = query(identity, tool, identity).record()
        assert [(s.part(), s.from_entity()) for s in record.target_bodies()] == [
            (cube.part_key(), cube.bodies()[0].id())
        ]
        assert [(s.part(), s.from_entity()) for s in record.tool_bodies()] == [(tool.part_key(), tool.bodies()[0].id())]

    a = golf_py.Part.cylinder(1, 3)
    a.move_by(translation(7, 5, 0))
    b = golf_py.Part.cylinder(1, 3)
    b.move_by(translation(8.6, 6.6, 0))

    def keys(part):
        return tuple(
            e.id() for entities in (part.bodies(), part.faces(), part.edges(), part.vertices()) for e in entities
        )

    before = keys(a)
    a.cut(b)
    assert keys(a) == before
    assert not list(a.record().tool_bodies())

    pair = golf_py.Part.cuboid(10, 4, 4)
    pair.split(golf_py.Plane.YZ, golf_py.Keep.Both)
    moved = pair.fork()
    first, sibling = moved.bodies()
    motion = translation(17, 4, 2) * golf_py.Location.rotation(11, 23, -41)
    before_faces = {face.id(): face.centre(moved) + face.normal(moved) for face in moved.faces()}
    revised = first.move_by(moved, motion)
    assert {body.id() for body in moved.bodies()} == {sibling.id(), revised.id()}
    fixed = turned = 0
    for face in moved.faces():
        centre, normal = face.centre(moved), face.normal(moved)
        old = before_faces[face.id()]
        if max(abs(x - y) for x, y in zip(centre + normal, old)) < 1e-7:
            fixed += 1
        else:
            expected = motion.point(old[:3]) + motion.vector(old[3:])
            assert max(abs(x - y) for x, y in zip(centre + normal, expected)) < 1e-7
            turned += 1
    assert fixed == turned == 6
    twice = pair.fork()
    twice.split(golf_py.Plane.YZ.offset(2), golf_py.Keep.Both)
    assert len(twice.bodies()) == 3
    before = pair.part_key(), keys(pair)
    pair.cut(golf_py.Part.cuboid(1, 1, 1, translation(300, 0, 0)))
    assert before == (pair.part_key(), keys(pair))
    bodies = {body.id() for body in pair.bodies()}
    pair.cut(golf_py.Part.cuboid(1, 1, 1, translation(3, 0, 2)))
    assert len(pair.bodies()) == 2 and len(bodies & {body.id() for body in pair.bodies()}) == 1
    assert abs(pair.volume() - 159.5) < 1e-7

    for operation, count, volume in [("fuse", 1, 130), ("cut", 2, 126), ("intersect", 2, 2)]:
        apart = golf_py.Part.union([golf_py.Part.cuboid(4, 4, 4), golf_py.Part.cuboid(4, 4, 4, translation(60, 0, 0))])
        apart.bodies()[1].move_by(apart, translation(-54, 0, 0))
        getattr(apart, operation)(golf_py.Part.cuboid(4, 1, 1, translation(3, 0, 0)))
        assert len(apart.bodies()) == count and abs(apart.volume() - volume) < 1e-6, operation

    overlaps = golf_py.Part.union([cube, golf_py.Part.cuboid(6, 6, 6, translation(20, 0, 0))])
    overlaps.bodies()[1].move_by(overlaps, translation(-19, 0, 0))
    overlaps.intersect(small)
    assert len(overlaps.bodies()) == 2 and abs(overlaps.volume() - 16) < 1e-7


boolean_body_frames()


def large_body_centres():
    large = golf_py.Part.cuboid(2, 2, 2)
    large.move_by(golf_py.Location.translation(4e307, 0, 0))
    assert abs(large.centre()[0] / 4e307 - 1) < 1e-14
    pair = golf_py.Part.union(
        [golf_py.Part.cuboid(2, 2, 2), golf_py.Part.cuboid(1, 1, 1, golf_py.Location.translation(20, 0, 0))]
    )
    pair.bodies()[0].move_by(pair, golf_py.Location.translation(4e307, 0, 0))
    pair.bodies()[1].move_by(pair, golf_py.Location.translation(-2e307, 0, 0))
    assert abs(pair.centre()[0] / 1e307 - 10 / 3) < 1e-14


large_body_centres()


def matching_and_edits_in_mixed_frames():
    t = golf_py.Location.translation
    r = golf_py.Location.rotation
    primitive = golf_py.Part.cuboid(4, 6, 4, t(0, -10, 2))
    baked = golf_py.Sketch.rectangle(4, 6).translated(0, -10).extrude(4)
    for a, b in [(primitive, baked), (baked, primitive)]:
        assert [m.change() for m in a.match_faces(b, 1e-6)] == [golf_py.FaceChange.Identical] * 6
    move = t(40, 4, 3) * r(19, 37, -23)
    origin = golf_py.Part.cuboid(6, 5, 8)
    for edit in ("cut", "shell", "fillet"):
        pair = golf_py.Part.union([origin, golf_py.Part.cuboid(4, 3, 2, t(80, 0, 0))])
        pair.bodies()[1].move_by(pair, move * t(-80, 0, 0))
        fixed_key = pair.bodies()[0].id()
        reference = golf_py.Part.cuboid(4, 3, 2)
        cutter_at = t(1.75, 0.9, 0.4) * r(-11, 27, 9)
        for part, pose in [(pair, move), (reference, golf_py.Location.IDENTITY)]:
            if edit == "cut":
                part.cut(golf_py.Part.cuboid(2, 1.6, 4, pose * cutter_at))
            elif edit == "shell":
                face = min(
                    part.faces(), key=lambda f: sum((x - y) ** 2 for x, y in zip(f.centre(part), pose.point((0, 0, 1))))
                )
                part.shell(0.15, face)
            else:
                edge = min(
                    part.edges(),
                    key=lambda e: sum((x - y) ** 2 for x, y in zip(e.point_at(part, 0.5), pose.point((0, 1.5, 1)))),
                )
                part.fillet(edge, 0.2)
        reference.move_by(move)
        assert pair.bodies()[0].id() == fixed_key
        assert abs(pair.volume() - reference.volume() - origin.volume()) < 1e-6
        expected = (origin, reference)
        volume = sum(q.volume() for q in expected)
        centre = [sum(q.centre()[i] * q.volume() / volume for q in expected) for i in range(3)]
        assert max(abs(x - y) for x, y in zip(pair.centre(), centre)) < 1e-6
        for f in reference.faces():
            near = min(
                pair.faces(), key=lambda g: sum((x - y) ** 2 for x, y in zip(g.centre(pair), f.centre(reference)))
            )
            assert max(abs(x - y) for x, y in zip(near.centre(pair), f.centre(reference))) < 1e-5
            if f.kind(reference) == golf_py.SurfaceKind.Plane:
                assert max(abs(x - y) for x, y in zip(near.normal(pair), f.normal(reference))) < 1e-6
            for bound in ("min", "max"):
                a = getattr(near.bounding_box(pair), bound)()
                b = getattr(f.bounding_box(reference), bound)()
                assert max(abs(x - y) for x, y in zip(a, b)) < 1e-5


matching_and_edits_in_mixed_frames()


def compound_tool_intervals():
    translate = golf_py.Location.translation
    for centres in [(20, 21, 30, 40), (20, 30, 21, 40), (30, 40, 20, 21), (40, 30, 20, 21)]:
        tools = compound_cubes(centres)
        for width, x in [(32, 30), (80, 35)]:
            for op in ("intersect", "cut", "fuse"):
                stock = golf_py.Part.cuboid(width, 10, 10, translate(x, 0, 0))
                target_inputs = body_inputs(stock)
                getattr(stock, op)(tools)
                count = 3 if op == "intersect" else 1
                check_body_history(stock, [target_inputs] * count, body_inputs(tools))
                if op == "fuse":
                    continue
                assert abs(stock.volume() - (28 if op == "intersect" else width * 100 - 28)) < 1e-6
                # The inner boundary of a cut has the same six end planes as the intersection.
                ends = sorted(round(f.centre(stock)[0], 6) for f in stock.faces() if abs(f.normal(stock)[0]) > 0.999)
                expected = [19, 22, 29, 31, 39, 41]
                if op == "cut":
                    expected = [x - width / 2, *expected, x + width / 2]
                assert ends == expected, (centres, width, op, ends)

    for op in ("intersect", "cut", "fuse"):
        target = compound_cubes((20, 30, 21, 40))
        # The offset stock cuts each cube in half. The centred stock contains them all for fuse.
        y = 0 if op == "fuse" else 5
        stock = golf_py.Part.cuboid(32, 10, 10, translate(30, y, 0))
        inputs = body_inputs(target)
        getattr(target, op)(stock)
        expected = [inputs] if op == "fuse" else [[source] for source in inputs]
        check_body_history(target, expected, body_inputs(stock))


compound_tool_intervals()


def sheets_and_the_opened_error():
    # A result that would leave a body open is a failure that also gives the result back.
    assert issubclass(golf_py.OpenedError, golf_py.FailedError)
    assert golf_py.OpenedError.__name__ == "OpenedError"
    box = golf_py.Part.cuboid(2, 2, 2)
    (sheet,) = box.bodies()[0].into_sheet(box)
    assert isinstance(sheet, golf_py.Sheet)
    assert box.sheets() == [sheet] and box.bodies() == [] and box.wireframes() == []
    assert sheet.is_closed(box) and len(sheet.faces(box)) == 6
    moved = sheet.move_by(box, golf_py.Location.translation(0, 0, 5))
    assert moved != sheet and abs(moved.bounding_box(box).min()[2] - 4) < 1e-9
    open_part = golf_py.Sheet.from_faces(box, box.faces()[:5])
    assert not open_part.sheets()[0].is_closed(open_part)
    assert open_part.mesh(0.1, 15).issues() == []
    # The four edges round the missing face are its boundary; no edge of a sheet is free.
    edges = open_part.edges()
    assert sum(e.is_boundary(open_part) for e in edges) == 4
    assert not any(e.is_free(open_part) for e in edges)
    assert not any(e.is_boundary(box) for e in box.edges())


sheets_and_the_opened_error()


def sewing_and_the_opened_result():
    # Faces of a box apart, sewn: all six close into a solid; five give their sheet back.
    box = golf_py.Part.cuboid(2, 2, 2)
    apart = [golf_py.Sheet.from_faces(box, [face]) for face in box.faces()]
    solid = golf_py.Part.sew_solid(apart, 1e-3)
    assert solid.num_solids() == 1 and solid.num_sheets() == 0
    assert abs(solid.volume() - 8) < 1e-9
    try:
        golf_py.Part.sew_solid(apart[:5], 1e-3)
        raise AssertionError("five faces of a box were sewn into a solid")
    except golf_py.OpenedError as e:
        assert e.kind == "Opened" and e.operation == "sew_solid"
        (sheet,) = e.sheets
        assert e.part.sheets() == [sheet] and e.part.num_solids() == 0
        assert len(sheet.faces(e.part)) == 5 and not sheet.is_closed(e.part)
    closed = golf_py.Part.sew(apart, 1e-3)
    body = closed.sheets()[0].into_solid(closed, 1e-3)
    assert closed.bodies() == [body] and closed.sheets() == []
    open_part = golf_py.Part.sew(apart[:5], 1e-3)
    (open_sheet,) = open_part.sheets()
    try:
        open_sheet.into_solid(open_part, 1e-3)
        raise AssertionError("an open sheet was made a solid")
    except golf_py.OpenedError as e:
        assert list(e.entities) == [open_sheet.id()]
        assert [s.id() for s in e.sheets] == [open_sheet.id()]
        assert len(e.sheets[0].faces(e.part)) == 5
    assert open_part.sheets() == [open_sheet]


sewing_and_the_opened_result()


def compat_helix_with_a_cone_angle():
    # The compat cone helix: the radius grows by tan(angle) for each unit of height, and the pitch
    # is measured along the cone, so 6 high at pitch 2 is 6 / (2 cos(angle)) turns.
    for angle, height in [(10, 6), (-8, 6), (10, -6)]:
        path = Helix(2, height, 3, cone_angle=angle).path()
        a = math.radians(angle)
        radius = 3 + height * math.tan(a)
        turned = math.copysign(math.pi * abs(height) / math.cos(a), height)
        expected = (radius * math.cos(turned), radius * math.sin(turned), height)
        assert max(abs(f - e) for f, e in zip(path.end(), expected)) < 1e-9, (angle, path.end())
        assert max(abs(f - e) for f, e in zip(path.start(), (3, 0, 0))) < 1e-9, (angle, path.start())
    assert Helix(2, 6, 3).path().end() == golf_py.Path.helix(2, 6, 3).end()


compat_helix_with_a_cone_angle()

# Python memoises repeated references to one part, including when nested in ordinary data.

part = golf_py.Part.cuboid(2.0, 3.0, 4.0)
part.mesh(0.1, 15.0)
volume = part.volume()
bounds = part.bounding_box().size()
restore, (frame,) = copyreg.dispatch_table[type(part)](part)
assert len(bytes.fromhex(frame[:32].decode("ascii"))) == 16
assert frame[32:36] == bytes.fromhex("28 b5 2f fd")
try:
    restore(b"!" + frame[1:])
except OSError as error:
    assert "Rebuild" in str(error)
else:
    raise AssertionError("a different build accepted the cached part")
try:
    restore(frame[:-1])
except OSError:
    pass
else:
    raise AssertionError("truncated part snapshot was accepted")
restored = pickle.loads(pickle.dumps([part, part], protocol=5))
assert restored[0] is restored[1]
assert restored[0].volume() == volume
assert restored[0].bounding_box().size() == bounds

assembly = golf_py.Assembly("assembly")
assembly.place(part, "base")
loaded_assembly = pickle.loads(pickle.dumps(assembly, protocol=5))
assert loaded_assembly.name == "assembly"
assert loaded_assembly.placements[0].target.volume() == volume


def shared_assembly_definitions():
    bolt = golf_py.Part.cuboid(2, 3, 4)
    module = golf_py.Assembly("wheel")
    axle = module.place(bolt, "axle", golf_py.Location.translation(3, 0, 0), (1, 0, 0))
    frame = golf_py.Assembly("frame")
    frame.place(module, "wheel", golf_py.Location.rotation(0, 0, 90))
    frame.place(module, "wheel", golf_py.Location.translation(0, 5, 0))
    frame.place(golf_py.Assembly("empty"))
    payload = pickle.dumps((frame, module, bolt, axle), protocol=5)
    frame, module, bolt, axle = pickle.loads(payload)
    assert frame.placements[0].target is frame.placements[1].target is module
    assert module.placements[0] is axle
    assert axle.target is bolt
    (only,) = frame.iter_unique_parts()
    assert only is bolt
    first, second = frame.iter_placed_parts()
    assert first.path == (0, 0) and second.path == (1, 0)
    assert first.part is second.part is bolt
    placed, shared = pickle.loads(pickle.dumps((first, bolt)))
    assert placed.part is shared and placed.path == first.path
    assert placed.location.position() == first.location.position()
    assert math.dist(first.location.position(), (0, 3, 0)) < 1e-12
    assert second.location.position() == (3, 5, 0)
    assert axle.colour == (1, 0, 0, None)
    for edit in (lambda: module.place(frame), lambda: setattr(axle, "target", frame)):
        try:
            edit()
        except ValueError as error:
            assert "cycle" in str(error)
        else:
            raise AssertionError("cyclic placement accepted")
    assert module.placements == (axle,) and axle.target is bolt
    other = module.fork()
    frame.placements[1].target = other
    copy = other.placements[0]
    copy.location = golf_py.Location.translation(2, 0, 0)
    assert copy.target is axle.target
    assert axle.location.position() == (3, 0, 0)
    copy.target = bolt.fork()
    assert list(frame.iter_unique_parts()) == [bolt, copy.target]
    frame.reorder(1, 0)
    assert next(frame.iter_placed_parts()).part is copy.target
    assert frame.remove(1).target is module
    assert pickle.loads(payload)[2] is not bolt


shared_assembly_definitions()


def shared_import_paths():
    bolt = golf_py.Part.cuboid(2, 3, 4)
    module = golf_py.Assembly("module")
    module.place(bolt, "bolt", golf_py.Location.translation(1, 0, 0))
    root = golf_py.Assembly("root")
    root.place(module, "first")
    root.place(module, "second", golf_py.Location.translation(0, 5, 0))
    for preserve_ids in (True, False):
        read = golf_py.import_transfer(golf_py.export_transfer(root, preserve_ids=preserve_ids))
        a, b = read.assembly.iter_placed_parts()
        assert a.path == (0, 0) and b.path == (1, 0)
        assert a.part is b.part
        assert read.assembly.placements[0].target is read.assembly.placements[1].target
        assert read.file_ids(a.path) == read.file_ids(b.path)
        assert read.entity_ids(a.path) == read.entity_ids(b.path)
        assert set(a.part.faces().ids()) <= set(read.entity_ids(a.path))
        module_def = read.assembly.placements[0].target
        read.assembly.place(a.part, "loose")
        read.assembly.reorder(2, 0)
        assert read.entity_ids((0,)) == read.entity_ids((1, 0))
        module_def.placements[0].target = a.part.fork()
        try:
            read.entity_ids((1, 0))
        except IndexError:
            pass
        else:
            raise AssertionError("a new part received the imported definition's IDs")
    step = golf_py.import_step(golf_py.export_step(root))
    assert step.is_complete() and step.warnings() == []
    assert step.assembly.placements[0].target is step.assembly.placements[1].target
    assert len(list(step.assembly.iter_unique_parts())) == 1
    assert len(list(step.assembly.iter_placed_parts())) == 2


shared_import_paths()


def assembly_boundaries():
    part = golf_py.Part.cuboid(1, 1, 1)
    root = golf_py.Assembly("leaf")
    root.place(part)
    for _ in range(256):
        parent = golf_py.Assembly("module")
        parent.place(root)
        root = parent
    assert next(root.iter_unique_parts()) is part
    try:
        next(root.iter_placed_parts())
    except ValueError as error:
        assert "nesting limit" in str(error)
    else:
        raise AssertionError("unbounded placement traversal")

    for operation, run in (
        ("import_step_file", lambda: golf_py.import_step_file("missing-parent/part.step")),
        ("export_step_file", lambda: golf_py.export_step_file(part, "missing-parent/part.step")),
    ):
        try:
            run()
        except golf_py.IoError as error:
            assert error.operation == operation
        else:
            raise AssertionError(f"{operation} accepted a missing parent")


assembly_boundaries()


def embedded_modules_have_no_file():
    # golf's build worker treats a loaded module whose spec has a location in the project as
    # project code. These modules come from the extension, not from the working directory.
    import sys

    for name in ("golf_py.compat", "golf_py.display", "golf_py.system"):
        spec = sys.modules[name].__spec__
        assert spec.name == name
        assert not spec.has_location, (name, spec.origin)
        assert spec.origin is None


embedded_modules_have_no_file()
