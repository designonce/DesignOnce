# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import hashlib
import io
import json
import math
import multiprocessing
import os
import pickle
import sys
import tempfile
import unittest
import warnings
import weakref
from contextlib import redirect_stderr
from dataclasses import dataclass
from pathlib import Path
from unittest.mock import patch

import golf_py as g
from golf_live_worker import artifact as model_artifact
from golf_live_worker.artifact import ModelArtifact, file_module_name, read_geometry, save_model


@dataclass
class Stand:
    base: g.Part
    same_base: g.Part
    assembly: g.Assembly
    same_assembly: g.Assembly
    material: dict


@dataclass
class PlateFeatures:
    top: g.Face


@dataclass
class Plate:
    part: g.Part
    features: PlateFeatures


@dataclass
class Carriage:
    assembly: g.Assembly
    features: PlateFeatures
    modules: list[g.Placement]
    plate: g.Placement


class ArtifactTest(unittest.TestCase):
    def test_invalid_binding_headers_are_refused_before_geometry_restore(self):
        for header in ([0], ([0], []), ([0], {1: 0})):
            with self.subTest(header=header), self.assertRaises(pickle.UnpicklingError):
                model_artifact._ModelReader(pickle.dumps(header), None)

    def test_nested_placement_aliases_survive_retargeting_and_saves(self):
        root = g.Assembly()
        module = g.Assembly()
        old = g.Part.cuboid(1, 2, 3)
        ref = weakref.ref(old)
        link = module.place(old, bodies=old.bodies())
        modules = [root.place(module), root.place(module)]
        link.bodies = None
        link.target = g.Part.cuboid(3, 4, 5)
        del old
        self.assertIsNone(ref())
        face = link.target.faces()[0]
        carriage = self._saved_twice(Carriage(root, PlateFeatures(face), modules, link))
        for i, occurrence in enumerate(carriage.modules):
            self.assertIs(occurrence, carriage.assembly.placements[i])
            self.assertIs(occurrence.target.placements[0], carriage.plate)
        self.assertEqual(carriage.features.top.area(carriage.plate.target), face.area(link.target))

    def test_compat_selection_that_split_keeps_its_explicit_part(self):
        from golf_py.compat import Box

        box = Box(4, 4, 4)
        face = max(box.faces(), key=lambda f: f.center().Z)
        box.inner.cut(g.Part.cuboid(1, 8, 8))
        for copy in (pickle.loads(pickle.dumps(face)), self._saved_twice(face)):
            with self.assertRaises(g.AmbiguousError):
                _ = copy.area
            self.assertEqual(len(copy.inner.resolve(copy.part.inner)), 2)

    def test_model_snapshot_and_independent_reads(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "stand"
            part = g.Part.cuboid(2, 3, 4)
            nested = g.Assembly("assembly")
            child = g.Assembly("child")
            child.place(part)
            nested.place(child)
            nested.place(child, location=g.Location.translation(3, 0, 0))
            model = Stand(part, part, nested, nested, {"grade": "6061"})
            forbidden = AssertionError("Model artifacts must not use viewer transfers")
            with (
                patch.object(g, "export_transfer", side_effect=forbidden),
                patch.object(g, "import_transfer", side_effect=forbidden),
            ):
                manifest = save_model(path, model, {"command": "golf build stand.model:build"})
                (payload,) = (path / "payloads").iterdir()
                data = payload.read_bytes()
                self.assertEqual(payload.suffix, ".pickle")
                self.assertEqual(manifest["fingerprint"], hashlib.sha256(data).hexdigest())
                self.assertEqual(manifest["payloads"], {"python": manifest["fingerprint"]})
                plain = pickle.loads(data)
                self.assertIsInstance(plain, Stand)
                self.assertIs(plain.base, plain.same_base)
                self.assertIs(plain.assembly, plain.same_assembly)
                self.assertEqual(plain.material, model.material)
                geometry, fingerprint = read_geometry(path)
                self.assertEqual(fingerprint, manifest["fingerprint"])
                native = manifest["snapshot"]
                frame = data[native["offset"] : native["offset"] + native["length"]]
                stored_parts, stored_assemblies, _ = g._restore_assembly(frame)
                self.assertEqual((len(stored_parts), len(stored_assemblies)), (1, 2))
                self.assertEqual(len(geometry.placements), 1)
                first_use, second_use = geometry.iter_placed_parts()
                self.assertIs(first_use.part, second_use.part)
                self.assertAlmostEqual(first_use.part.volume(), 24)

                self.assertIsNone(part.name())
                snapshot = ModelArtifact(path)
                first = snapshot.load()
                self.assertIs(first.base, first.same_base)
                self.assertIs(first.assembly, first.same_assembly)
                self.assertEqual(first.base.name(), part.name())
                wheel = first.assembly.placements[0].target
                self.assertIs(wheel, first.assembly.placements[1].target)
                self.assertEqual(wheel.name, "child")
                self.assertIs(wheel.placements[0].target, first.base)
                first.base.move_by(g.Location.translation(10, 0, 0))
                self.assertAlmostEqual(wheel.placements[0].target.centre()[0], 10)
                first.material.clear()
                second = snapshot.load()
                self.assertIsNot(first.assembly, second.assembly)
                self.assertAlmostEqual(second.base.centre()[0], 0)
                self.assertEqual(second.material, {"grade": "6061"})
            old_manifest = (path / "manifest.json").read_bytes()
            with self.assertRaises((AttributeError, TypeError, pickle.PicklingError)):
                save_model(path, lambda: None, {})
            self.assertEqual((path / "manifest.json").read_bytes(), old_manifest)
            save_model(path, {"value": 3}, {})
            self.assertEqual(ModelArtifact(path).load(), {"value": 3})
            self.assertIsInstance(snapshot.load(), Stand)

    def test_aliases_of_a_root_have_one_display_placement(self):
        import golf_py as g

        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp) / "model"
            part = g.Part.cuboid(1, 2, 3)
            assembly = g.Assembly("frame")
            for root in (part, assembly):
                save_model(folder, {"model": root, "alias": root}, {})
                display, _ = read_geometry(folder)
                self.assertEqual(len(display.placements), 1)
                loaded = ModelArtifact(folder).load()
                self.assertIs(loaded["model"], loaded["alias"])

    def test_returned_placement_edits_the_saved_assembly(self):
        with tempfile.TemporaryDirectory() as folder:
            part = g.Part.cuboid(2, 3, 4)
            module = g.Assembly("wheel")
            axle = module.place(part)
            frame = g.Assembly("frame")
            frame.place(module)
            frame.place(module)
            detached = frame.place(part, "spare")
            frame.remove(2)
            save_model(folder, (axle, detached, frame, axle, part), {})
            axle, spare, frame, again, part = ModelArtifact(folder).load()
            self.assertIs(axle, again)
            self.assertIs(spare.target, part)
            self.assertEqual(spare.name, "spare")
            axle.location = g.Location.translation(4, 0, 0)
            for mount in frame.placements:
                self.assertIs(mount.target.placements[0], axle)
            self.assertEqual([use.location.position() for use in frame.iter_placed_parts()], [(4, 0, 0)] * 2)

    def test_an_analysis_read_gives_the_saved_versions_and_refuses_changes(self):
        part = g.Part.cuboid(2, 3, 4)
        face = part.faces()[0]
        module = g.Assembly("wheel")
        axle = module.place(part)
        frame = g.Assembly("frame")
        frame.place(module)
        frame.place(module)
        spare = frame.place(part, "spare")
        frame.remove(2)
        with tempfile.TemporaryDirectory() as folder:
            save_model(folder, (axle, spare, frame, face, part), {})
            artifact = ModelArtifact(folder)
            reads = [artifact.load(read_only=True) for _ in range(2)]
            editable = artifact.load()
        for axle_read, spare_read, frame_read, face_read, part_read in reads:
            self.assertEqual(part_read.revision_id(), part.revision_id())
            self.assertEqual(face_read.stable_id(), face.stable_id())
            self.assertEqual(part_read.face_by_id(face.stable_id()), face_read)
            self.assertIs(frame_read.placements[0].target.placements[0], axle_read)
            for change in (
                lambda: setattr(axle_read, "location", g.Location.translation(4, 0, 0)),
                lambda: setattr(spare_read, "name", "other"),
                lambda: frame_read.place(part_read),
                lambda: frame_read.placements[0].target.remove(0),
            ):
                with self.assertRaisesRegex(ValueError, "read-only"):
                    change()
            with self.assertRaisesRegex(g.GolfError, "fork"):
                part_read.cut(g.Part.cuboid(1, 1, 1))
            self.assertEqual(axle_read.location.position(), (0, 0, 0))
            self.assertEqual(spare_read.name, "spare")
            # A temporary edit forks the path to it and the part, and leaves the input as it was.
            copy = frame_read.fork()
            module_copy = copy.placements[0].target.fork()
            copy.placements[0].target = module_copy
            module_copy.placements[0].location = g.Location.translation(4, 0, 0)
            cut = part_read.fork()
            cut.cut(g.Part.cuboid(1, 1, 1))
            module_copy.placements[0].target = cut
            self.assertEqual([use.location.position() for use in copy.iter_placed_parts()], [(4, 0, 0), (0, 0, 0)])
            self.assertEqual([use.location.position() for use in frame_read.iter_placed_parts()], [(0, 0, 0)] * 2)
            self.assertIs(frame_read.placements[1].target.placements[0].target, part_read)
        axle_edit, spare_edit, frame_edit, face_edit, part_edit = editable
        self.assertNotEqual(part_edit.part_stream(), part.part_stream())
        self.assertEqual(part_edit.face_by_id(face.stable_id()), face_edit)
        axle_edit.location = g.Location.translation(4, 0, 0)
        part_edit.cut(g.Part.cuboid(1, 1, 1))
        self.assertEqual(reads[0][4].revision_id(), part.revision_id())

    def test_placement_only_targets_are_retained_without_becoming_display_roots(self):
        with tempfile.TemporaryDirectory() as folder:
            part = g.Part.cuboid(2, 3, 4)
            module = g.Assembly("wheel")
            module.place(part, "axle")
            spare = g.Part.cuboid(1, 2, 3)
            owner = g.Assembly("unreturned")
            owner.place(module, "module", g.Location.translation(4, 0, 0))
            owner.place(spare, "spare", g.Location.translation(12, 0, 0))
            save_model(folder, (owner.remove(0), owner.remove(0), part), {})

            module_use, spare_use, displayed = ModelArtifact(folder).load()
            (axle,) = module_use.target.placements
            self.assertIs(axle.target, displayed)
            self.assertEqual(module_use.location.position(), (4, 0, 0))
            self.assertEqual(spare_use.name, "spare")
            self.assertEqual(spare_use.location.position(), (12, 0, 0))
            self.assertAlmostEqual(spare_use.target.volume(), 6)

            root, _ = read_geometry(folder)
            (shown,) = root.placements
            self.assertEqual(shown.location.position(), (0, 0, 0))
            self.assertAlmostEqual(shown.target.volume(), 24)

    def test_mixed_roots_empty_children_and_whole_part_edits(self):
        with tempfile.TemporaryDirectory() as folder:
            gauge = g.Part.cuboid(1, 1, 1)
            wheel = g.Part.cuboid(2, 2, 2)
            frame = g.Assembly("frame")
            empty = g.Assembly("empty")
            frame.place(wheel, "wheel")
            frame.place(empty, "spare", g.Location.translation(7, 0, 0))
            frame.place(wheel, "wheel", g.Location.translation(12, 0, 0))
            wheel.fuse(g.Part.cuboid(1, 1, 1, g.Location.translation(0, 6, 0)))
            for value in ((wheel, gauge, empty, frame), (frame, empty, gauge, wheel)):
                save_model(folder, value, {})
                root, _ = read_geometry(folder)
                self.assertEqual(len(root.placements), 2)
                saved = next(p.target for p in root.placements if isinstance(p.target, g.Assembly))
                self.assertEqual([p.name for p in saved.placements], ["wheel", "spare", "wheel"])
                spare = saved.placements[1]
                self.assertEqual((spare.target.name, spare.location.position()), ("empty", (7, 0, 0)))
                self.assertEqual(list(spare.target.iter_placed_parts()), [])
                read = g.import_transfer(g.export_transfer(root)).assembly
                self.assertEqual(sorted(p.part.num_solids() for p in read.iter_placed_parts()), [1, 2, 2])
                self.assertEqual(len(list(read.iter_unique_parts())), 2)
            save_model(folder, empty, {})
            self.assertEqual(list(read_geometry(folder)[0].iter_placed_parts()), [])
            self.assertEqual(ModelArtifact(folder).load().name, "empty")

    def test_forked_module_keeps_shared_and_independent_parts_after_load(self):
        with tempfile.TemporaryDirectory() as folder:
            axle = g.Part.cuboid(2, 3, 4)
            module = g.Assembly("module")
            module.place(axle, "axle")
            fork = module.fork()
            spare = axle.fork()
            fork.place(spare, "spare")
            frame = g.Assembly("frame")
            frame.place(module, "module")
            frame.place(fork, "module")
            save_model(folder, {"frame": frame, "axle": axle, "spare": spare}, {})
            snapshot = ModelArtifact(folder)
            model = snapshot.load()
            frame, axle, spare = model["frame"], model["axle"], model["spare"]
            original, forked = (p.target for p in frame.placements)
            self.assertIsNot(original, forked)
            self.assertIs(original.placements[0].target, axle)
            self.assertIs(forked.placements[0].target, axle)
            self.assertIs(forked.placements[1].target, spare)
            self.assertIsNot(axle, spare)
            self.assertEqual(list(frame.iter_unique_parts()), [axle, spare])
            forked.placements[0].location = g.Location.translation(7, 0, 0)
            spare.move_by(g.Location.translation(0, 3, 0))
            uses = list(frame.iter_placed_parts())
            self.assertEqual([p.path for p in uses], [(0, 0), (1, 0), (1, 1)])
            for use, expected in zip(uses, [(0, 0, 0), (7, 0, 0), (0, 3, 0)], strict=True):
                self.assertAlmostEqual(math.dist(use.location.point(use.part.centre()), expected), 0)
            untouched = snapshot.load()["frame"]
            for use in untouched.iter_placed_parts():
                self.assertAlmostEqual(math.dist(use.location.point(use.part.centre()), (0, 0, 0)), 0)

    def test_many_direct_parts_keep_order_and_aliases(self):
        with tempfile.TemporaryDirectory() as temp:
            folder = Path(temp) / "model"
            parts = [g.Part.cuboid(index, 2, 3) for index in range(1, 33)]
            volumes = [part.volume() for part in parts]
            save_model(folder, (parts, parts[::-1]), {})
            snapshot = ModelArtifact(folder)
            forward, reverse = snapshot.load()
            self.assertEqual([part.volume() for part in forward], volumes)
            for left, right in zip(forward, reversed(reverse), strict=True):
                self.assertIs(left, right)
            forward[-1].move_by(g.Location.translation(10, 0, 0))
            self.assertEqual(snapshot.load()[0][-1].centre(), parts[-1].centre())

    def test_geometry_does_not_load_the_project_file_that_defines_the_python_value(self):
        from golf_live_worker.project import Project

        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "pyproject.toml").write_text(
                '[tool.golf]\ndefault = "shapes.py:build"\n[tool.golf.models]\n"shapes.py:build" = "model"\n'
            )
            marker = root / "imported"
            source = "shapes.py"
            (root / source).write_text(
                "from dataclasses import dataclass\n"
                "from pathlib import Path\n"
                "from golf_py import Part\n"
                f"Path({str(marker)!r}).touch()\n"
                "@dataclass\n"
                "class Model:\n"
                "    part: Part\n"
                "def build():\n"
                "    return Model(Part.cuboid(1, 2, 3))\n"
            )
            module_name = file_module_name(source)
            self.addCleanup(sys.modules.pop, module_name, None)
            project = Project(root)
            value = project.file_module(source).build()
            save_model(root / "model", value, {"file_modules": [source]})
            del sys.modules[module_name]
            marker.unlink()

            group, _ = read_geometry(root / "model")
            self.assertAlmostEqual(next(group.iter_unique_parts()).volume(), 6)
            artifact = project.load_model("model")
            self.assertFalse(marker.exists())
            model = artifact.load()
            self.assertTrue(marker.exists())
            self.assertEqual(type(model).__module__, module_name)
            self.assertAlmostEqual(model.part.volume(), 6)

    def test_part_labels_follow_stored_attributes_without_evaluating_properties(self):
        from golf_live_worker.artifact import _geometry_names

        class Holder:
            __slots__ = ("__dict__", "inner", "unused")

            @property
            def computed(self):
                raise AssertionError("computed properties are not stored model inputs")

        first = g.Part.cuboid(2, 3, 4)
        second = g.Part.cuboid(1, 2, 3)
        value = Holder()
        value.base = first
        value.inner = Holder()
        value.inner.post = second
        value.self = value
        self.assertEqual(_geometry_names(value), {id(first): "base", id(second): "inner.post"})

    def test_face_ids_and_counterbore_survive_a_saved_model_round_trip(self):
        block = g.Part.cuboid(10, 10, 10)
        drilled = g.Part.difference(
            block,
            [
                g.Part.cylinder(1, 4, at=g.Location.translation(0, 0, 3)),
                g.Part.cylinder(2, 2, at=g.Location.translation(0, 0, 4)),
            ],
        )
        expected_faces = {face.debug_record_key().text(): face for face in drilled.faces()}
        (hole,) = drilled.features().holes()
        volume = drilled.volume()
        with tempfile.TemporaryDirectory() as temp:
            folder = Path(temp) / "model"
            save_model(folder, drilled, {})
            with patch.object(g, "_decode_assembly", wraps=g._decode_assembly) as decode:
                snapshot = ModelArtifact(folder)
                decode.assert_called_once()
                restored = snapshot.load()
                again = snapshot.load()
                decode.assert_called_once()
        self.assertIsNot(restored, again)
        self.assertAlmostEqual(restored.volume(), volume)
        self.assertAlmostEqual(again.volume(), volume)
        (again_hole,) = again.features().holes()
        self.assertEqual(
            [face.debug_record_key().text() for face in again_hole.faces()],
            [face.debug_record_key().text() for face in hole.faces()],
        )
        self.assertEqual({face.debug_record_key().text() for face in restored.faces()}, set(expected_faces))
        for face_id, face in expected_faces.items():
            (other,) = face.resolve(restored)
            self.assertEqual(other.debug_record_key().text(), face_id)
            self.assertAlmostEqual(face.area(drilled), other.area(restored))
            for original, loaded in zip(face.centre(drilled), other.centre(restored), strict=True):
                self.assertAlmostEqual(original, loaded)
        (restored_hole,) = restored.features().holes()
        self.assertEqual(restored_hole.kind(), hole.kind())
        self.assertEqual(
            [face.debug_record_key().text() for face in restored_hole.faces()],
            [face.debug_record_key().text() for face in hole.faces()],
        )
        self.assertEqual([step.kind() for step in restored_hole.steps()], [step.kind() for step in hole.steps()])

    def test_analysis_handles_stay_with_the_correct_operands_after_two_saves(self):
        a = g.Part.cuboid(2, 2, 2)
        b = g.Part.cuboid(2, 2, 2, at=g.Location.translation(4, 0, 0))
        faces = a.distance_to(b).faces()
        hit = a.mesh(0.1, 15).face(0)
        left, right, pair, triangle = self._saved_twice((a, b, faces, hit))
        self.assertEqual(left.resolve([pair[0], triangle, triangle]), list(dict.fromkeys([pair[0], triangle])))
        self.assertEqual(right.resolve([pair[1]]), [pair[1]])
        with self.assertRaises(g.WrongPartError):
            pair[0].area(right)
        with self.assertRaises(g.WrongPartError):
            triangle.area(a)
        detached = self._saved_twice(hit)
        self.assertEqual(detached.resolve(a), [hit])

    def test_handles_saved_with_their_part_name_its_entities_in_each_load(self):
        block = g.Part.cuboid(4, 4, 4)
        (body,) = block.bodies()
        face = block.faces()[0]
        with tempfile.TemporaryDirectory() as temp:
            folder = Path(temp) / "model"
            save_model(folder, {"body": body, "top": face, "alias": face, "part": block}, {})
            snapshot = ModelArtifact(folder)
            loaded = snapshot.load()
            again = snapshot.load()
        part = loaded["part"]
        self.assertIs(loaded["alias"], loaded["top"])
        self.assertEqual(loaded["top"].area(part), face.area(block))
        part.cut(g.Part.cuboid(1, 8, 8))
        self.assertEqual(loaded["body"].resolve(part), part.bodies())
        self.assertEqual(len(part.bodies()), 2)
        self.assertEqual(again["body"].resolve(again["part"]), again["part"].bodies())
        self.assertEqual(len(again["part"].bodies()), 1)

    def test_a_handle_edits_only_the_load_it_was_saved_with_and_resolves_in_another(self):
        block = g.Part.cuboid(4, 4, 4)
        (body,) = block.bodies()
        with tempfile.TemporaryDirectory() as temp:
            folder = Path(temp) / "model"
            save_model(folder, (body, block), {})
            snapshot = ModelArtifact(folder)
            first_body, first = snapshot.load()
            second_body, second = snapshot.load()
        self.assertNotEqual(first_body, second_body)
        self.assertEqual(first_body, first.bodies()[0])
        with self.assertRaises(g.WrongPartError):
            first_body.move_by(second, g.Location.translation(5, 0, 0))
        self.assertEqual(first_body.resolve(second), second.bodies())
        first_body.move_by(first, g.Location.translation(5, 0, 0))
        self.assertEqual(first.bounding_box().min()[0], 3)
        self.assertEqual(second.bounding_box().min()[0], -2)

    def test_sketches_chains_and_extrusions_returned_before_their_part_load_with_it(self):
        plate = g.Part.empty()
        outline = g.Sketch.rectangle(plate, 40, 20)
        path = g.Chain.polyline(plate, [(0, 0), (10, 0), (10, 10)])
        feature = outline.extrude(plate, 4)
        value = {"outline": outline, "path": path, "feature": feature, "again": outline, "part": plate}
        with tempfile.TemporaryDirectory() as temp:
            folder = Path(temp) / "model"
            save_model(folder, value, {})
            display, _ = read_geometry(folder)
            loaded = ModelArtifact(folder).load()
        self.assertEqual(len(display.placements), 1)
        part = loaded["part"]
        self.assertIs(loaded["again"], loaded["outline"])
        self.assertEqual(part.sketches(), [loaded["outline"]])
        self.assertEqual(part.chains(), [loaded["path"]])
        (made,) = loaded["feature"].regions()
        self.assertEqual(made.body(), part.bodies()[0])
        self.assertEqual(len(loaded["outline"].extrude(part, -4).regions()), 1)
        self.assertEqual(len(loaded["path"].extrude_open(part, 4).sheets()), 1)
        self.assertEqual(len(part.bodies()), 2)

    def test_split_successors_match_merge_predecessors_after_each_save(self):
        plate = g.Part.cuboid(12, 8, 4)
        (top,) = plate.faces().highest(plate, g.Axis.Z)
        strip = g.Sketch.rectangle(plate, 2, 20)
        strip = strip.move_by(plate, g.Location.translation(0, 0, 2))
        split = plate.split_face(top, strip)
        pieces = top.resolve(plate)
        self.assertEqual(len(pieces), 3)
        keys = {face.debug_record_key() for face in pieces}
        stable_ids = {face.stable_id() for face in pieces}

        paired = (plate, top, split)
        with tempfile.TemporaryDirectory() as temp:
            for directory in ("first", "second"):
                folder = Path(temp) / directory
                save_model(folder, paired, {})
                paired = ModelArtifact(folder).load()
                owner, selected, result = paired
                rows = {row.before(): row.after() for row in result.changes().continuations()}
                self.assertEqual(list(rows[selected].faces()), selected.resolve(owner))
                self.assertEqual(len(rows[selected].faces()), 3)

        healed = plate.heal()

        def check(value, bound):
            part, split, changes, prior = value
            (current,) = part.faces().highest(part, g.Axis.Z)
            rows = [
                row
                for row in changes.continuations()
                if isinstance(row.before(), g.Face) and row.before().debug_record_key() in keys
            ]
            predecessors = {row.before(): row.after() for row in rows}
            self.assertEqual(len(predecessors), 3)
            self.assertEqual({face.debug_record_key() for face in predecessors}, keys)
            self.assertEqual({face.stable_id() for face in predecessors}, stable_ids)
            self.assertNotIn(current, predecessors)

            split_row = next(
                row for row in split.changes().continuations() if row.before().stable_id() == top.stable_id()
            )
            outputs = set(split_row.after().faces())
            self.assertEqual(len(outputs), 3)
            self.assertEqual(outputs, predecessors.keys())
            modified = set(split.changes().modified().faces())
            self.assertTrue(outputs.issubset(modified))
            self.assertEqual({face.debug_record_key() for face in outputs}, keys)
            for face in outputs:
                self.assertEqual(face.resolve(part), [current])

            for face, successors in predecessors.items():
                self.assertEqual(face.resolve(part), [current])
                self.assertEqual(successors.faces()[0].resolve(part), [current])
                if bound:
                    self.assertEqual(face.area(part), current.area(part))
            self.assertEqual(prior.resolve(part), [current])
            if bound:
                self.assertEqual(prior, current)

        value = (plate, split, healed, pieces[0])
        check(value, bound=False)
        ordinary = value
        for _ in range(2):
            ordinary = pickle.loads(pickle.dumps(ordinary))
            check(ordinary, bound=False)

        with tempfile.TemporaryDirectory() as temp:
            for directory in ("first", "second"):
                folder = Path(temp) / directory
                save_model(folder, value, {})
                value = ModelArtifact(folder).load()
                check(value, bound=True)

    def test_created_bodies_keep_their_identities_when_a_later_fuse_merges_them(self):
        part = g.Part.empty()
        left = g.Sketch.rectangle(part, 4, 4)
        right = g.Sketch.rectangle(part, 4, 4).translate(part, 8, 0)
        extrusion = left.fuse(part, right).extrude(part, 4)
        created = extrusion.changes().created().bodies()
        self.assertEqual(len(created), 2)
        keys = {body.debug_record_key() for body in created}
        fused = part.fuse(g.Part.cuboid(8, 2, 2, at=g.Location.translation(4, 0, 2)))

        part, extrusion, fused = self._saved_twice((part, extrusion, fused))
        (current,) = part.bodies()
        created = set(extrusion.changes().created().bodies())
        self.assertEqual(len(created), 2)
        self.assertEqual({body.debug_record_key() for body in created}, keys)
        inputs = {row.before() for row in fused.changes().continuations() if isinstance(row.before(), g.Body)}
        self.assertEqual(created, inputs)
        for body in created:
            self.assertEqual(body.resolve(part), [current])

    def test_edit_results_bind_to_the_explicit_part_and_save_detached(self):
        part = g.Part.cuboid(12, 8, 4)
        original = part.bodies()[0]
        split = part.split(g.Plane.YZ, g.Keep.Both)
        removed_body = split.below()[0]
        removed = part.remove_body(removed_body)
        part.set_name("one half")
        loaded, split_out, removed_out, removed_body = self._saved_twice((part, split, removed, removed_body))
        self.assertEqual(split_out.above(), loaded.bodies())
        self.assertIn(loaded.bodies()[0], split_out.changes().modified().bodies())
        self.assertIn(removed_body, set(removed_out.removed().bodies()))
        self.assertEqual(removed_out.removed().bodies()[0].resolve(loaded), [])
        self.assertEqual(len(split_out.changes().created().faces()), 2)
        rows = [row for row in split_out.changes().continuations() if isinstance(row.before(), g.Body)]
        self.assertEqual(len(rows), 1)
        self.assertEqual(len(rows[0].after().bodies()), 2)

        detached = split
        with tempfile.TemporaryDirectory() as temp:
            for name in ("first", "second"):
                folder = Path(temp) / name
                save_model(folder, detached, {})
                artifact = ModelArtifact(folder)
                definitions, _, _ = artifact.geometry.restore()
                self.assertEqual(len(definitions), 0)
                detached = artifact.load()
        self.assertEqual(detached.above()[0].resolve(part), part.bodies())
        self.assertEqual(original.resolve(part), part.bodies())

    def test_a_sketch_does_not_save_its_part(self):
        plate = g.Part.empty()
        outline = g.Sketch.rectangle(plate, 40, 20)
        outline.extrude(plate, 4)
        shown = g.Part.cuboid(1, 2, 3)
        with tempfile.TemporaryDirectory() as temp:
            folder = Path(temp) / "model"
            save_model(folder, {"outline": outline, "shown": shown}, {})
            display, _ = read_geometry(folder)
            artifact = ModelArtifact(folder)
            self.assertEqual(len(artifact.geometry.restore()[0]), 1)
            loaded = artifact.load()
        self.assertEqual([placement.name for placement in display.placements], ["shown"])
        self.assertEqual(loaded["outline"].debug_record_key().text(), outline.debug_record_key().text())
        with self.assertRaises(g.WrongPartError):
            loaded["outline"].extrude(loaded["shown"], 1)

    def test_a_reducer_runs_once_and_its_part_is_the_part_shown(self):
        class Grows:
            calls = 0

            def __reduce__(self):
                Grows.calls += 1
                return tuple, ([g.Part.cuboid(Grows.calls, 1, 1)],)

        with tempfile.TemporaryDirectory() as temp:
            folder = Path(temp) / "model"
            save_model(folder, Grows(), {})
            display, _ = read_geometry(folder)
            artifact = ModelArtifact(folder)
            definitions, _, _ = artifact.geometry.restore()
            (loaded,) = artifact.load()
        self.assertEqual(Grows.calls, 1)
        self.assertEqual(len(display.placements), 1)
        self.assertEqual([part.bounding_box().max()[0] for part in definitions], [0.5])
        self.assertEqual(loaded.bounding_box().max()[0], 0.5)

    def test_a_handle_saved_twice_carries_no_geometry(self):
        def make():
            return g.Part.cuboid(2, 3, 4).bodies()[0]

        body = make()
        with tempfile.TemporaryDirectory() as temp:
            for name in ("first", "second"):
                folder = Path(temp) / name
                save_model(folder, body, {})
                display, _ = read_geometry(folder)
                artifact = ModelArtifact(folder)
                definitions, _, _ = artifact.geometry.restore()
                body = artifact.load()
                self.assertEqual(len(display.placements), 0)
                self.assertEqual(len(definitions), 0)

    def test_detached_features_rejoin_only_an_explicit_matching_definition(self):
        part = g.Part.cuboid(2, 3, 4)
        face = part.faces()[0]
        features = self._saved_twice(PlateFeatures(face))
        with self.assertRaises(g.WrongPartError):
            features.top.area(part)
        module = g.Assembly()
        link = module.place(part)
        root = g.Assembly()
        root.place(module)
        root.place(module)
        for target in (root, link):
            restored, owner = self._saved_twice((features, target))
            if isinstance(owner, g.Assembly):
                a, b = owner.placements
                self.assertIs(a.target, b.target)
                owner = a.target.placements[0]
            self.assertEqual(restored.top.area(owner.target), face.area(part))
            with self.assertRaises(g.WrongPartError):
                restored.top.area(part)
        fork = self._saved_twice(Plate(part.fork(), features))
        with self.assertRaises(g.WrongPartError):
            fork.features.top.area(fork.part)
        self.assertEqual(fork.features.top.resolve(fork.part), [fork.part.faces()[0]])

    def test_a_saved_counterbore_can_be_threaded_after_two_loads(self):
        plate = g.Part.cuboid(20, 20, 10)
        plate.counter_bore_hole(g.Location.translation(0, 0, 5), 2.5, 5, 3)
        found = plate.features(occlusion=False)
        (hole,) = found.holes()
        ids = [face.stable_id() for step in hole.steps() for face in step.faces()]
        plate, found, hole = self._saved_twice((plate, found, hole))
        for row in (hole, found.holes()[0]):
            self.assertEqual([f.stable_id() for step in row.steps() for f in step.faces()], ids)
        self.assertIsNotNone(plate.thread(hole, "M6").groups()[0].thread())

    def test_recognition_report_binds_to_shared_definitions_and_preserves_capture_revision(self):
        part = g.Part.cuboid(10, 10, 10)
        part.set_name("component")
        part.counter_bore_hole(g.Location.translation(0, 0, 5), 1, 2, 1)
        twin = part.fork()
        empty = g.Part.cuboid(10, 10, 10)
        empty.set_name("component")
        assembly = g.Assembly()
        assembly.place(part, "first")
        assembly.place(part, "second", g.Location.translation(15, 0, 0))
        assembly.place(twin, "twin")
        assembly.place(empty, "blank")
        report = g.FeatureReport()
        found = part.features(chord=0.2, angle=20, occlusion=False)
        (hole,) = found.holes()
        (step, _) = hole.steps()
        depth = hole.depth()
        report.add(found)
        report.add(twin.features(chord=0.3, occlusion=False))
        report.add(empty.features())
        with self.assertRaises(g.InvalidArgumentError):
            report.add(part.features(occlusion=False))

        with tempfile.TemporaryDirectory() as temp:
            for i in range(4):
                folder = Path(temp) / str(i)
                save_model(folder, (report, step, assembly), {})
                artifact = ModelArtifact(folder)
                self.assertEqual(len(artifact.geometry.restore()[0]), 3)
                report, step, assembly = artifact.load()
                part, twin, empty = assembly.iter_unique_parts()
                first, second, _, _ = assembly.iter_placed_parts()
                self.assertIs(first.part, second.part)
                self.assertIs(first.part, part)
                assembly.placements[1].location = g.Location.translation(20 + i, 0, 0)
                if i < 2:
                    with warnings.catch_warnings(record=True) as caught:
                        warnings.simplefilter("always")
                        found = report.for_part(part)
                        self.assertTrue(found.is_current(part))
                    self.assertEqual(caught, [])
                else:
                    with self.assertWarns(g.StaleFeatureWarning):
                        found = report.for_part(part)
                    self.assertFalse(found.is_current(part))
                (hole,) = found.holes()
                self.assertEqual(hole.depth(), depth)
                self.assertEqual([s.kind() for s in hole.steps()], ["Counterbore", "Cylinder"])
                self.assertEqual(hole.is_current(part), i < 2)
                self.assertEqual(step.is_current(part), i < 2)
                for face in step.faces():
                    self.assertIsInstance(face, g.Face)
                    self.assertGreater(face.area(part), 0)
                self.assertAlmostEqual(found.chord(), 0.2)
                self.assertAlmostEqual(found.angle(), 20)
                self.assertEqual(found.occlusion_status(), g.FeatureStatus.Disabled)
                with self.assertRaises(g.FeatureUnavailableError):
                    found.occluded()
                self.assertAlmostEqual(report.for_part(twin).chord(), 0.3)
                featureless = report.for_part(empty)
                self.assertEqual(featureless.occlusion_status(), g.FeatureStatus.Complete)
                self.assertEqual(featureless.holes(), [])
                self.assertEqual(featureless.occluded(), [])
                _, _, other_assembly = artifact.load()
                independent = next(other_assembly.iter_unique_parts())
                with self.assertRaises(g.NotFoundError):
                    report.for_part(independent)
                with self.assertRaises(g.WrongPartError):
                    report.resolve(independent)
                with self.assertRaises(g.NotFoundError):
                    report.for_part(part.fork())
                if i == 1:
                    part.set_name("edited component")

    def test_recognition_report_saved_alone_owns_no_definitions(self):
        part = g.Part.cuboid(10, 10, 10)
        part.hole(g.Location.translation(0, 0, 5), 1)
        reference = weakref.ref(part)
        report = g.FeatureReport()
        found = part.features(occlusion=False)
        (hole,) = found.holes()
        report.add(found)
        fork = part.fork()
        fork.set_colour((1, 0, 0))
        del part, found
        self.assertIsNone(reference())
        with tempfile.TemporaryDirectory() as temp:
            for i in range(4):
                folder = Path(temp) / str(i)
                with_fork = i >= 2
                value = (report, hole, fork) if with_fork else (report, hole)
                save_model(folder, value, {})
                artifact = ModelArtifact(folder)
                self.assertEqual(len(artifact.geometry.restore()[0]), int(with_fork))
                if with_fork:
                    report, hole, fork = artifact.load()
                    with self.assertRaises(g.NotFoundError):
                        report.for_part(fork)
                    with self.assertRaises(g.WrongPartError):
                        report.resolve(fork)
                    self.assertFalse(hole.is_current(fork))
                    for face in hole.faces():
                        with self.assertRaises(g.WrongPartError):
                            face.area(fork)
                        self.assertTrue(face.resolve(fork))
                else:
                    report, hole = artifact.load()

    def test_fillet_and_chamfer_saved_alone_own_no_definitions_and_rebind_with_part(self):
        part = g.Part.cuboid(20, 20, 20)
        top = [e for e in part.edges() if abs(e.point_at(part, 0.5)[2] - 10) < 1e-6]
        part.fillet(top[0], 1.5)
        opposite = top[2].resolve(part)[0]
        part.chamfer(opposite, 1.0)
        found = part.features(occlusion=False)
        (fillet,) = found.fillets()
        (chamfer,) = found.chamfers()
        blends = found.blends()
        self.assertEqual(len(blends), 2)
        blend = next(b for b in blends if b.fillets())
        report = g.FeatureReport()
        report.add(found)
        with tempfile.TemporaryDirectory() as temp:
            alone = Path(temp) / "alone"
            save_model(alone, (report, fillet, chamfer, blend), {})
            self.assertEqual(len(ModelArtifact(alone).geometry.restore()[0]), 0)
            together = Path(temp) / "together"
            save_model(together, (report, fillet, chamfer, blend, part), {})
            artifact = ModelArtifact(together)
            self.assertEqual(len(artifact.geometry.restore()[0]), 1)
            report, fillet, chamfer, blend, part = artifact.load()
            self.assertTrue(report.for_part(part).is_current(part))
            self.assertTrue(fillet.is_current(part))
            self.assertTrue(chamfer.is_current(part))
            self.assertTrue(blend.is_current(part))
            self.assertTrue(fillet.faces()[0].resolve(part))
            self.assertTrue(chamfer.faces()[0].resolve(part))
            self.assertTrue(blend.faces()[0].resolve(part))
            self.assertEqual([f.faces() for f in blend.fillets()], [fillet.faces()])
            self.assertEqual(blend.chamfers(), [])
            self.assertEqual(blend.others(), [])
            part.set_name("edited")
            self.assertFalse(blend.is_current(part))

    def test_extracted_recognition_result_keeps_historical_wall_after_split_and_removal(self):
        part = g.Part.cuboid(10, 10, 1)
        found, part = self._saved_twice((part.features(occlusion=False), part))
        (wall,) = found.thin_walls()
        self.assertTrue(found.is_current(part))
        self.assertTrue(wall.is_current(part))
        part.cut(g.Part.cuboid(1, 20, 20))
        found, part = self._saved_twice((found, part))
        (wall,) = found.thin_walls()
        self.assertFalse(found.is_current(part))
        self.assertFalse(wall.is_current(part))
        self.assertAlmostEqual(wall.thickness(), 1)
        for face in wall.faces():
            with self.assertRaises(g.AmbiguousError):
                face.area(part)
            pieces = face.resolve(part)
            self.assertEqual(len(pieces), 2)
            self.assertAlmostEqual(sum(piece.area(part) for piece in pieces), 90)
        for body in part.bodies():
            part.remove_body(body)
        found, part = self._saved_twice((found, part))
        (wall,) = found.thin_walls()
        self.assertEqual(wall.thickness(), 1)
        self.assertTrue(all(face.resolve(part) == [] for face in wall.faces()))
        fresh = part.features(occlusion=False)
        self.assertTrue(fresh.is_current(part))
        self.assertEqual(fresh.thin_walls(), [])

    def test_recognition_skips_keep_handle_and_key_after_two_saves(self):
        bore = g.Part.cuboid(10, 10, 10)
        bore.counter_bore_hole(g.Location.translation(0, 0, 5), 1, 2, 1)
        covers = [g.Part.cuboid(10, 10, 1, g.Location.translation(5, 0, z)) for z in (-10, 10)]
        part = g.Part.union([bore, *covers])
        with self.assertWarns(g.IncompleteFeatureWarning):
            features = part.features(occlusion=False)
        skipped = features.recognition_skipped()
        self.assertEqual(len(skipped), 2)
        loaded, report, rows = self._saved_twice((part, features, skipped))
        for source in (report.recognition_skipped(), rows):
            self.assertEqual(len(source), 2)
            for row in source:
                self.assertEqual(row.entity().debug_record_key(), row.debug_record_key())
                self.assertGreater(row.entity().area(loaded), 0)
        detached = pickle.loads(pickle.dumps(pickle.loads(pickle.dumps(skipped))))
        for row in detached:
            self.assertEqual(len(row.entity().resolve(part)), 1)

    def test_recognition_artifact_keeps_occluded_faces_and_failed_check_diagnostics(self):
        part = g.Part.cuboid(6, 6, 6)
        part.cut(g.Part.cuboid(2, 2, 2))
        # A sphere has no planar or cylindrical approach directions.
        sphere = g.Part.sphere(2)
        with self.assertWarns(g.IncompleteFeatureWarning):
            failed = sphere.features(chord=0.2, angle=20)
        self.assertEqual(failed.status(), g.FeatureStatus.Partial)
        self.assertEqual(failed.occlusion_status(), g.FeatureStatus.Failed)
        diagnostics = failed.skipped()
        self.assertTrue(diagnostics)
        (failure,) = failed.stage_failures()
        self.assertEqual(failure.stage(), g.FeatureStage.Approaches)
        self.assertIn("approach directions", failure.message())
        report = g.FeatureReport()
        report.add(part.features())
        report.add(failed)
        report, part, sphere = self._saved_twice((report, part, sphere))
        failed = report.for_part(sphere)
        self.assertTrue(failed.is_current(sphere))
        self.assertEqual(failed.status(), g.FeatureStatus.Partial)
        self.assertEqual(failed.occlusion_status(), g.FeatureStatus.Failed)
        self.assertEqual(failed.skipped(), diagnostics)
        (restored_failure,) = failed.stage_failures()
        self.assertEqual(restored_failure.stage(), failure.stage())
        self.assertEqual(restored_failure.message(), failure.message())
        with self.assertRaises(g.FeatureUnavailableError):
            failed.occluded()

        found = report.for_part(part)
        self.assertEqual(found.occlusion_status(), g.FeatureStatus.Complete)
        (cavity,) = found.occluded()
        self.assertTrue(cavity.is_current(part))
        for face in cavity.faces():
            self.assertIsInstance(face, g.Face)
            self.assertAlmostEqual(face.area(part), 4)
        self.assertEqual(len(cavity.faces()), 6)

    def test_drilled_walls_and_rims_bind_only_with_the_saved_part(self):
        plate = g.Part.cuboid(20, 20, 20)
        edit = plate.hole([g.Location.translation(x, 0, 10) for x in (0, 30)], 2.5, 10, tip_angle=118)
        loaded, result = self._saved_twice((plate, edit))
        (wall,) = result.bore_faces(0)
        self.assertEqual(wall.resolve(loaded), edit.bore_faces(0)[0].resolve(loaded))
        self.assertIn(result.entry_rim(0), wall.edges(loaded))
        self.assertIsNone(result.entry_rim(1))
        self.assertEqual(len(result.bore_faces(1)), 0)
        with tempfile.TemporaryDirectory() as temp:
            folder = Path(temp)
            save_model(folder, edit, {})
            artifact = ModelArtifact(folder)
            definitions, _, _ = artifact.geometry.restore()
            self.assertEqual(len(definitions), 0)
            self.assertEqual(artifact.load().entry_rim(0).resolve(plate), [edit.entry_rim(0)])

    def test_thread_edit_survives_two_saves_without_owning_geometry(self):
        plate = g.Part.cuboid(30, 20, 10)
        edit = plate.tapped_hole([g.Location.translation(x, 0, 5) for x in (7, -7)], "M6")
        loaded, result = self._saved_twice((plate, edit))
        self.assertEqual(len(result.groups()), 2)
        for before, after in zip(edit.groups(), result.groups(), strict=True):
            self.assertEqual(after.thread().resolve(loaded), before.thread().resolve(loaded))
            self.assertEqual(list(after.drill_faces()), loaded.resolve(list(before.drill_faces())))
            self.assertEqual(len(after.drill_faces()), 1)
        with tempfile.TemporaryDirectory() as temp:
            folder = Path(temp)
            save_model(folder, edit, {})
            artifact = ModelArtifact(folder)
            definitions, _, _ = artifact.geometry.restore()
            self.assertEqual(len(definitions), 0)
            self.assertEqual(artifact.load().groups()[0].thread().resolve(plate), [edit.groups()[0].thread()])

    def test_detached_split_handle_rejoins_its_last_load_only(self):
        original = g.Part.cuboid(4, 4, 4)
        (body,) = original.bodies()
        original.cut(g.Part.cuboid(1, 8, 8))
        body, loaded = self._saved_twice((body, original))
        detached = self._saved_twice(pickle.loads(pickle.dumps(body)))
        with self.assertRaises(g.WrongPartError):
            detached.colour(loaded)
        handle, old, current = self._saved_twice((detached, original, loaded))
        with self.assertRaises(g.WrongPartError):
            handle.colour(old)
        with self.assertRaises(g.AmbiguousError):
            handle.colour(current)
        self.assertEqual(len(handle.resolve(current)), 2)

    def test_feature_dataclass_survives_edits_and_repeated_saves(self):
        part = g.Part.empty()
        (blank,) = g.Sketch.rectangle(part, 4, 4).extrude(part, 4).regions()
        plate = self._saved_twice(Plate(part, PlateFeatures(blank.end_faces()[0])))
        self.assertAlmostEqual(plate.features.top.area(plate.part), 16)
        plate.part.cut(g.Part.cuboid(1, 8, 16))
        plate = self._saved_twice(plate)
        pieces = plate.features.top.resolve(plate.part)
        self.assertEqual(len(pieces), 2)
        self.assertAlmostEqual(sum(face.area(plate.part) for face in pieces), 12)
        for body in plate.part.bodies():
            plate.part.remove_body(body)
        plate = self._saved_twice(plate)
        self.assertEqual(plate.features.top.resolve(plate.part), [])

    def test_occurrence_references_survive_worker_saves_without_owning_geometry(self):
        part = g.Part.cuboid(2, 3, 4)
        joint = g.Assembly("joint")
        joint.place(part, bodies=part.bodies())
        frame = g.Assembly("frame")
        frame.place(joint, "same")
        frame.place(joint, "same", g.Location.translation(10, 0, 0))
        near, far = (use.occurrence_ref for use in frame.iter_placed_parts())
        self.assertNotEqual(near, far)
        self.assertEqual(near.path[-1], far.path[-1])
        self.assertEqual(self._saved_twice(far), far)
        loaded, saved = self._saved_twice((frame, far))
        self.assertEqual(saved, far)
        self.assertEqual(loaded.resolve_occurrence(far).location.position(), (10, 0, 0))
        self.assertIs(loaded.resolve_occurrence(near).part, loaded.resolve_occurrence(far).part)
        self.assertIsNot(loaded.resolve_occurrence(near).part, part)
        loaded.reorder(1, 0)
        self.assertEqual(loaded.resolve_occurrence(far).path, (0, 0))
        self.assertEqual(frame.resolve_occurrence(far).path, (1, 0))

    def test_retargeted_selectors_and_feature_handles_do_not_keep_the_source(self):
        part = g.Part.cuboid(4, 4, 4)
        reference = weakref.ref(part)
        assembly = g.Assembly()
        link = assembly.place(part, bodies=part.bodies())
        assembly.place(part)
        link.target = part.fork()
        assembly.remove(1)
        del part
        self.assertIsNone(reference())
        assembly = self._saved_twice(assembly)
        (placed,) = assembly.iter_placed_parts()
        self.assertEqual(placed.bodies, placed.part.bodies())

    def test_only_the_returned_fork_is_saved_with_an_inherited_selection(self):
        source = g.Part.cuboid(4, 4, 4)
        face = source.faces()[0]
        assembly = g.Assembly("frame")
        fork = source.fork()
        fork.move_by(g.Location.translation(1, 0, 0))
        reference = weakref.ref(source)
        assembly.place(fork)
        assembly.place(fork)
        own = fork.faces()[0]
        area = own.area(fork)
        del source
        self.assertIsNone(reference())
        with tempfile.TemporaryDirectory() as temp:
            for name in ("first", "second"):
                folder = Path(temp) / name
                save_model(folder, (face, own, assembly), {})
                artifact = ModelArtifact(folder)
                self.assertEqual(len(artifact.geometry.restore()[0]), 1)
                face, own, assembly = artifact.load()
                (fork,) = assembly.iter_unique_parts()
                self.assertEqual(face.resolve(fork), [own])
                self.assertEqual(own.area(fork), area)
                with self.assertRaises(g.WrongPartError):
                    face.area(fork)

    def test_a_placement_chooses_bodies_of_its_target_after_two_saves(self):
        part = g.Part.cuboid(4, 4, 4)
        assembly = g.Assembly("assembly")
        placement = assembly.place(part, bodies=part.bodies())
        for value in ({"assembly": assembly, "placement": placement}, placement):
            with self.subTest(attached=isinstance(value, dict)), tempfile.TemporaryDirectory() as temp:
                for name in ("first", "second"):
                    folder = Path(temp) / name
                    save_model(folder, value, {})
                    value = ModelArtifact(folder).load()
                    loaded = value["placement"] if isinstance(value, dict) else value
                    if isinstance(value, dict):
                        self.assertIs(loaded, value["assembly"].placements[0])
                    self.assertEqual(loaded.bodies[0].resolve(loaded.target), loaded.target.bodies())
                    self.assertEqual(loaded.bodies[0].colour(loaded.target), None)

    @staticmethod
    def _current_faces(faces, part):
        # Comparisons keep the original issuing history, even through a later merge.
        return {current for face in faces for current in face.resolve(part)}

    def test_matches_only_bind_to_definitions_returned_with_them(self):
        before = g.Part.cuboid(8, 4, 2)
        after = g.Part.cuboid(8, 4, 2)
        after.cut(g.Part.cuboid(2, 6, 6))
        matches = before.compare_entities(after, transform=g.Location.IDENTITY)
        (top,) = before.faces().highest(before, g.Axis.Z)
        fork = after.fork()
        fork.move_by(g.Location.translation(1, 0, 0))
        for model, count in [
            (matches, 0),
            ((matches, top, matches.unmatched_after()), 0),
            ((matches, top, fork), 1),
            ((matches, top, after), 1),
            ((matches, top, before, after), 2),
            ((before, after, top, matches), 2),
            ((before, before.compare_entities(before, transform=g.Location.IDENTITY)), 1),
        ]:
            with self.subTest(definitions=count), tempfile.TemporaryDirectory() as temp:
                for name in ("first", "second"):
                    path = Path(temp) / name
                    save_model(path, model, {})
                    artifact = ModelArtifact(path)
                    parts, _, _ = artifact.geometry.restore()
                    self.assertEqual(len(parts), count)
                    if count == 0:
                        display, _ = read_geometry(path)
                        self.assertFalse(display.placements)
                    model = artifact.load()

        detached, source, unmatched = self._saved_twice((matches, top, matches.unmatched_after()))
        self.assertEqual(len(unmatched.faces()), 2)
        pieces = detached.forward_faces(source)
        self.assertEqual(len(pieces), 2)
        for piece in pieces:
            with self.assertRaises(g.WrongPartError):
                piece.area(after)
            (current,) = piece.resolve(after)
            self.assertAlmostEqual(current.area(after), 12)

        report, source, edited = self._saved_twice((matches, top, fork))
        for piece in report.forward_faces(source):
            with self.assertRaises(g.WrongPartError):
                piece.area(edited)
            (current,) = piece.resolve(edited)
            self.assertAlmostEqual(current.area(edited), 12)

        report, source, target = self._saved_twice((matches, top, after))
        self.assertAlmostEqual(sum(face.area(target) for face in report.forward_faces(source)), 24)

    def test_matches_save_diagnostics_and_pose_even_when_neither_part_is_returned(self):
        before = g.Part.cuboid(2, 2, 2)
        after = g.Part.cuboid(2, 2, 2, at=g.Location.translation(5, 2, 1))
        with self.assertWarns(UserWarning):
            report = before.compare_entities(after)
        loaded, issues = self._saved_twice((report, report.issues()))
        self.assertTrue(loaded.ambiguous())
        self.assertEqual(loaded.transform().matrix(), report.transform().matrix())
        self.assertEqual(loaded.transform().position(), report.transform().position())
        self.assertEqual([i.code() for i in issues].count("ambiguous_alignment"), 1)
        self.assertEqual([i.message() for i in loaded.issues()], [i.message() for i in issues])

        after.set_product([], [], [])
        empty = before.compare_entities(after, transform=g.Location.IDENTITY)
        both, a, b = self._saved_twice((empty, before, after))
        self.assertFalse(both.forward_faces(a.faces()))
        self.assertEqual(self._current_faces(both.unmatched_before().faces(), a), set(a.faces()))
        self.assertFalse(both.unmatched_after().faces())
        with self.assertRaises(g.InvalidArgumentError):
            both.reverse_faces(b.faces())

    def test_matches_bind_each_side_in_nested_assemblies_and_release_targets(self):
        source = g.Part.cuboid(8, 4, 2)
        target = g.Part.cuboid(8, 4, 2)
        source.set_name("plate")
        target.set_name("plate")
        matches = source.compare_entities(target, transform=g.Location.IDENTITY)
        module = g.Assembly()
        module.place(source, "before")
        module.place(target, "after")
        root = g.Assembly()
        root.place(module, "first")
        root.place(module, "second")
        report, assembly = self._saved_twice((matches, root))
        first, second = assembly.placements
        self.assertIs(first.target, second.target)
        old, new = first.target.placements
        faces = report.forward_faces(old.target.faces())
        self.assertEqual(set(faces), set(new.target.faces()))
        self.assertEqual(set(report.reverse_faces(faces)), set(old.target.faces()))
        ref = weakref.ref(new.target)
        new.target = g.Part.cuboid(3, 2, 1)
        self.assertIsNone(ref())
        with self.assertRaises(g.WrongPartError):
            faces[0].area(new.target)

    def test_matches_reject_the_opposite_load_even_with_the_same_origin(self):
        part = g.Part.cuboid(8, 4, 2)
        face = part.faces()[0]
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "plate"
            save_model(path, Plate(part, PlateFeatures(face)), {})
            artifact = ModelArtifact(path)
            a, b = artifact.load(), artifact.load()
        pairs = a.part.compare_entities(b.part, transform=g.Location.IDENTITY)
        a, b, pairs = self._saved_twice((a, b, pairs))
        self.assertEqual(self._current_faces(pairs.forward_faces(a.features.top), b.part), {b.features.top})
        self.assertEqual(self._current_faces(pairs.reverse_faces(b.features.top), a.part), {a.features.top})
        with self.assertRaises(g.WrongPartError):
            pairs.forward_faces(b.features.top)
        with self.assertRaises(g.WrongPartError):
            pairs.reverse_faces(a.features.top)

    def test_a_saved_comparison_preserves_the_original_face_after_a_split(self):
        before = g.Part.cuboid(8, 4, 2)
        after = g.Part.cuboid(8, 4, 2)
        matches = before.compare_entities(after, transform=g.Location.IDENTITY)
        (top,) = before.faces().highest(before, g.Axis.Z)
        after.cut(g.Part.cuboid(2, 6, 6))
        matches, before, after, top = self._saved_twice((matches, before, after, top))
        (original,) = matches.forward_faces(top)
        self.assertEqual(set(original.resolve(after)), set(after.faces().highest(after, g.Axis.Z)))
        self.assertEqual(len(original.resolve(after)), 2)
        self.assertEqual(self._current_faces(matches.reverse_faces(original), before), {top})

    def test_matches_distinguish_a_split_from_its_last_survivor(self):
        source = g.Part.cuboid(8, 4, 2)
        (top,) = source.faces().highest(source, g.Axis.Z)
        source.cut(g.Part.cuboid(2, 6, 6))
        target = source.fork()
        matches = source.compare_entities(target, transform=g.Location.IDENTITY)
        removed, _ = source.bodies()
        source.remove_body(removed)
        (survivor,) = source.faces().highest(source, g.Axis.Z)
        self.assertEqual(len(matches.forward_faces(top)), 2)
        self.assertEqual(len(matches.forward_faces(survivor)), 1)
        matches, source, target, top, survivor = self._saved_twice((matches, source, target, top, survivor))
        self.assertEqual(top.resolve(source), survivor.resolve(source))
        self.assertEqual(len(matches.forward_faces(top)), 2)
        self.assertEqual(len(matches.forward_faces(survivor)), 1)

    def test_matches_keep_selections_issued_on_an_intermediate_load_before_a_merge(self):
        a = g.Part.cuboid(8, 4, 2)
        a.cut(g.Part.cuboid(2, 6, 6))
        b = a.fork()
        report = a.compare_entities(b, transform=g.Location.IDENTITY)
        report, a, b = self._saved_twice((report, a, b))
        left, right = a.faces().highest(a, g.Axis.Z).sort_along(a, g.Axis.X)
        self.assertEqual(len(report.forward_faces([left, right])), 2)
        a.fuse(g.Part.cuboid(4, 4, 2))
        report, a, b, left, right = self._saved_twice((report, a, b, left, right))
        first, second = b.faces().highest(b, g.Axis.Z).sort_along(b, g.Axis.X)
        self.assertEqual(left.resolve(a), right.resolve(a))
        self.assertEqual(self._current_faces(report.forward_faces(left), b), {first})
        self.assertEqual(self._current_faces(report.forward_faces(right), b), {second})
        self.assertEqual(len(report.forward_faces([left, right])), 2)

    def test_merged_faces_keep_their_distinct_destinations_through_two_saves(self):
        def slotted():
            plate = g.Part.cuboid(8, 4, 2)
            plate.cut(g.Part.cuboid(2, 6, 6))
            return plate

        before, after = slotted(), slotted()
        matches = before.compare_entities(after, transform=g.Location.IDENTITY)
        left, right = before.faces().highest(before, g.Axis.Z).sort_along(before, g.Axis.X)
        extracted = matches.forward_faces([left, right])
        before.fuse(g.Part.cuboid(4, 4, 2))
        self.assertEqual(left.resolve(before), right.resolve(before))
        report, a, b, x, y, saved = self._saved_twice((matches, before, after, left, right, extracted))
        self.assertEqual(len(x.resolve(a)), 1)
        self.assertEqual(x.resolve(a), y.resolve(a))
        first, second = b.faces().highest(b, g.Axis.Z).sort_along(b, g.Axis.X)
        self.assertEqual(self._current_faces(report.forward_faces(x), b), {first})
        self.assertEqual(self._current_faces(report.forward_faces(y), b), {second})
        self.assertEqual(self._current_faces(report.forward_faces([x, y]), b), {first, second})
        self.assertEqual(self._current_faces(saved, b), {first, second})
        self.assertEqual(len(report.reverse_faces(saved)), 2)

        # Keep the destination selection separately through a detached save and
        # a merge. Each returned face still identifies its own source and fork face.
        fork = after.fork()
        detached, selected = self._saved_twice((matches, extracted))
        after.fuse(g.Part.cuboid(4, 4, 2))
        report, selected, merged, original = self._saved_twice((detached, selected, after, fork))
        self.assertEqual(selected[0].resolve(merged), selected[1].resolve(merged))
        self.assertEqual(len(report.reverse_faces(selected)), 2)
        self.assertEqual(len({face.resolve(original)[0] for face in selected}), 2)

    def _saved_twice(self, value):
        with tempfile.TemporaryDirectory() as temp:
            for name in ("first", "second"):
                folder = Path(temp) / name
                save_model(folder, value, {})
                value = ModelArtifact(folder).load()
        return value

    def test_a_placement_keeps_its_selection_for_a_fork_after_two_saves(self):
        for change in ("keep", "remove", "cut"):
            with self.subTest(change=change):
                part = g.Part.cuboid(4, 4, 4)
                (body,) = part.bodies()
                assembly = g.Assembly("assembly")
                assembly.place(part, bodies=[body])
                fork = part.fork()
                if change == "remove":
                    part.remove_body(body)
                elif change == "cut":
                    part.cut(g.Part.cuboid(1, 8, 8))
                assembly, fork = self._saved_twice((assembly, fork))
                (placement,) = assembly.placements
                placement.target = fork
                (placed,) = assembly.iter_placed_parts()
                self.assertEqual(placed.bodies, fork.bodies())
                self.assertEqual(placed.placed().num_solids(), 1)
                self.assertEqual(placed.placed().bounding_box().max(), (2, 2, 2))

    def test_a_list_of_faces_binds_only_to_returned_parts(self):
        def make():
            one = g.Part.cuboid(1, 1, 1)
            two = g.Part.cuboid(2, 2, 2)
            return one.faces()[:1] + two.faces()[:1], one, two

        faces, one, two = self._saved_twice(make())
        self.assertIn(faces[0], one.faces())
        self.assertIn(faces[1], two.faces())
        for kept in (faces, faces[0:2]):
            detached = self._saved_twice(kept)
            self.assertEqual(detached[0].resolve(one), [faces[0]])
            self.assertEqual(detached[1].resolve(two), [faces[1]])

    def test_a_placement_of_an_assembly_only_a_placement_reaches_stays_its_child(self):
        inner = g.Assembly("inner")
        leaf = inner.place(g.Part.cuboid(1, 1, 1))
        carrier = g.Assembly("outer").place(inner)
        with tempfile.TemporaryDirectory() as temp:
            for name in ("first", "second"):
                folder = Path(temp) / name
                save_model(folder, (carrier, leaf), {})
                display, _ = read_geometry(folder)
                carrier, leaf = ModelArtifact(folder).load()
                self.assertEqual(len(display.placements), 0)
                self.assertIs(carrier.target.placements[0], leaf)
                leaf.name = name
                self.assertEqual(carrier.target.placements[0].name, name)

    def test_a_placement_of_bodies_a_fuse_merges_keeps_both_selections(self):
        two_cylinders = 128 * math.pi
        for attached in (True, False):
            with self.subTest(attached=attached), tempfile.TemporaryDirectory() as temp:
                part = g.Part.union([g.Part.cylinder(2, 20), g.Part.cylinder(4, 3, g.Location.translation(10, 0, 0))])
                before = part.fork()
                assembly = g.Assembly("assembly")
                placement = assembly.place(part, bodies=part.bodies())
                part.fuse(g.Part.cuboid(10, 1, 1, g.Location.translation(5, 0, 0)))
                value = (assembly if attached else placement, part, before)
                for name in ("first", "second"):
                    folder = Path(temp) / name
                    save_model(folder, value, {})
                    value = ModelArtifact(folder).load()
                    held, part, before = value
                    placement = held.placements[0] if attached else held
                    self.assertEqual(len(placement.bodies), 2)
                    if attached:
                        (placed,) = held.iter_placed_parts()
                        self.assertEqual(placed.bodies, list(part.bodies()))
                placement.target = before
                self.assertEqual(
                    sorted(b.debug_record_key().text() for s in placement.bodies for b in s.resolve(before)),
                    sorted(b.debug_record_key().text() for b in before.bodies()),
                )
                if attached:
                    (placed,) = held.iter_placed_parts()
                    whole = placed.placed()
                    self.assertEqual((len(placed.bodies), whole.num_solids()), (2, 2))
                    # The volume is integrated, so it is near the closed form, not equal to it.
                    self.assertLessEqual(abs(whole.volume() - two_cylinders), 1e-6 * two_cylinders)

    def test_incompatible_protocol_and_corrupt_cached_payload(self):
        with tempfile.TemporaryDirectory() as temp:
            folder = Path(temp) / "model"
            provenance = {"command": "golf build demo:build"}
            manifest = save_model(folder, {"material": "steel"}, provenance)
            (folder / "manifest.json").write_text(json.dumps({**manifest, "golf_protocol": "future"}))
            with self.assertRaisesRegex(ValueError, "golf build demo:build"):
                ModelArtifact(folder)
            (folder / "manifest.json").write_text(json.dumps({**manifest, "build_id": "other"}))
            with self.assertRaisesRegex(ValueError, "golf build demo:build"):
                read_geometry(folder)
            (folder / "manifest.json").write_text(json.dumps({**manifest, "fingerprint": "0" * 64}))
            with self.assertRaisesRegex(ValueError, "Invalid model fingerprint"):
                ModelArtifact(folder)
            path = folder / "payloads" / (manifest["payloads"]["python"] + ".pickle")
            (folder / "manifest.json").write_text(json.dumps(manifest))
            path.write_bytes(b"incomplete")
            with self.assertRaisesRegex(ValueError, "Corrupt python payload"):
                read_geometry(folder)
            save_model(folder, {"material": "steel"}, provenance)
            self.assertEqual(ModelArtifact(folder).load(), {"material": "steel"})

    def test_invalid_snapshot_range_is_refused_before_decoding(self):
        with tempfile.TemporaryDirectory() as temp:
            folder = Path(temp) / "model"
            manifest = save_model(folder, g.Part.cuboid(1, 2, 3), {})
            original = manifest["snapshot"]
            corrupted = [
                None,
                {**original, "offset": original["offset"] + 1},
                {**original, "length": original["length"] - 1},
                {**original, "offset": float(original["offset"])},
                {**original, "length": 2**64},
            ]
            for snapshot in corrupted:
                with self.subTest(snapshot=snapshot):
                    (folder / "manifest.json").write_text(json.dumps({**manifest, "snapshot": snapshot}))
                    with (
                        patch.object(g, "_restore_assembly", side_effect=AssertionError("Unexpected restore")),
                        patch.object(g, "_decode_assembly", side_effect=AssertionError("Unexpected decode")),
                    ):
                        with self.assertRaisesRegex(ValueError, "Invalid model snapshot range"):
                            read_geometry(folder)
                        with self.assertRaisesRegex(ValueError, "Invalid model snapshot range"):
                            ModelArtifact(folder)

    def test_cleanup_failure_does_not_fail_a_committed_build(self):
        from golf_live_worker import artifact

        with tempfile.TemporaryDirectory() as temp:
            folder = Path(temp) / "model"
            initial = save_model(folder, "initial", {})
            old_payload = folder / "payloads" / (initial["fingerprint"] + ".pickle")
            replace = artifact._replace
            unlink = Path.unlink

            def fail_commit(path, data):
                if path.name == "manifest.json":
                    raise OSError("cannot publish")
                replace(path, data)

            def fail_cleanup(path, *args, **kwargs):
                if path == old_payload:
                    raise OSError("cannot clean up")
                unlink(path, *args, **kwargs)

            with patch.object(artifact, "_replace", side_effect=fail_commit):
                with self.assertRaisesRegex(OSError, "cannot publish"):
                    save_model(folder, "next", {})
            self.assertEqual(ModelArtifact(folder).load(), "initial")

            with patch.object(Path, "unlink", fail_cleanup), redirect_stderr(io.StringIO()) as captured:
                save_model(folder, "next", {})
            self.assertIn("could not remove old model payload", captured.getvalue())
            self.assertTrue(old_payload.exists())
            self.assertEqual(ModelArtifact(folder).load(), "next")

            save_model(folder, "next", {})
            self.assertFalse(old_payload.exists())
            self.assertEqual(ModelArtifact(folder).load(), "next")

    def test_invalid_native_frame_is_rejected_when_opening_the_artifact(self):
        from golf_live_worker.artifact import _encode_model

        with tempfile.TemporaryDirectory() as temp:
            folder = Path(temp)
            manifest = save_model(folder, g.Part.cuboid(1, 2, 3), {"command": "golf build demo:build"})
            data, snapshot = _encode_model(b"invalid frame", pickle.dumps(None))
            fingerprint = hashlib.sha256(data).hexdigest()
            (folder / "payloads" / (fingerprint + ".pickle")).write_bytes(data)
            manifest.update(fingerprint=fingerprint, payloads={"python": fingerprint}, snapshot=snapshot)
            (folder / "manifest.json").write_text(json.dumps(manifest))
            with self.assertRaisesRegex(ValueError, "Cannot decode model geometry.*golf build demo:build"):
                ModelArtifact(folder)

    def test_rebuild_replaces_old_models_without_reading_their_payloads(self):
        for schema in (1, 2):
            with self.subTest(schema=schema), tempfile.TemporaryDirectory() as temp:
                folder = Path(temp)
                payloads = folder / "payloads"
                payloads.mkdir()
                manifest = save_model(folder, None, {"command": "golf build demo:build"})
                legacy_payloads = {"python": "2" * 64}
                if schema == 1:
                    legacy_payloads["geometry"] = "1" * 64
                    (payloads / (legacy_payloads["geometry"] + ".golf-transfer")).write_bytes(b"unreadable")
                (payloads / (legacy_payloads["python"] + ".pickle")).write_bytes(b"unreadable")
                manifest.update(schema=schema, fingerprint=legacy_payloads["python"], payloads=legacy_payloads)
                (folder / "manifest.json").write_text(json.dumps(manifest))

                with self.assertRaisesRegex(ValueError, "Incompatible model.*golf build demo:build"):
                    ModelArtifact(folder)
                with self.assertRaisesRegex(ValueError, "Incompatible model.*golf build demo:build"):
                    read_geometry(folder)
                manifest = save_model(folder, {"material": "steel"}, {})
                self.assertEqual(list(payloads.iterdir()), [payloads / (manifest["fingerprint"] + ".pickle")])
                self.assertEqual(ModelArtifact(folder).load(), {"material": "steel"})


