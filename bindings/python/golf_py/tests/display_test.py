# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import json
import struct
import unittest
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
        self.assertTrue(hole.belongs_to(drilled))
        self.assertFalse(hole.belongs_to(g.Part.cuboid(10, 10, 10)))
        self.assertEqual([step.kind() for step in hole.steps()], ["Counterbore", "Cylinder", "FlatBase"])
        self.assertIsInstance(hole.axis(), g.Axis)
        self.assertEqual(hole.entry(), hole.axis().origin())
        self.assertTrue(all(isinstance(face, g.Face) and drilled.face(face.id()) == face for face in hole.faces()))
        self.assertEqual([step.max_radius() for step in hole.steps()[:2]], [2, 1])
        self.assertTrue(all(step.belongs_to(drilled) for step in hole.steps()))

        pocket = g.Part.cuboid(2, 2, 4.2, at=g.Location.translation(0, 0, 0.4))
        recessed = g.Part.cuboid(10, 10, 5)
        recessed.cut(pocket)
        walls = recessed.features().thin_walls()
        self.assertEqual(len(walls), 1)
        wall = walls[0]
        self.assertIsInstance(wall, g.ThinWall)
        self.assertAlmostEqual(wall.thickness(), 0.8, delta=0.001)
        self.assertTrue(wall.belongs_to(recessed))
        self.assertFalse(wall.belongs_to(g.Part.cuboid(10, 10, 5)))
        self.assertEqual(len(wall.faces()), 2)
        self.assertTrue(all(isinstance(face, g.Face) and recessed.face(face.id()) == face for face in wall.faces()))
        self.assertEqual(len(wall.nearest_points()), 2)
        self.assertTrue(recessed.features().belongs_to(recessed))

    def test_render_thin_wall_from_its_part(self):
        pocket = g.Part.cuboid(2, 2, 4.2, at=g.Location.translation(0, 0, 0.4))
        part = g.Part.cuboid(10, 10, 5)
        part.cut(pocket)
        wall = part.features().thin_walls()[0]
        image = render(part, show_features=[wall], size=(64, 48), renderer=g.Renderer.cpu())
        self.assertEqual(len(image.resolved_render["section"]), 1)
        self.assertEqual(len(image.resolved_render["highlight"]["part"]), 2)
        plane = image.resolved_render["section"][0]
        for point in wall.nearest_points():
            self.assertAlmostEqual(sum(a * b for a, b in zip(plane[:3], point)), plane[3], delta=1e-6)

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
        with self.assertRaises(g.InvalidArgumentError):
            g.Run().show(g.Part.cuboid(1, 1, 1), highlight=["Face(999v1)"])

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


if __name__ == "__main__":
    unittest.main()
