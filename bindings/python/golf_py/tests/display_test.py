# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import copyreg
import json
import pickle
import struct
import unittest
import warnings
import weakref
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch

import golf_py as g
from golf_py import compat
from golf_py import default_renderer, render


class DisplayTest(unittest.TestCase):
    def setUp(self):
        self.box = g.Part.cuboid(1, 1, 1)

    def test_filter_refuses_an_edit_while_reading_the_same_part(self):
        with self.assertRaisesRegex(g.InvalidArgumentError, "cannot be edited while it is being read") as caught:
            self.box.edges().filter_by(self.box, lambda _: self.box.set_name("changed") or True)
        self.assertEqual(caught.exception.operation, "set_name")
        self.assertEqual(caught.exception.entities, [])
        self.assertIsNone(self.box.name())

    def test_joined_boolean_tools_keep_the_same_colours_as_sequential_edits(self):
        red, blue = (1, 0, 0), (0, 0, 1)
        plate = g.Part.cuboid(40, 40, 4)
        plate.set_colour(red)
        tools = [g.Part.cylinder(3, 10, at=g.Location.translation(x, 0, 5)) for x in (-10, 10)]
        for tool in tools:
            tool.set_colour(red)
        for operation in ("fuse_all", "cut_all", "union"):
            with self.subTest(operation=operation):
                actual, sequential = plate.fork(), plate.fork()
                if operation == "union":
                    actual = g.Part.union([actual, *tools])
                else:
                    getattr(actual, operation)(tools)
                for tool in tools:
                    (sequential.cut if operation == "cut_all" else sequential.fuse)(tool)
                for part in (actual, sequential):
                    part.set_colour(blue)
                expected = [face.colour(sequential) for face in sequential.faces()]
                self.assertEqual(expected, [sequential.colour()] * len(expected))
                self.assertEqual([face.colour(actual) for face in actual.faces()], expected)

    def test_features_find_a_counterbored_blind_hole_and_a_thin_pocket_floor(self):
        block = g.Part.cuboid(10, 10, 10)
        drill = g.Part.cylinder(1, 4, at=g.Location.translation(0, 0, 3))
        counterbore = g.Part.cylinder(2, 2, at=g.Location.translation(0, 0, 4))
        drilled = g.Part.difference(block, [drill, counterbore])
        features = drilled.features()
        self.assertIsInstance(features, g.Features)
        self.assertEqual(len(features.holes()), 1)
        hole = features.holes()[0]
        self.assertIsInstance(hole, g.Hole)
        self.assertEqual(hole.kind(), "BlindFlat")
        self.assertAlmostEqual(hole.depth(), 4, delta=0.001)
        self.assertEqual(hole.diameter(), 2)
        self.assertTrue(hole.is_current(drilled))
        self.assertFalse(hole.is_current(g.Part.cuboid(10, 10, 10)))
        self.assertEqual([step.kind() for step in hole.steps()], ["Counterbore", "Cylinder", "FlatBase"])
        self.assertIsInstance(hole.axis(), g.Axis)
        self.assertEqual(hole.entry(), hole.axis().origin())
        self.assertTrue(all(isinstance(face, g.Face) and face in drilled.faces() for face in hole.faces()))
        self.assertEqual([step.max_radius() for step in hole.steps()[:2]], [2, 1])
        self.assertTrue(all(step.is_current(drilled) for step in hole.steps()))

        pocket = g.Part.cuboid(2, 2, 4.2, at=g.Location.translation(0, 0, 0.4))
        recessed = g.Part.cuboid(10, 10, 5)
        recessed.cut(pocket)
        walls = recessed.features().thin_walls()
        self.assertEqual(len(walls), 1)
        wall = walls[0]
        self.assertIsInstance(wall, g.ThinWall)
        self.assertAlmostEqual(wall.thickness(), 0.8, delta=0.001)
        self.assertTrue(wall.is_current(recessed))
        self.assertFalse(wall.is_current(g.Part.cuboid(10, 10, 5)))
        self.assertEqual(len(wall.faces()), 2)
        self.assertTrue(all(isinstance(face, g.Face) and face in recessed.faces() for face in wall.faces()))
        self.assertEqual(len(wall.nearest_points()), 2)
        self.assertTrue(recessed.features().is_current(recessed))

    def test_plain_pickle_leaves_report_detached_until_explicit_resolution(self):
        part = g.Part.cuboid(10, 10, 4)
        part.cut(g.Part.cuboid(4, 4, 4, at=g.Location.translation(0, 0, 3)))
        empty = g.Part.empty()
        assembly = g.Assembly()
        assembly.place(part)
        assembly.place(empty)
        report = g.FeatureReport()
        report.add(part.features(occlusion=False))
        report.add(empty.features())
        for _ in range(2):
            report, assembly = pickle.loads(pickle.dumps((report, assembly), protocol=5))
            part, empty = assembly.iter_unique_parts()
            for definition in (part, empty):
                with self.assertRaises(g.NotFoundError):
                    report.for_part(definition)
                with warnings.catch_warnings(record=True) as caught:
                    warnings.simplefilter("always")
                    self.assertTrue(report.resolve(definition).is_current(definition))
                self.assertEqual(caught, [])
            self.assertEqual(report.resolve(empty).pockets(), [])
            self.assertEqual(report.resolve(empty).occlusion_status(), g.FeatureStatus.Complete)
            with self.assertRaises(g.WrongPartError):
                report.resolve(part.fork())

        with self.assertRaises(g.WrongPartError):
            report.resolve(g.Part.cuboid(10, 10, 4))
        found = report.resolve(part)
        (pocket,) = found.pockets()
        (corner,) = found.sharp_corners()
        self.assertTrue(pocket.is_current(part))
        self.assertTrue(corner.is_current(part))
        (floor,) = pocket.floors()
        self.assertIsInstance(floor, g.Face)
        self.assertAlmostEqual(floor.area(part), 16)
        self.assertTrue(all(isinstance(v, g.Vertex) for v in corner.vertices()))
        self.assertTrue(all(isinstance(e, g.Edge) for e in corner.edges()))
        self.assertEqual(len(corner.vertices()), 4)
        self.assertEqual(len(corner.edges()), 8)

        part.set_name("edited")
        with self.assertWarnsRegex(g.StaleFeatureWarning, r"part\.features\("):
            stale = report.resolve(part)
        self.assertFalse(stale.is_current(part))
        self.assertFalse(pocket.is_current(part))
        self.assertFalse(corner.is_current(part))
        self.assertEqual(stale.occlusion_status(), g.FeatureStatus.Disabled)
        self.assertEqual(len(floor.resolve(part)), 1)
        self.assertAlmostEqual(floor.area(part), 16)
        with self.assertRaises(g.NotFoundError):
            report.for_part(part)

        part.cut(g.Part.cuboid(1, 20, 20))
        report, part = pickle.loads(pickle.dumps((report, part), protocol=5))
        with self.assertWarns(g.StaleFeatureWarning):
            (pocket,) = report.resolve(part).pockets()
        (floor,) = pocket.floors()
        pieces = floor.resolve(part)
        self.assertEqual(len(pieces), 2)
        self.assertAlmostEqual(sum(piece.area(part) for piece in pieces), 12)

    def test_detached_search_requires_a_save_at_or_after_capture(self):
        for bore in (False, True):
            part = g.Part.cuboid(10, 10, 10)
            earlier = pickle.loads(pickle.dumps(part))
            if bore:
                part.hole(g.Location.translation(0, 0, 5), 1)
            else:
                part.set_name("revision two")
            report = g.FeatureReport()
            report.add(part.features(occlusion=False))
            saved = pickle.loads(pickle.dumps(report))
            with self.assertRaises(g.WrongPartError):
                saved.resolve(pickle.loads(pickle.dumps(earlier)))
            current = pickle.loads(pickle.dumps(part))
            self.assertTrue(saved.resolve(current).is_current(current))

    def test_plain_pickle_report_resolve_refuses_ambiguous_restore_ancestry(self):
        source = g.Part.cuboid(10, 10, 10)
        restored = pickle.loads(pickle.dumps(source, protocol=5))
        report = g.FeatureReport()
        report.add(source.features(occlusion=False))
        report.add(restored.features(occlusion=False))
        detached, descendant = pickle.loads(pickle.dumps((report, restored), protocol=5))
        with self.assertRaises(g.AmbiguousError):
            detached.resolve(descendant)

    def test_render_thin_wall_from_its_part(self):
        pocket = g.Part.cuboid(2, 2, 4.2, at=g.Location.translation(0, 0, 0.4))
        part = g.Part.cuboid(10, 10, 5)
        part.cut(pocket)
        wall = part.features().thin_walls()[0]
        detached = pickle.loads(pickle.dumps(wall))
        with self.assertRaisesRegex(g.InvalidArgumentError, "detached"):
            render(part, show_features=[detached], size=(64, 48), renderer=g.Renderer.cpu())
        image = render(part, show_features=[wall], size=(64, 48), renderer=g.Renderer.cpu())
        self.assertEqual(len(image.resolved_render["section"]), 1)
        self.assertEqual(len(image.resolved_render["highlight"]["part"]), 2)
        plane = image.resolved_render["section"][0]
        for point in wall.nearest_points():
            self.assertAlmostEqual(sum(a * b for a, b in zip(plane[:3], point)), plane[3], delta=1e-6)

    def test_render_rejects_a_rebound_feature_from_before_an_edit(self):
        part = g.Part.cuboid(10, 10, 10)
        part.hole(g.Location.translation(0, 0, 5), 1)
        report = g.FeatureReport()
        report.add(part.features(occlusion=False))
        report, part = pickle.loads(pickle.dumps((report, part), protocol=5))
        part.set_colour((1, 0, 0))
        with self.assertWarns(g.StaleFeatureWarning):
            (hole,) = report.resolve(part).holes()
        self.assertFalse(hole.is_current(part))
        with self.assertRaisesRegex(g.InvalidArgumentError, r"features\(\).*again"):
            render(part, show_features=[hole], size=(64, 48), renderer=g.Renderer.cpu())

    def test_render_one_part_gives_an_iso_png(self):
        img = render(self.box)
        self.assertEqual(img.views, ["iso"])
        self.assertTrue(img.png.startswith(b"\x89PNG"))
        self.assertEqual(struct.unpack(">II", img.png[16:24]), (800, 600))
        self.assertEqual(img._repr_png_(), img.png)
        self.assertEqual(img.renderer, {"name": "golf_render"})
        self.assertEqual(img.warnings, [])

    def test_section_takes_a_plane_or_numbers(self):
        cube = g.Part.cuboid(10, 10, 10)
        plane = render(cube, section=g.Plane.XY, renderer=g.Renderer.cpu())
        numbers = render(cube, section=(0, 0, 1, 0), renderer=g.Renderer.cpu())
        self.assertEqual(plane.png, numbers.png)

    def test_sheet_defaults_and_unknown_view(self):
        renderer = g.Renderer.cpu()
        sheet = render(self.box, sheet=True, size=(64, 48), renderer=renderer)
        self.assertEqual(sheet.views, ["top", "front", "right", "iso"])
        self.assertEqual(struct.unpack(">II", sheet.png[16:24]), (128, 96))
        run = g.Run()
        run.show(self.box)
        self.assertEqual(
            [view.label() for view in run.render('{"sheet": true, "size": [64, 48]}', renderer).views()],
            sheet.views,
        )
        self.assertEqual(render(self.box, size=(64, 48), renderer=renderer).views, ["iso"])
        self.assertEqual([v.label() for v in run.render("{}", renderer).views()], ["iso"])
        with self.assertRaisesRegex(
            g.InvalidArgumentError,
            "views are front, back, left, right, top, bottom, iso, or three numbers for a direction",
        ):
            render(self.box, views=["diagonal"], renderer=renderer)

    def test_rendered_json_resolves_the_display_record(self):
        run = g.Run()
        run.show(self.box)
        run.set_display('{"view":"top"}')
        info = json.loads(run.render("{}", g.Renderer.cpu()).json())
        self.assertEqual(info["resolved_render"]["views"], ["top"])
        self.assertNotIn("kernel_only", info)

    def test_render_several_views_tiles_them(self):
        img = render(self.box, views=["top", "front"])
        self.assertEqual(img.views, ["top", "front"])
        self.assertEqual(struct.unpack(">II", img.png[16:24]), (1600, 600))

    def test_highlight_uses_the_issuing_part_even_when_keys_collide(self):
        twin = self.box.fork()
        face = self.box.faces()[0]
        with self.assertRaises(g.WrongPartError):
            render(twin, highlight=[face])
        image = render({"a": self.box, "b": twin}, highlight=[face], size=(64, 48), renderer=g.Renderer.cpu())
        self.assertEqual(image.resolved_render["highlight"]["a"], [face.stable_id()])
        self.assertEqual(image.resolved_render["highlight"]["b"], [])

    def test_render_a_dict_uses_its_names(self):
        cyl = g.Part.cylinder(1, 1)
        self.assertEqual(render({"a": self.box, "b": cyl}, faint=["b"]).warnings, [])
        with self.assertRaisesRegex(g.InvalidArgumentError, "c"):
            render({"a": self.box, "b": cyl}, faint=["c"])

    def test_run_render_selects_only_requested_parts(self):
        other = g.Part.cuboid(2, 2, 2, at=g.Location.translation(5, 0, 0))
        run = g.Run()
        run.show(self.box, name="a")
        run.show(other, name="b")
        renderer = g.Renderer.cpu()
        selected = run.render('{"parts": ["a"]}', renderer)
        self.assertEqual(selected.views()[0].png(), render(self.box, renderer=renderer).png)
        self.assertNotEqual(selected.views()[0].png(), run.render("{}", renderer).views()[0].png())
        with self.assertRaisesRegex(g.InvalidArgumentError, "missing"):
            run.render('{"parts": ["missing"]}', renderer)

    def test_run_show_styles_and_display_are_bound(self):
        run = g.Run()
        run.show(self.box, name="box", faint=True)
        run.set_display('{"view": "top"}')
        self.assertEqual(run.render("{}", g.Renderer.cpu()).views()[0].label(), "top")
        with self.assertRaises(g.InvalidArgumentError):
            run.set_display("not json")
        with self.assertRaises(g.InvalidArgumentError):
            run.set_display('{"section": [[0, 0, 0, 0]]}')
        g.Run().show(self.box, highlight=[self.box.faces()[0]])
        with self.assertRaises(g.WrongPartError):
            g.Run().show(g.Part.cuboid(1, 1, 1), highlight=[self.box.faces()[0]])
        with self.assertRaises(TypeError):
            g.Run().show(self.box, highlight=["Face(999v1)"])

    def test_multiple_views_without_a_sheet_are_rejected_before_renderer(self):
        with patch("golf_py.display.default_renderer", side_effect=AssertionError("renderer was fetched")):
            with self.assertRaisesRegex(
                g.InvalidArgumentError,
                "^sheet=False draws one view; leave sheet unset to tile several views, or call render\\(\\) once per view$",
            ):
                render(self.box, views=["top", "front"], sheet=False)

    def test_render_writes_path(self):
        with TemporaryDirectory() as directory:
            path = Path(directory) / "x.png"
            img = render(self.box, path=path)
            self.assertEqual(path.read_bytes(), img.png)
            self.assertEqual(img.save(path), path)

    def test_default_renderer_is_made_once(self):
        self.assertIs(default_renderer(), default_renderer())

    def test_renderers_describe_themselves(self):
        self.assertEqual(json.loads(g.Renderer.cpu().describe()), {"name": "golf_render"})
        self.assertEqual(json.loads(g.Renderer.unavailable().describe()), {"name": "none"})

    def test_compat_part_is_unwrapped(self):
        self.assertTrue(render(compat.Box(1, 1, 1)).png.startswith(b"\x89PNG"))

    def test_binding_rejects_bad_requests_and_unknown_parts(self):
        run = g.Run()
        run.show(self.box, name="box")
        for request in ("not json", '{"size": [0, 20]}', '{"faint": ["unknown"]}'):
            with self.subTest(request=request), self.assertRaises(g.InvalidArgumentError):
                run.render(request, g.Renderer.cpu())
        with self.assertRaises(g.FailedError):
            run.render("{}", g.Renderer.unavailable())

    _COORD_TOL = 1e-6

    def test_fillet_and_chamfer_report_and_pickle_round_trip(self):
        part = g.Part.cuboid(20, 20, 20)
        top = [e for e in part.edges() if abs(e.point_at(part, 0.5)[2] - 10) < self._COORD_TOL]
        part.fillet(top[0], 1.5)
        opposite = top[2].resolve(part)[0]
        part.chamfer(opposite, 1.0)
        part.hole(g.Location.translation(0, 0, 10), 3.0)
        rim = next(
            e
            for e in part.edges()
            if e.kind(part) == g.CurveKind.Circle and abs(e.point_at(part, 0.5)[2] - 10) < self._COORD_TOL
        )
        part.fillet(rim, 0.5)

        found = part.features(occlusion=False)
        fillets = sorted(found.fillets(), key=lambda f: f.min_radius())
        self.assertEqual(len(fillets), 2)
        ring, straight = fillets
        self.assertTrue(ring.is_convex() and not ring.is_concave())
        self.assertAlmostEqual(ring.min_radius(), 0.5)
        self.assertAlmostEqual(ring.max_radius(), 0.5)
        self.assertTrue(straight.is_convex() and not straight.is_concave())
        self.assertAlmostEqual(straight.min_radius(), 1.5)
        self.assertAlmostEqual(straight.max_radius(), 1.5)
        (chamfer,) = found.chamfers()
        self.assertAlmostEqual(chamfer.width(), 2**0.5, places=6)
        blends = found.blends()
        self.assertEqual(len(blends), 3)
        blend = next(b for b in blends if b.fillets() and b.fillets()[0].faces() == straight.faces())
        self.assertEqual([f.faces() for f in blend.fillets()], [straight.faces()])
        self.assertEqual(blend.chamfers(), [])
        self.assertEqual(blend.others(), [])
        self.assertEqual(blend.faces(), straight.faces())

        report = g.FeatureReport()
        report.add(found)
        saved_report, saved_fillet, saved_chamfer, saved_blend, restored_part = pickle.loads(
            pickle.dumps((report, straight, chamfer, blend, part), protocol=5)
        )
        resolved = saved_report.resolve(restored_part)
        self.assertTrue(resolved.is_current(restored_part))
        self.assertEqual(len(resolved.fillets()), 2)
        self.assertEqual(len(resolved.chamfers()), 1)
        self.assertEqual(len(resolved.blends()), 3)
        for resolved_fillet in resolved.fillets():
            self.assertTrue(resolved_fillet.is_current(restored_part))
            for face in resolved_fillet.faces():
                self.assertTrue(face.resolve(restored_part))
        for resolved_chamfer in resolved.chamfers():
            self.assertTrue(resolved_chamfer.is_current(restored_part))
            for face in resolved_chamfer.faces():
                self.assertTrue(face.resolve(restored_part))
        for resolved_blend in resolved.blends():
            self.assertTrue(resolved_blend.is_current(restored_part))
            for face in resolved_blend.faces():
                self.assertTrue(face.resolve(restored_part))
        for face in saved_fillet.faces():
            self.assertIsInstance(face, g.Face)
            self.assertEqual(len(face.resolve(restored_part)), 1)
        for face in saved_chamfer.faces():
            self.assertIsInstance(face, g.Face)
            self.assertEqual(len(face.resolve(restored_part)), 1)
        for face in saved_blend.faces():
            self.assertIsInstance(face, g.Face)
            self.assertEqual(len(face.resolve(restored_part)), 1)
        self.assertEqual(len(saved_blend.fillets()), 1)
        self.assertTrue(saved_blend.fillets()[0].faces()[0].resolve(restored_part))

        # Saved features and children never hide a reference to the part.
        ref = weakref.ref(restored_part)
        del restored_part
        self.assertIsNone(ref())

        # Editing the part makes the report and its children not current.
        part.set_name("edited")
        self.assertFalse(found.is_current(part))
        self.assertFalse(straight.is_current(part))
        self.assertFalse(chamfer.is_current(part))
        self.assertFalse(blend.is_current(part))

        # A valid payload with an unsupported saved feature format version (including v3) is refused.
        _, (state,) = copyreg.dispatch_table[g.Fillet](straight)
        old_state = (int(3).to_bytes(4, "little") + state[0][4:], *state[1:])
        with self.assertRaisesRegex(
            ValueError, "unsupported saved feature version 3; expected 4. Rebuild the feature report"
        ):
            g._restore_fillet(old_state)

        _, (blend_state,) = copyreg.dispatch_table[g.Blend](blend)
        old_blend_state = (int(3).to_bytes(4, "little") + blend_state[0][4:], *blend_state[1:])
        with self.assertRaisesRegex(
            ValueError, "unsupported saved feature version 3; expected 4. Rebuild the feature report"
        ):
            g._restore_blend(old_blend_state)

        # A saved feature payload shorter than the 4-byte version header is refused.
        short_state = (b"\x02\x00", *state[1:])
        with self.assertRaisesRegex(ValueError, "truncated saved feature header"):
            g._restore_fillet(short_state)

    def test_removing_reported_fillet_and_chamfer_through_python(self):
        plain = g.Part.cuboid(20, 20, 20)
        part = plain.fork()
        top = [e for e in part.edges() if abs(e.point_at(part, 0.5)[2] - 10) < self._COORD_TOL]
        part.fillet(top[0], 1.5)
        opposite = top[2].resolve(part)[0]
        part.chamfer(opposite, 1.0)
        found = part.features(occlusion=False)
        (fillet,) = found.fillets()
        (chamfer,) = found.chamfers()
        self.assertTrue(fillet.is_current(part))
        self.assertTrue(chamfer.is_current(part))
        part.remove_faces(fillet.faces() + chamfer.faces())
        self.assertFalse(fillet.is_current(part))
        self.assertFalse(chamfer.is_current(part))
        self.assertEqual(
            (part.num_faces(), part.num_edges(), part.num_vertices()),
            (plain.num_faces(), plain.num_edges(), plain.num_vertices()),
        )
        self.assertTrue(all(face.kind(part) == g.SurfaceKind.Plane for face in part.faces()))
        part_box = part.bounding_box()
        plain_box = plain.bounding_box()
        for a, b in zip(part_box.min() + part_box.max(), plain_box.min() + plain_box.max()):
            self.assertAlmostEqual(a, b, places=6)

    def test_refused_remove_faces_raises_unsupported_with_entities(self):
        # 1. Removing one side of a box refuses with DoesNotClose and names the walking face
        #    and neighbour along the step in both entities and the message.
        part = g.Part.cuboid(20, 20, 10)
        side = [f for f in part.faces() if abs(f.normal(part)[0] - 1) < self._COORD_TOL]
        self.assertEqual(len(side), 1)
        top = next(f for f in part.faces() if abs(f.normal(part)[2] - 1) < self._COORD_TOL)
        with self.assertRaisesRegex(g.UnsupportedError, r"opening does not close \(Face\(") as ctx:
            part.remove_faces(side)
        self.assertEqual(len(ctx.exception.entities), 2)
        self.assertTrue(all(isinstance(ent, g.Face) for ent in ctx.exception.entities))
        resolved = [ent.resolve(part) for ent in ctx.exception.entities]
        self.assertIn([top], resolved)
        self.assertEqual(part.num_faces(), 6)

        # 2. Removing one cylinder of a 3-edge corner fillet refuses with Tangent and names the
        #    adjacent corner sphere.
        rounded = g.Part.cuboid(20, 20, 10)
        corner_edges = [
            e
            for e in rounded.edges()
            for p in (e.point_at(rounded, 0.5),)
            if (abs(p[0] - 10) < self._COORD_TOL and abs(p[2] - 5) < self._COORD_TOL)
            or (abs(p[1] - 10) < self._COORD_TOL and abs(p[2] - 5) < self._COORD_TOL)
            or (abs(p[0] - 10) < self._COORD_TOL and abs(p[1] - 10) < self._COORD_TOL)
        ]
        self.assertEqual(len(corner_edges), 3)
        rounded.fillet(corner_edges, 1.5)
        sphere = next(f for f in rounded.faces() if f.kind(rounded) == g.SurfaceKind.Sphere)
        one_cyl = next(f for f in rounded.faces() if f.kind(rounded) == g.SurfaceKind.Cylinder)
        with self.assertRaisesRegex(g.UnsupportedError, r"neighbour faces meet tangentially \(Face\(") as ctx:
            rounded.remove_faces([one_cyl])
        self.assertEqual(len(ctx.exception.entities), 1)
        named = ctx.exception.entities[0]
        self.assertIsInstance(named, g.Face)
        self.assertEqual(named.resolve(rounded), [sphere])
        self.assertEqual(rounded.num_faces(), 10)


if __name__ == "__main__":
    unittest.main()