def interrupt_publication(folder, provenance, boundary):
    from golf_live_worker import report

    replace = report._replace

    def stop_at(path, data):
        if path.name == boundary:
            os._exit(71)
        replace(path, data)

    with patch.object(report, "_replace", stop_at):
        report.Publication(folder, provenance).publish("committed")


class ReportTest(unittest.TestCase):
    def test_private_report_value_uses_one_pickle_not_exposed_in_the_public_report(self):
        from golf_live_worker.report import Publication, Report, read_report

        with tempfile.TemporaryDirectory() as temp:
            folder = Path(temp)
            provenance = {"inputs": {}, "command": "golf analyse"}
            result = Report("public", private={"description": "hidden", "part": g.Part.cuboid(2, 3, 4)})
            with patch.object(g, "export_transfer", side_effect=AssertionError("Unexpected transfer export")):
                Publication(folder, provenance).publish(result)
            (generation,) = (folder / "generations").iterdir()
            (payload,) = (generation / "private" / "payloads").iterdir()
            self.assertEqual(payload.suffix, ".pickle")
            value = pickle.loads(payload.read_bytes())
            self.assertEqual(value["description"], "hidden")
            self.assertAlmostEqual(value["part"].volume(), 24)
            self.assertNotIn("hidden", str(read_report(folder, {})))

    def test_process_exit_at_each_report_commit_boundary(self):
        from golf_live_worker import report

        provenance = {"inputs": {}, "command": "golf analyse"}
        for boundary in ("manifest.json", "report.json"):
            with self.subTest(boundary=boundary), tempfile.TemporaryDirectory() as temp:
                folder = Path(temp)
                if boundary == "report.json":
                    report.Publication(folder, provenance).publish("previous")
                child = multiprocessing.get_context("spawn").Process(
                    target=interrupt_publication, args=(folder, provenance, boundary)
                )
                child.start()
                child.join(30)
                if child.is_alive():
                    child.kill()
                    child.join()
                    self.fail("Publication did not reach the requested commit boundary")
                self.assertEqual(child.exitcode, 71)
                if boundary == "report.json":
                    self.assertEqual(json.loads((folder / boundary).read_bytes()), "previous")
                    self.assertEqual(report.read_report(folder, {})["summary"], "committed")
                    self.assertEqual(json.loads((folder / boundary).read_bytes()), "committed")
                report.Publication(folder, provenance).publish("retry")
                self.assertEqual(report.read_report(folder, {})["summary"], "retry")
                self.assertFalse(list(folder.glob(".attempt-*")))

    def test_failed_manifest_commit_restores_the_previous_report_file(self):
        from golf_live_worker import report

        with tempfile.TemporaryDirectory() as temp:
            folder = Path(temp)
            provenance = {"inputs": {}, "command": "golf analyse"}
            report.Publication(folder, provenance).publish({"value": 1})
            attempt = report.Publication(folder, provenance)
            replace = report._replace

            def fail_commit(path, data):
                if path.name == "manifest.json":
                    raise OSError("commit interrupted")
                replace(path, data)

            with patch.object(report, "_replace", fail_commit):
                with self.assertRaisesRegex(OSError, "commit interrupted"):
                    attempt.publish({"value": 2})
            attempt.fail(OSError("commit interrupted"))
            self.assertEqual(json.loads((folder / "report.json").read_bytes()), {"value": 1})
            self.assertEqual(report.read_report(folder, {})["summary"], {"value": 1})
            self.assertFalse((folder / ".summary-pending").exists())

    def test_comparison_staleness_errors_and_superseded_run(self):
        from golf_live_worker.report import Overlay, Publication, Report, read_report

        with tempfile.TemporaryDirectory() as temp:
            folder = Path(temp)
            inputs = {"before": "old", "after": "new"}
            provenance = {"inputs": inputs, "command": "golf analyse compare:analyse"}
            part = g.Part.cuboid(1, 2, 3)
            result = Report({"clearance": 2}, {name: Overlay(part, name) for name in inputs}, private="internal")
            stale = Publication(folder, provenance)
            current = Publication(folder, provenance)
            current.publish(result)
            with self.assertRaisesRegex(ValueError, "superseded"):
                stale.publish(result)
            public = read_report(folder, {**inputs, "after": "changed"})
            self.assertEqual(public["summary"], {"clearance": 2})
            self.assertEqual(public["stale_inputs"], ["after"])
            self.assertEqual(set(public["overlays"]), {"before"})
            self.assertNotIn("internal", str(public))
            self.assertAlmostEqual(
                next(g.import_transfer(public["overlays"]["before"]["geometry"]).assembly.iter_unique_parts()).volume(),
                6,
            )
            Publication(folder, provenance).fail(ValueError("analysis error"))
            failed = read_report(folder, inputs)
            self.assertEqual(failed["error"], "analysis error")
            self.assertEqual(failed["summary"], public["summary"])
            self.assertFalse(failed["overlays"])
            Publication(folder, provenance).publish({"clearance": 4})
            self.assertFalse(read_report(folder, inputs)["overlays"])
            self.assertFalse(list(folder.rglob("overlay-*.golf-transfer")))


