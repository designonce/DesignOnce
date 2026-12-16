# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Builtin revision report and worker entry tests."""

import json
import os
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

import golf_py as g
from golf_live_worker import revisions
from golf_live_worker.artifact import read_geometry, save_model
from golf_live_worker import build_graph
from golf_live_worker.project import Project, dispatch, execute
from golf_live_worker.report import read_report


class StoredParts:
    def __init__(self, base, lid):
        self.base = base
        self.lid = lid


class RevisionTests(unittest.TestCase):
    def test_pairs_and_empty_roles(self):
        small = g.Part.cuboid(2, 2, 2)
        large = g.Part.cuboid(3, 2, 2)
        report = revisions.compare(["a", "b", "c"], ["A", "B", "C"], a=small, b=large, c=large)
        slider = report.summary["revision_slider"]
        self.assertEqual(
            [stop["original"] for stop in slider["stops"]],
            ["revision-0/original", "revision-1/original", "revision-2/original"],
        )
        self.assertEqual([pair["added"] for pair in slider["pairs"]], ["pair-0/added", None])
        self.assertEqual(slider["pairs"][1]["removed"], None)
        self.assertEqual(slider["pairs"][0]["method"], "exact")
        self.assertIsNone(slider["pairs"][0]["deviation"])
        self.assertAlmostEqual(slider["pairs"][0]["totals"]["net"], 4)
        self.assertAlmostEqual(small.volume(), 8)

    def test_bad_inputs(self):
        part = g.Part.cuboid(1, 1, 1)
        for order, labels in [(["a"], None), (["a", "a"], None), (["b", "a"], ["one"])]:
            with self.assertRaises(ValueError):
                revisions.compare(order, labels, a=part, b=part)
        with self.assertRaisesRegex(ValueError, "Assembly.compare_parts and matches.report"):
            revisions.compare(["a", "b"], a={"body": part}, b={"body": part})
        assembly = g.Assembly("whole")
        assembly.place(part)
        with self.assertRaisesRegex(ValueError, "Assembly.compare_parts and matches.report"):
            revisions.compare(["a", "b"], a=assembly, b=assembly)
        with self.assertRaises(ValueError):
            revisions.compare(["a", "b"], part="missing", a={"body": part}, b={"body": part})

    def test_placed_occurrence_and_ambiguous_name(self):
        part = g.Part.cuboid(1, 1, 1)
        part.set_name("bolt")
        assembly = g.Assembly("fasteners")
        assembly.place(part, location=g.Location.translation(5, 0, 0), colour=(0.3, 0.6, 0.9))
        report = revisions.compare(["a", "b"], part="bolt", a=assembly, b=assembly)
        self.assertEqual(report.summary["revision_slider"]["pairs"][0]["added"], None)
        colour = report.overlays["revision-0/original"].geometry.colour()
        for actual, expected in zip(colour[:3], (0.3, 0.6, 0.9)):
            self.assertAlmostEqual(actual, expected)
        self.assertIsNone(colour[3])
        with patch.object(revisions, "_input_sources", {"a": "first", "b": "second"}):
            sourced = revisions.compare(["a", "b"], part="bolt", a=assembly, b=assembly)
        self.assertEqual(
            sourced.summary["revision_slider"]["stops"][0]["source"], {"artifact": "first", "occurrence": "/0"}
        )
        assembly.place(part)
        with self.assertRaisesRegex(ValueError, "exactly one"):
            revisions.compare(["a", "b"], part="bolt", a=assembly, b=assembly)

    def test_occurrences_follow_serialized_roots_not_shallow_containers(self):
        base = g.Part.cuboid(1, 1, 1)
        lid = g.Part.cuboid(2, 1, 1)
        lid.set_name("lid")
        assembly = g.Assembly("lid")
        assembly.place(lid)
        for value, name, expected in [
            (StoredParts(base, lid), "lid", "/1"),
            ({"nested": {"base": base}, "lid": lid}, "lid", "/1"),
            ({"nested": {"base": base}, "lid": assembly}, "lid", "/1"),
        ]:
            with self.subTest(value=value):
                slider = revisions.compare(["a", "b"], part=name, a=value, b=value).summary["revision_slider"]
                self.assertEqual(slider["stops"][0]["source"], None)
                with patch.object(revisions, "_input_sources", {"a": "source", "b": "source"}):
                    slider = revisions.compare(["a", "b"], part=name, a=value, b=value).summary["revision_slider"]
                self.assertEqual(slider["stops"][0]["source"]["occurrence"], expected)
        with patch.object(revisions, "_input_sources", {"a": "source", "b": "source"}):
            slider = revisions.revision_report(
                [("a", {"base": base, "nested": [lid]}), ("b", {"base": base, "nested": [lid]})],
                select=lambda value: value["nested"][0],
            ).summary["revision_slider"]
        self.assertEqual(slider["stops"][0]["source"]["occurrence"], "/1")
        with patch.object(revisions, "_input_sources", {"a": "source", "b": "source"}):
            slider = revisions.revision_report([("a", base), ("b", base)], select=lambda _: lid).summary[
                "revision_slider"
            ]
        # A selection the saved model does not draw uses the report's own copy.
        self.assertEqual(slider["stops"][0]["source"], None)

    def test_occurrence_names_the_drawn_node_of_the_saved_model(self):
        # Pages draw a saved model as `/0`, `/1` and on: one node per body, sheet and wireframe, in
        # depth-first order of the saved roots. A root that another root places is not a root.
        pair = g.Part.union([g.Part.cuboid(1, 1, 1), g.Part.cuboid(1, 1, 1, g.Location.translation(5, 0, 0))])
        pair.set_name("pair")
        self.assertEqual(len(pair.bodies()), 2)
        target = g.Part.cuboid(2, 1, 1)
        target.set_name("target")
        inner = g.Assembly("inner")
        inner.place(pair)
        inner.place(target, name="wanted")
        outer = g.Assembly("outer")
        outer.place(g.Part.cuboid(3, 1, 1))
        outer.place(inner)
        value = {"loose": g.Part.cuboid(4, 1, 1), "inner": inner, "wanted": outer}
        with patch.object(revisions, "_input_sources", {"a": "source", "b": "source"}):
            slider = revisions.compare(["a", "b"], part=["target", "wanted"], a=outer, b=value).summary[
                "revision_slider"
            ]
            split = revisions.compare(["a", "b"], part="pair", a=outer, b=outer).summary["revision_slider"]
        self.assertEqual(split["stops"][0]["source"], None)
        with tempfile.TemporaryDirectory() as temp:
            for stop, saved in zip(slider["stops"], (outer, value)):
                folder = Path(temp) / stop["key"]
                save_model(folder, saved, {})
                root, _ = read_geometry(folder)
                drawn = []
                pending = [placement.target for placement in reversed(root.placements)]
                while pending:
                    node = pending.pop()
                    if isinstance(node, g.Assembly):
                        pending.extend(placement.target for placement in reversed(node.placements))
                    else:
                        drawn += [node.name()] * (len(node.bodies()) + len(node.sheets()) + len(node.wireframes()))
                self.assertEqual(drawn.count("target"), 1)
                self.assertEqual(stop["source"]["occurrence"], f"/{drawn.index('target')}")
        self.assertEqual([stop["source"]["occurrence"] for stop in slider["stops"]], ["/3", "/4"])

    def test_revision_source_and_measurement_follow_the_placed_bodies(self):
        pair = g.Part.union([g.Part.cuboid(1, 1, 1), g.Part.cuboid(1, 1, 1, g.Location.translation(5, 0, 0))])
        first, second = pair.bodies()
        pair.set_product([first], [], [])
        assembly = g.Assembly("parts")
        assembly.place(pair, bodies=[])
        assembly.place(pair)
        assembly.place(pair, name="selected", bodies=[second])
        hidden = g.Part.cuboid(3, 3, 3)
        value = {"handle": hidden.faces()[0], "selected": assembly}
        with patch.object(revisions, "_input_sources", {"a": "source", "b": "source"}):
            report = revisions.compare(["a", "b"], part="selected", a=value, b=value)
        self.assertEqual(report.summary["revision_slider"]["stops"][0]["source"]["occurrence"], "/1")
        self.assertNotEqual(report.overlays["revision-0/original"].geometry.centre(), pair.centre())
        self.assertAlmostEqual(report.overlays["revision-0/original"].geometry.volume(), 1)

    def test_part_names_per_revision(self):
        before = g.Part.cuboid(1, 1, 1)
        before.set_name("old")
        after = g.Part.cuboid(2, 1, 1)
        after.set_name("new")
        report = revisions.compare(["a", "b"], part=["old", "new"], a={"old": before}, b={"new": after})
        self.assertAlmostEqual(report.summary["revision_slider"]["pairs"][0]["totals"]["net"], 1)
        for part in (["old"], ["old", ""], ["old", 3]):
            with self.assertRaisesRegex(ValueError, "one per revision"):
                revisions.compare(["a", "b"], part=part, a={"old": before}, b={"new": after})

    def test_mesh_measurements_are_structured(self):
        part = g.Part.cuboid(1, 1, 1)
        diff = part.diff(part, method="mesh")
        with patch.object(g.Part, "diff", return_value=diff):
            pair = revisions.compare(["a", "b"], a=part, b=part).summary["revision_slider"]["pairs"][0]
        self.assertEqual(pair["method"], "mesh")
        self.assertEqual(pair["ignored"], diff.ignored())
        self.assertEqual(pair["deviation"], diff.deviation())

    def test_a_region_without_a_part_is_skipped_and_counted(self):
        part = g.Part.cuboid(1, 1, 1)
        good = SimpleNamespace(part=lambda: g.Part.cuboid(1, 1, 1))

        def bad_part():
            raise g.FailedError("part: mesh faces: a void has no unique bounding shell")

        bad = SimpleNamespace(part=bad_part)
        totals = SimpleNamespace(common=lambda: 1.0, removed=lambda: 0.5, added=lambda: 0.5, net=lambda: 0.0)
        diff = SimpleNamespace(
            common=lambda: [good],
            removed=lambda: [bad],
            added=lambda: [good, bad],
            method=lambda: "mesh",
            fallback=lambda: None,
            deviation=lambda: 0.1,
            ignored=lambda: 0,
            totals=lambda: totals,
        )
        with patch.object(g.Part, "diff", return_value=diff):
            report = revisions.compare(["a", "b"], a=part, b=part)
        pair = report.summary["revision_slider"]["pairs"][0]
        self.assertEqual(pair["skipped"], 2)
        self.assertEqual((pair["common"], pair["removed"], pair["added"]), ("pair-0/common", None, "pair-0/added"))
        self.assertNotIn("pair-0/removed", report.overlays)
        self.assertEqual(len(list(report.overlays["pair-0/added"].geometry.iter_placed_parts())), 1)

    def test_named_analysis_publishes_logical_sources_through_cache(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp).resolve()
            (root / "pyproject.toml").write_text(
                '[tool.golf]\nschema=2\ndefault="before"\n'
                '[tool.golf.models.before]\nentry="before:build"\n'
                '[tool.golf.models.after]\nentry="after:build"\ninputs={prerequisite="before"}\n'
                '[tool.golf.analyses.history]\nentry="golf_live_worker.revisions:compare"\n'
                'inputs={before="before", archive="snapshot:baseline", after="after"}\n'
                'params={order=["after", "archive", "before"],labels=["Latest", "Saved", "First"]}\n'
            )
            snapshot = root / "build/snapshots/baseline"
            saved = save_model(snapshot, g.Part.cuboid(2, 2, 2), {})
            saved["kind"] = "snapshot"
            (snapshot / "manifest.json").write_text(json.dumps(saved))
            project = Project(root)
            cwd = Path.cwd()
            try:
                for expected in ("built", "hit"):
                    steps = iter(
                        [
                            ("before", True, False),
                            ("after", True, False),
                            ("snapshot:baseline", True, False),
                            ("history", True, True),
                        ]
                    )

                    def exchange(message):
                        if "event" in message:
                            step = next(steps, None)
                            return (
                                {"target": step[0], "value": step[1], "requested": step[2]}
                                if step
                                else {"complete": True}
                            )
                        if message["operation"] == "build":
                            size = 2 if message["entry"] == "before:build" else 3
                            state = save_model(Path(message["output"]), g.Part.cuboid(size, 2, 2), {})
                            return {
                                "reply": {"fingerprint": state["fingerprint"]},
                                "observed": {
                                    "build_seconds": 0.1,
                                    "write_seconds": 0.01,
                                    "load_seconds": {},
                                    "assets": {},
                                    "sources": {},
                                },
                            }
                        job = root / "job.json"
                        job.write_text(json.dumps(message))
                        return dispatch(project, SimpleNamespace(job=job), exchange)

                    with patch.object(build_graph, "environment", return_value={"editable": [], "build": "test"}):
                        result = build_graph.run_named(project, "analyse", "history", [], None, exchange, "test", 1)
                    self.assertEqual(result["targets"]["history"]["status"], expected)
                    stops = result["result"]["revision_slider"]["stops"]
                    self.assertEqual([stop["key"] for stop in stops], ["after", "archive", "before"])
                    self.assertEqual([stop["label"] for stop in stops], ["Latest", "Saved", "First"])
                    self.assertEqual(
                        [stop["source"]["artifact"] for stop in stops], ["after", "snapshot:baseline", "before"]
                    )
                    self.assertEqual(
                        read_report(project.targets.outputs["history"], result["inputs"])["status"], "complete"
                    )
            finally:
                os.chdir(cwd)

    def test_worker_entry_and_readback(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "pyproject.toml").write_text(
                '[tool.golf]\ndefault = "a"\n[tool.golf.models]\na = "build/a"\nb = "build/b"\n'
            )
            first = g.Part.cuboid(2, 2, 2)
            second = g.Part.cuboid(3, 2, 2)
            a = save_model(root / "build/a", first, {})["fingerprint"]
            b = save_model(root / "build/b", second, {})["fingerprint"]
            project = Project(root)
            result = execute(
                project,
                "analyse",
                "golf_live_worker.revisions:compare",
                ["a=build/a", "b=build/b"],
                ['order=["a","b"]'],
                None,
            )
            stops = result["result"]["revision_slider"]["stops"]
            self.assertEqual([s["source"]["artifact"] for s in stops], ["a", "b"])
            registry = root / ".golf/outputs/build"
            registry.mkdir(parents=True)
            (registry / "explicit-output.json").write_text(json.dumps("build/a"))
            # A configured model takes precedence over the same path recorded by --out.
            registered = execute(
                Project(root),
                "analyse",
                "golf_live_worker.revisions:compare",
                ["a=build/a", "b=build/b"],
                ['order=["a","b"]'],
                None,
            )
            self.assertEqual(
                [s["source"]["artifact"] for s in registered["result"]["revision_slider"]["stops"]],
                ["a", "b"],
            )
            report = read_report(root / "build/reports/golf_live_worker.revisions/compare", {"a": a, "b": b})
            self.assertEqual(report["status"], "complete")
            self.assertIn("pair-0/added", report["overlays"])
            self.assertEqual(
                json.loads((root / "build/reports/golf_live_worker.revisions/compare/report.json").read_text()),
                registered["result"],
            )
