# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Assembly comparisons bind both saved inputs and draw material in each context."""

import gc
import pickle
import tempfile
import unittest
import weakref
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

import golf_py as g

from golf_live_worker.artifact import ModelArtifact, save_model
from golf_live_worker.assembly_comparison import _Overlay, _matrix, _selection, _view, assembly_report, bind_inputs
from golf_live_worker.project import Project, execute
from golf_live_worker.report import _check_comparison, read_report


def pair(width):
    part = g.Part.cuboid(width, 2, 2)
    sub = g.Assembly("sub")
    sub.place(part, location=g.Location.translation(3, 0, 0))
    root = g.Assembly("arm")
    for y in (0, 50):
        root.place(sub, location=g.Location.translation(0, y, width) * g.Location.rotation(0, 0, 90))
    return root


def compare(before, after, overview=False):
    claims = g.PartAssignments()
    claims.match_parts(next(before.iter_unique_parts()), next(after.iter_unique_parts()), local=g.Location.IDENTITY)
    matches = before.compare_parts(after, claims, automatic=False, before_import=g.ImportEvidence(["NotPlaced"]))
    return matches.report(before, after, details=[] if overview else matches.placements())


class AssemblyComparisonTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        (self.root / "pyproject.toml").write_text(
            '[tool.golf]\ndefault = "old"\n[tool.golf.models]\nold = "build/old"\nnew = "build/new"\n'
        )
        self.fingerprints = {}
        self.displays, self.models = {}, {}
        self.catalog = {"before": "old", "after": "new"}
        for role, name in self.catalog.items():
            path = self.root / "build" / name
            self.fingerprints[role] = save_model(path, pair(2 if name == "old" else 3), {})["fingerprint"]
            self.models[role], self.displays[role] = ModelArtifact(path).load_with_display()

    def run_analysis(self, overview):
        project = Project(self.root)
        with patch.object(project, "entry", return_value=compare):
            execute(
                project,
                "analyse",
                "checks:compare",
                ["before=build/old", "after=build/new"],
                [f"overview={str(overview).lower()}"],
                None,
            )
        return self.root / "build/reports/checks/compare"

    def test_report_in_both_contexts(self):
        report = read_report(self.run_analysis(True), self.fingerprints)
        self.assertFalse(report["overlays"])
        self.assertEqual(report["summary"]["assembly_comparison"]["details"], [])
        folder = self.run_analysis(False)
        report = read_report(folder, self.fingerprints)
        data = report["summary"]["assembly_comparison"]
        self.assertEqual(data["schema"], 2)
        self.assertEqual(data["import"]["before"]["warnings"], ["NotPlaced"])
        self.assertEqual(len(data["placements"]), 2)
        self.assertEqual(len(data["details"]), 2)
        overlay = g.import_transfer(report["overlays"]["comparison"]["geometry"]).assembly
        for detail in data["details"]:
            self.assertEqual(detail["status"], "exact")
            self.assertAlmostEqual(detail["totals"]["added"], 4)
            for side, view in detail["views"].items():
                target = self.displays[side].resolve_occurrence(g.OccurrenceRef(**view["replaces"][0]))
                for role in ("common", "added"):
                    (ref,) = view["regions"][role]
                    drawn = overlay.resolve_occurrence(g.OccurrenceRef(**ref))
                    self.assertEqual(drawn.location.position(), target.location.position())
                    self.assertEqual(drawn.location.matrix(), target.location.matrix())
                self.assertEqual(view["regions"]["removed"], [])
        for side in self.fingerprints:
            stale = read_report(folder, {**self.fingerprints, side: "changed"})
            self.assertEqual(stale["stale_inputs"], [side])
            self.assertEqual(stale["overlays"], {})

    def test_cannot_bind_an_unrelated_or_edited_assembly(self):
        with bind_inputs(self.displays, self.fingerprints, lambda: self.catalog):
            with self.assertRaisesRegex(ValueError, "display root"):
                compare(pair(2), self.models["after"])
            self.models["before"].placements[0].location = g.Location.translation(0, 0, 42)
            with self.assertRaisesRegex(ValueError, "changed since loading"):
                compare(**self.models)

    def test_removed_and_added_contexts_use_opposite_frames(self):
        frame = g.Location.translation(20, 30, 40) * g.Location.rotation(10, 20, 30)
        rows = []
        for index, side in enumerate(("before", "after")):
            ref = next(self.models[side].iter_placed_parts()).occurrence_ref
            rows.append(
                SimpleNamespace(
                    row=index,
                    before=() if index else (ref,),
                    after=(ref,) if index else (),
                    translation=None,
                    statuses=["removed" if not index else "added"],
                    confirmed=True,
                    part=None,
                )
            )
        matches = SimpleNamespace(
            frame=SimpleNamespace(transform=frame, source="explicit"),
            automatic=False,
            complete=True,
            issues=[],
            work={},
            before_import=None,
            after_import=None,
            placements=lambda: rows,
            parts=list,
            hypotheses=list,
            unmatched=list,
        )
        with bind_inputs(self.displays, self.fingerprints, lambda: self.catalog):
            report = assembly_report(matches, **self.models, details=[], inputs=("before", "after"))
        data = report.summary["assembly_comparison"]
        self.assertEqual([row["after_to_before"] for row in data["placements"]], [None, None])
        self.assertEqual([row["aligned_by"] for row in data["placements"]], [None, None])
        for side, other, identifier, transform in (
            ("before", "after", "p1", frame),
            ("after", "before", "p0", frame.inverse()),
        ):
            (ref,) = data["contexts"][side]["placements"][identifier]
            use = report.overlays["comparison"].geometry.resolve_occurrence(g.OccurrenceRef(**ref))
            source = next(self.models[other].iter_placed_parts())
            self.assertEqual(use.location.position(), (transform * source.location).position())

    def test_moved_unchanged_part_maps_after_world_to_before_world(self):
        before = pair(2)
        after = pair(2)
        after.placements[0].location = g.Location.translation(20, 0, 0) * after.placements[0].location
        displays, models = {}, {}
        for side, assembly in (("before", before), ("after", after)):
            path = self.root / f"moved-{side}"
            save_model(path, assembly, {})
            models[side], displays[side] = ModelArtifact(path).load_with_display()
        with bind_inputs(displays, self.fingerprints, lambda: self.catalog):
            report = compare(**models, overview=True)
        rows = report.summary["assembly_comparison"]["placements"]
        self.assertEqual(len(rows), 2)
        self.assertEqual(report.summary["assembly_comparison"]["details"], [])
        for row in rows:
            transform = row["after_to_before"]
            self.assertEqual(len(transform), 16)
            old = displays["before"].resolve_occurrence(g.OccurrenceRef(**row["before"]))
            new = displays["after"].resolve_occurrence(g.OccurrenceRef(**row["after"]))
            correction = old.location * new.location.inverse()
            for actual, expected in zip(transform, _matrix(correction), strict=True):
                self.assertAlmostEqual(actual, expected, places=6)
            aligned = correction * new.location
            for point in ((0, 0, 0), (1, 0, 0), (0, 1, 0), (0, 0, 1)):
                for actual, expected in zip(aligned.point(point), old.location.point(point), strict=True):
                    self.assertAlmostEqual(actual, expected, places=6)
            vertex = new.part.vertices()[0].point(new.part)
            for actual, expected in zip(
                aligned.point(vertex),
                old.location.point(old.part.vertices()[0].point(old.part)),
                strict=True,
            ):
                self.assertAlmostEqual(actual, expected, places=6)

    def test_added_part_uses_nearest_matched_placement_in_after_world(self):
        before, after = pair(2), pair(2)
        after.placements[0].location = g.Location.translation(20, 0, 0) * after.placements[0].location
        after.placements[1].location = g.Location.translation(100, 0, 0) * after.placements[1].location
        after.place(g.Part.cuboid(1, 2, 2), location=g.Location.translation(100, 55, 0))
        displays, models = {}, {}
        for side, assembly in (("before", before), ("after", after)):
            path = self.root / f"added-{side}"
            save_model(path, assembly, {})
            models[side], displays[side] = ModelArtifact(path).load_with_display()
        claims = g.PartAssignments()
        claims.match_parts(
            next(models["before"].iter_unique_parts()),
            next(models["after"].iter_unique_parts()),
            local=g.Location.IDENTITY,
        )
        matches = models["before"].compare_parts(models["after"], claims, automatic=False)
        ref = list(models["after"].iter_placed_parts())[-1].occurrence_ref
        added_row = SimpleNamespace(
            row=100, before=(), after=(ref,), translation=None, statuses=["added"], confirmed=True, part=None
        )
        view = SimpleNamespace(
            frame=matches.frame,
            automatic=False,
            complete=True,
            issues=[],
            work={},
            before_import=None,
            after_import=None,
            placements=lambda: [*matches.placements(), added_row],
            parts=list,
            hypotheses=list,
            unmatched=list,
        )
        with bind_inputs(displays, self.fingerprints, lambda: self.catalog):
            report = assembly_report(view, **models, details=[], inputs=("before", "after"))
        data = report.summary["assembly_comparison"]
        matched = [row for row in data["placements"] if row["before"] and row["after"]]
        added = [row for row in data["placements"] if row["relationship"] == "added"]
        self.assertEqual(len(matched), 2)
        self.assertEqual(len(added), 1)
        self.assertEqual([row["aligned_by"] for row in matched], [None, None])
        near = next(
            row
            for row in matched
            if displays["after"].resolve_occurrence(g.OccurrenceRef(**row["after"])).location.position()[0] > 80
        )
        self.assertEqual(added[0]["aligned_by"], near["id"])
        self.assertEqual(added[0]["after_to_before"], near["after_to_before"])
        (ref,) = data["contexts"]["before"]["placements"][added[0]["id"]]
        drawn = report.overlays["comparison"].geometry.resolve_occurrence(g.OccurrenceRef(**ref))
        source = displays["after"].resolve_occurrence(g.OccurrenceRef(**added[0]["after"]))
        expected = g.Location.translation(-100, 0, 0) * source.location
        self.assertEqual(drawn.location.matrix(), expected.matrix())

    def test_changed_details_only_select_changed_matched_parts(self):
        displays, models = {}, {}
        for side, widths in (("before", (2, 3)), ("after", (2, 4))):
            assembly = g.Assembly(side)
            for index, width in enumerate(widths):
                assembly.place(g.Part.cuboid(width, 2, 2), location=g.Location.translation(index * 10, 0, 0))
            path = self.root / f"mixed-{side}"
            save_model(path, assembly, {})
            models[side], displays[side] = ModelArtifact(path).load_with_display()
        claims = g.PartAssignments()
        for old, new in zip(models["before"].iter_unique_parts(), models["after"].iter_unique_parts(), strict=True):
            claims.match_parts(old, new, local=g.Location.IDENTITY)
        matches = models["before"].compare_parts(models["after"], claims, automatic=False)
        with bind_inputs(displays, self.fingerprints, lambda: self.catalog):
            report = matches.report(models["before"], models["after"], details="changed")
            with self.assertRaisesRegex(g.InvalidArgumentError, "details must be placement matches or 'changed'"):
                matches.report(models["before"], models["after"], details="other")
        rows = report.summary["assembly_comparison"]["placements"]
        self.assertEqual([row["detail"] is not None for row in rows], [False, True])
        self.assertEqual(
            [detail["placements"] for detail in report.summary["assembly_comparison"]["details"]], [[rows[1]["id"]]]
        )

    def test_uncertain_and_unfitted_placements_have_no_transform(self):
        a, b = self.models.values()
        claims = g.PartAssignments()
        claims.match_parts(next(a.iter_unique_parts()), next(b.iter_unique_parts()), local=g.Location.IDENTITY)
        matches = a.compare_parts(b, claims, automatic=False)
        original = matches.placements()[0]
        base = dict(
            row=original.row,
            before=original.before,
            after=original.after,
            statuses=original.statuses,
            translation=original.translation,
            angle=original.angle,
            confirmed=original.confirmed,
            local=original.local,
            part=original.part,
            orientation_uncertain=False,
        )
        cases = (
            {"orientation_uncertain": True},
            {"part": SimpleNamespace(row=original.part.row, reasons=[], underconstrained=True)},
            {"local": None},
            {"before": tuple(row.before[0] for row in matches.placements()), "group_transform": None},
            {
                "before": tuple(row.before[0] for row in matches.placements()),
                "group_transform": g.Location.translation(17, 0, 0),
            },
        )
        for changes in cases:
            with self.subTest(changes=changes):
                row = SimpleNamespace(**(base | changes))
                view = SimpleNamespace(
                    frame=matches.frame,
                    automatic=False,
                    complete=True,
                    issues=[],
                    work={},
                    before_import=None,
                    after_import=None,
                    placements=lambda: [row],
                    parts=list,
                    hypotheses=list,
                    unmatched=list,
                )
                with bind_inputs(self.displays, self.fingerprints, lambda: self.catalog):
                    report = assembly_report(view, a, b, [], ("before", "after"))
                transforms = [item["after_to_before"] for item in report.summary["assembly_comparison"]["placements"]]
                expected = _matrix(changes["group_transform"]) if changes.get("group_transform") else None
                self.assertEqual(transforms, [expected] * len(transforms))

    def test_old_comparison_schema_is_refused(self):
        with self.assertRaisesRegex(ValueError, "schema 1 is no longer supported; expected schema 2"):
            _check_comparison({"schema": 1}, {})

    def test_repaired_step_void_remains_a_warning_without_suggesting_data_loss(self):
        part = g.Part.cuboid(10, 10, 10)
        part.cut(g.Part.cuboid(4, 4, 4))
        original = g.Assembly()
        original.place(part)
        data = g.export_step(original)
        flag = data.index(b".F.", data.index(b"ORIENTED_CLOSED_SHELL"))
        imported = g.import_step(data[:flag] + b".T." + data[flag + 3 :])
        evidence = pickle.loads(pickle.dumps(imported.evidence()))
        self.assertEqual(evidence.repairs, 1)
        self.assertEqual(len(evidence.warnings), 1)
        for source in (evidence, imported):
            matches = original.compare_parts(imported.assembly, after_import=source)
            self.assertTrue(matches.complete, matches.issues)
            self.assertIn(evidence.warnings[0], " ".join(matches.issues))
        unknown = g.ImportEvidence(evidence.warnings + ["NotPlaced"], repairs=1)
        self.assertFalse(original.compare_parts(imported.assembly, after_import=unknown).complete)

    def test_deferred_matches_do_not_keep_the_inputs_alive(self):
        def make_comparison():
            a, b = pair(2), pair(3)
            parts = [weakref.ref(next(model.iter_unique_parts())) for model in (a, b)]
            claims = g.PartAssignments()
            claims.match_parts(parts[0](), parts[1](), local=g.Location.IDENTITY)
            matches = a.compare_parts(b, claims, automatic=False)
            return parts, matches, matches.placements()[0]

        parts, matches, row = make_comparison()
        gc.collect()
        self.assertEqual([part() for part in parts], [None, None])
        self.assertEqual(matches.placement(row.row).before, row.before)

    def test_saved_match_and_original_face_queries_across_loads(self):
        a, b = self.models.values()
        source, target = next(a.iter_unique_parts()), next(b.iter_unique_parts())
        known = g.PartAssignments()
        known.match_parts(source, target, local=g.Location.IDENTITY)
        matches = a.compare_parts(b, known, automatic=False)
        row = matches.placements()[0]
        ((left, right, entities),) = row.compare_entities(a, b)
        delta = row.diff(a, b)
        for index in range(2):
            path = self.root / f"saved-{index}"
            save_model(path, (matches, row, entities, a, b, delta), {})
            artifact = ModelArtifact(path)
            self.assertEqual(len(artifact.geometry.restore()[0]), 3)
            matches, row, entities, a, b, delta = artifact.load()
            matches.validate(a, b)
            source = a.resolve_occurrence(left).part
            target = b.resolve_occurrence(right).part
            faces = entities.forward_faces(source.faces())
            self.assertTrue(faces)
            self.assertTrue(all(face in target.faces() for face in faces))
            self.assertEqual(set(delta.common + delta.removed + delta.added), set(delta.part.bodies()))
            sources = [s for region in delta.regions for face in region.faces for s in face.sources]
            self.assertTrue(sources)
            for item in sources:
                assembly, ref = (a, left) if item.side == "before" else (b, right)
                self.assertEqual(item.occurrence_ref, ref)
                self.assertIn(item.face, assembly.resolve_occurrence(item.occurrence_ref).part.faces())
            self.assertAlmostEqual(row.diff(a, b).totals().added(), 4)
        path = self.root / "detached"
        save_model(path, matches, {})
        artifact = ModelArtifact(path)
        self.assertFalse(artifact.geometry.restore()[0])
        detached = artifact.load()
        detached.validate(a, b)
        target.move_by(g.Location.translation(1, 2, 3))
        for index in range(2):
            path = self.root / f"edited-{index}"
            save_model(path, b, {})
            b = ModelArtifact(path).load()
        with self.assertRaises(g.RefreshRequiredError):
            detached.validate(a, b)

    def test_equivalent_body_selections_share_the_cache_key_after_a_merge(self):
        part = g.Part.union([g.Part.cuboid(2, 2, 2), g.Part.cuboid(2, 2, 2, g.Location.translation(6, 0, 0))])
        left, right = part.bodies()
        assembly = g.Assembly()
        assembly.place(part)
        assembly.place(part, bodies=[right, left, right])
        assembly.place(part, bodies=[left])
        assembly.place(part, bodies=[])
        whole, both, one, empty = map(_selection, assembly.iter_placed_parts())
        self.assertEqual(whole, both)
        self.assertNotEqual(whole, one)
        self.assertNotEqual(whole, empty)
        part.fuse(g.Part.cuboid(6, 1, 1, g.Location.translation(3, 0, 0)))
        whole, both, one, empty = map(_selection, assembly.iter_placed_parts())
        self.assertEqual(whole, both)
        self.assertEqual(whole, one)
        self.assertNotEqual(whole, empty)

    def test_empty_detail_does_not_reference_an_absent_overlay(self):
        overlay = _Overlay()
        empty = SimpleNamespace(removed=[], added=[], common=[])
        view = _view(overlay, empty, g.Location.IDENTITY, [])
        self.assertIsNone(view["overlay"])
        self.assertEqual(overlay.finish("after"), {})

    def test_report_applies_mesh_options_to_selected_placements(self):
        a, b = self.models.values()
        claims = g.PartAssignments()
        claims.match_parts(next(a.iter_unique_parts()), next(b.iter_unique_parts()), local=g.Location.IDENTITY)
        matches = a.compare_parts(b, claims, automatic=False)
        with bind_inputs(self.displays, self.fingerprints, lambda: self.catalog):
            report = matches.report(a, b, matches.placements(), method="mesh", chord=0.02, angle=12)
        details = report.summary["assembly_comparison"]["details"]
        self.assertEqual(len(details), 2)
        for detail in details:
            self.assertEqual(detail["method"], "mesh")
            self.assertAlmostEqual(detail["chord"], 0.02)
        self.assertEqual(len(list(report.overlays["comparison"].geometry.iter_unique_parts())), 1)

    def test_materialisation_is_shared_across_uses_and_views(self):
        with bind_inputs(self.displays, self.fingerprints, lambda: self.catalog):
            report = compare(**self.models)
        assembly = report.overlays["comparison"].geometry
        self.assertEqual(len(list(assembly.iter_unique_parts())), 1)
        self.assertEqual(len(list(assembly.iter_placed_parts())), 8)
        loaded = g.import_transfer(g.export_transfer(assembly)).assembly
        self.assertEqual(len(list(loaded.iter_unique_parts())), 1)
        self.assertEqual(len(list(loaded.iter_placed_parts())), 8)

    def test_failure_and_mesh_fallback_leave_other_details_intact(self):
        assemblies = {}
        displays = {}
        for name in self.catalog:
            assembly = g.Assembly(name)
            for width in (2, 3, 4):
                assembly.place(g.Part.cuboid(width, 5, 6), location=g.Location.translation(0, width * 10, 0))
            display = g.Assembly()
            display.place(assembly)
            assemblies[name] = assembly
            displays[name] = display
        a, b = assemblies.values()
        claims = g.PartAssignments()
        for left, right in zip(a.iter_unique_parts(), b.iter_unique_parts(), strict=True):
            claims.match_parts(left, right, local=g.Location.IDENTITY)
        result = a.compare_parts(b, claims, automatic=False)
        rows = result.placements()

        def detail(row, before, after):
            if row.row == 2:
                raise g.FailedError("failed partition")
            delta = row.diff(before, after)
            if row.row == 0:
                return delta
            values = {
                name: getattr(delta, name)
                for name in (
                    "part",
                    "removed",
                    "common",
                    "added",
                    "totals",
                    "volumes",
                    "balance",
                    "overlap",
                    "chord",
                    "ignored",
                    "unmaterialised",
                )
            }
            regions = [SimpleNamespace(unattributed=3, unattributed_reasons=["source lookup failed"])]
            return SimpleNamespace(**values, regions=regions, method="mesh", deviation=0.03, fallback="exact failed")

        class Request:
            def __init__(self, row):
                self.record = row

            def __getattr__(self, name):
                return getattr(self.record, name)

            def diff(self, before, after, **options):
                return detail(self.record, before, after)

        requests = [Request(row) for row in rows]
        view = SimpleNamespace(
            frame=result.frame,
            automatic=False,
            complete=True,
            issues=[],
            work={},
            before_import=None,
            after_import=None,
            placements=lambda: requests,
            parts=result.parts,
            hypotheses=result.hypotheses,
            unmatched=result.unmatched,
        )
        with bind_inputs(displays, self.fingerprints, lambda: self.catalog):
            report = assembly_report(view, a, b, requests, ("before", "after"))
        data = report.summary["assembly_comparison"]
        exact, mesh, failed = data["details"]
        self.assertEqual(exact["status"], "exact")
        self.assertGreater(exact["totals"]["common"], 0)
        self.assertEqual(mesh["status"], "mesh")
        self.assertEqual(mesh["deviation"], 0.03)
        self.assertEqual(mesh["unattributed"], 3)
        self.assertEqual(mesh["unattributed_reasons"], ["source lookup failed"])
        self.assertTrue(mesh["views"])
        self.assertEqual(mesh["fallback"], "exact failed")
        self.assertEqual(failed["status"], "failed")
        self.assertIn("failed partition", failed["error"])
        self.assertIsNone(failed["totals"])
        self.assertFalse(failed["views"])
        self.assertEqual(len(data["placements"]), 3)
        self.assertEqual(len(data["issues"]), 2)