class PartOriginTest(unittest.TestCase):
    """A saved model records which of its drawn nodes came from which input's parts."""

    def test_parts_placed_from_inputs_name_the_input_and_its_node(self):
        from golf_live_worker.project import Project, execute

        cwd = os.getcwd()
        path = list(sys.path)
        try:
            with tempfile.TemporaryDirectory() as temp:
                root = Path(temp)
                (root / "pyproject.toml").write_text(
                    '[tool.golf]\ndefault = "machine"\n[tool.golf.models]\n'
                    'plate = "build/plate"\nframe = "build/frame"\nmachine = "build/machine"\n'
                )
                (root / "plate.py").write_text(
                    '"""A plate."""\nimport golf_py as g\n\ndef build():\n    return g.Part.cuboid(1, 1, 1)\n'
                )
                (root / "frame.py").write_text(
                    '"""A frame of two plates and a beam."""\nimport golf_py as g\n\n'
                    "def build(plate):\n"
                    '    frame = g.Assembly("frame")\n'
                    '    frame.place(plate, "left")\n'
                    '    frame.place(plate, "right", g.Location.translation(5, 0, 0))\n'
                    '    frame.place(g.Part.cuboid(9, 1, 1), "beam")\n'
                    "    return frame\n"
                )
                (root / "machine.py").write_text(
                    '"""A machine: its own base, a copy of the frame\'s beam and the frame."""\n'
                    "import golf_py as g\n\n"
                    "def build(frame):\n"
                    '    machine = g.Assembly("machine")\n'
                    '    machine.place(g.Part.cuboid(20, 20, 1), "base")\n'
                    '    machine.place(frame.placements[2].target.fork(), "spare")\n'
                    '    machine.place(frame, "frame")\n'
                    "    return machine\n"
                )
                execute(Project(root), "build", "plate:build", [], [], "build/plate")
                execute(Project(root), "build", "frame:build", ["plate=build/plate"], [], "build/frame")
                execute(Project(root), "build", "machine:build", ["frame=build/frame"], [], "build/machine")

                def parts(name):
                    manifest = json.loads((root / "build" / name / "manifest.json").read_text())
                    return manifest["provenance"]["parts"]

                self.assertEqual(parts("plate"), {"nodes": 1, "inputs": {}})
                # Both uses of the plate are the plate's node 0; the beam is the frame's own.
                self.assertEqual(parts("frame"), {"nodes": 3, "inputs": {"plate": [[0, 1, 0], [1, 1, 0]]}})
                # The base and the copied beam are the machine's own; the frame's three parts are
                # its nodes 0, 0 and 2.
                self.assertEqual(
                    parts("machine"),
                    {"nodes": 5, "inputs": {"frame": [[2, 1, 0], [3, 1, 0], [4, 1, 2]]}},
                )
        finally:
            os.chdir(cwd)
            sys.path[:] = path

    def test_too_many_ranges_record_no_origins(self):
        from golf_live_worker import artifact

        plate = g.Part.cuboid(1, 1, 1)
        assembly = g.Assembly("many")
        for index in range(3):
            assembly.place(plate, f"plate{index}")
            assembly.place(g.Part.cuboid(1, 1, 1), f"own{index}")
        with tempfile.TemporaryDirectory() as temp:
            with patch.object(artifact, "MAX_ORIGIN_RANGES", 2):
                saved = save_model(Path(temp) / "many", assembly, {}, {"plate": {id(plate): 0}})
            self.assertIsNone(saved["provenance"]["parts"])
            saved = save_model(Path(temp) / "many", assembly, {}, {"plate": {id(plate): 0}})
            self.assertEqual(
                saved["provenance"]["parts"], {"nodes": 6, "inputs": {"plate": [[0, 1, 0], [2, 1, 0], [4, 1, 0]]}}
            )
