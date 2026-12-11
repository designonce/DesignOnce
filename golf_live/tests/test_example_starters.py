# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import importlib.util
import os
import sys
import tempfile
from pathlib import Path
import unittest


class Box:
    def min(self):
        return [0, 0, 0]

    def max(self):
        return [1, 1, 1]


class Clash:
    def __init__(self, volume):
        self.value = volume

    def regions(self):
        return [self]

    def volume(self):
        return self.value

    def part(self):
        return Part(self.value)

    def method(self):
        return "fixture"

    def uncertainty(self):
        return 0


class Part:
    def __init__(self, value, name="part"):
        self.name_value = name
        self.value = value
        self.calls = []

    def fork(self):
        return Part(self.value, self.name_value)

    def set_name(self, name):
        self.name_value = name

    def name(self):
        return self.name_value

    def bounding_box(self):
        return Box()

    def volume(self):
        return 1

    def area(self):
        return 6

    def faces(self):
        return []

    def overlap(self, other):
        self.calls.append(other)
        return Clash(other.value)


def starter(workflow):
    source = Path(os.environ[f"GOLF_EXAMPLE_{workflow.upper()}"])
    spec = importlib.util.spec_from_file_location(workflow, source)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class StarterTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        python = str(Path(os.environ["GOLF_EXAMPLE_PYTHON"]).resolve())
        sys.path.insert(0, python)
        cls.addClassCleanup(sys.path.remove, python)

    def test_equal_summaries_do_not_reuse_another_pairs_clash(self):
        for workflow in ["review", "spin"]:
            with self.subTest(workflow=workflow):
                geometry, evidence = {}, []
                module = starter(workflow)
                p, q, reread = Part(0), Part(10), Part(20)
                entries = module.overlaps(
                    {"before": {"a": p, "b": q}, "after": {"a": p, "b": reread}}, geometry, evidence, []
                )
                self.assertEqual(p.calls, [q, reread])
                self.assertEqual([entries[0][rev]["volume"] for rev in ["before", "after"]], [10, 20])
                self.assertEqual(evidence[0]["volume"], 20)
                self.assertEqual(geometry[evidence[0]["parts"][0]].value, 20)

    def test_generated_pair_names_avoid_case_file_region_and_pair_collisions(self):
        for workflow in ["review", "spin"]:
            with self.subTest(workflow=workflow):
                geometry, evidence = {}, []
                module = starter(workflow)
                names = ["a-b", "c", "a", "b-c", "CLASH-A-B-C", "clash-a-b-c_2[0]"]
                entries = module.overlaps(
                    {"after": {name: Part(i) for i, name in enumerate(names)}}, geometry, evidence, []
                )
                by_pair = {tuple(entry["between"]): entry for entry in entries}
                self.assertEqual(by_pair[("a-b", "c")]["clash"], "clash-a-b-c_3")
                self.assertEqual(by_pair[("a", "b-c")]["clash"], "clash-a-b-c_4")
                self.assertEqual(len({entry["id"] for entry in entries}), 15)
                self.assertEqual({entry["clash"] for entry in entries}, {item["name"] for item in evidence})
                entries = module.overlaps(
                    {"after": {name: Part(i) for i, name in enumerate(["a/b", "c", "a", "b/c"])}}, {}, [], []
                )
                self.assertEqual(len({entry["id"] for entry in entries}), 6)
                allocated = module.named([Part(0, name) for name in ["Assembly", "bodyA", "delta", "A B", "a_b", "."]])
                self.assertEqual(list(allocated), ["Assembly_2", "bodyA_2", "delta_2", "A B", "a_b_2", "._2"])

    def test_carried_objects_reuse_the_check_but_reread_objects_are_not_checked_for_changes(self):
        for workflow in ["review", "spin"]:
            with self.subTest(workflow=workflow):
                module = starter(workflow)
                p, carried = Part(0), Part(10)
                revisions = {"before": {"a": p, "b": carried}, "after": {"a": p, "b": carried}}
                module.overlaps(revisions, {}, [], [])
                self.assertEqual(p.calls, [carried])

                import golf_py as g

                with tempfile.TemporaryDirectory() as tmp:

                    def write_revision(label, companions):
                        group = g.Assembly("frame")
                        for i, name in enumerate(["plate", *companions]):
                            part = g.Part.cuboid(2, 3, 4, at=g.Location.translation(10 * i, 0, 0))
                            part.set_name(name)
                            group.place(part)
                        path = str(Path(tmp) / (label + ".step"))
                        g.export_step_file(group, path)
                        return path

                    module.before_file = write_revision("before", ["matched", "carried"])
                    module.after_file = write_revision("after", ["matched"])
                    module.review_part = {"before": "plate", "after": "plate"}
                    model = module.build()
                    downloads = {"before": module.before_file, "after": module.after_file}
                    module.before_file = None
                    module.after_file = "edited.step"
                    result = module.analyse(model)
                    difference = result["evidence"]["diffs"][0]
                    self.assertEqual(set(difference["totals"]), {"common", "removed", "added", "net"})
                    self.assertEqual(difference["ignored"], 0)
                    self.assertEqual(difference["deviation"], None)
                    self.assertEqual(result["page"]["downloads"], downloads)
                    self.assertEqual(model["not_checked"], ["matched"])
                    self.assertEqual(len(model["carried"]), 1)
                    self.assertIn("carried", model["carried"][0])


if __name__ == "__main__":
    unittest.main()
