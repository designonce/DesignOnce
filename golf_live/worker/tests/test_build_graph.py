# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import contextlib
import json
import os
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

import golf_py

from golf_live_worker.artifact import _locked, save_model
from golf_live_worker.build_graph import Request
from golf_live_worker.build_store import cache, generation, manifest, payload, retention
from golf_live_worker.project import Project, dispatch, execute


class PublishOnLoad:
    def __init__(self, operation, folder):
        self.operation = operation
        self.folder = str(folder)

    def __reduce__(self):
        from golf_live_worker.report import Publication

        if self.operation == "report":
            return Publication, (self.folder, {"inputs": {}})
        return save_model, (self.folder, {}, {})


class BuildGraph(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        (self.root / "pyproject.toml").write_text(
            '[tool.golf]\nschema=2\ndefault="machine"\n'
            '[tool.golf.models.bracket]\nentry="bracket:build"\n'
            '[tool.golf.models.machine]\nentry="machine:build"\ninputs={bracket="bracket"}\n'
            '[tool.golf.models.line]\nentry="line:build"\ninputs={machine="machine"}\n'
            '[tool.golf.analyses.volume]\nentry="volume:analyse"\ninputs={machine="machine"}\n'
        )
        self.project = Project(self.root)
        self.scratch = self.root / ".golf/request"
        self.scratch.mkdir(parents=True)

    def request(self, run=None):
        def execute(job):
            part = golf_py.Part.cuboid(1, 2, 3)
            state = save_model(Path(job["output"]), part, {"command": job["command"], "inputs": {}})
            return {
                "reply": {"fingerprint": state["fingerprint"]},
                "observed": {
                    "build_seconds": 0.5,
                    "write_seconds": 0.01,
                    "load_seconds": {},
                    "assets": {},
                    "sources": {},
                },
            }

        return Request(self.project, self.scratch, run or execute, {"editable": [], "build": "test"})

    def test_pruned_child_validates_a_retained_parent_without_a_worker(self):
        request = self.request()
        request.resolve("bracket", True)
        model = request.resolve("machine", True, requested=True)
        bracket = self.project.targets.outputs["bracket"]
        with _locked(bracket, shared=True):
            self.assertIn("active", cache(self.project, True)["targets"]["bracket"]["retention"])
        cache(self.project, True)
        self.assertFalse(payload(bracket, manifest(bracket)).exists())
        request = self.request(lambda job: self.fail(job["command"]))
        request.resolve("bracket", False)
        reused = request.resolve("machine", True, requested=True)
        self.assertEqual(reused["fingerprint"], model["fingerprint"])
        self.assertEqual(request.trace["machine"]["status"], "hit")

    def test_an_explicit_request_promotes_a_retained_intermediate(self):
        self.request().resolve("bracket", True)
        request = self.request(lambda job: self.fail(job["command"]))
        reused = request.resolve("bracket", True, requested=True)
        cache(self.project, True)
        folder = self.project.targets.outputs["bracket"]
        state = manifest(folder)
        self.assertEqual(state["fingerprint"], reused["fingerprint"])
        self.assertTrue(payload(folder, state).exists())

    def test_publication_fails_if_a_transitive_prerequisite_changes(self):
        request = self.request()
        request.resolve("bracket", True)
        folder = self.project.targets.outputs["bracket"]
        before = generation(manifest(folder))
        cache(self.project, True)
        self.assertNotEqual(before, generation(manifest(folder)))
        with self.assertRaisesRegex(ValueError, "publication changed"):
            request.resolve("machine", True, requested=True)
        self.assertFalse((self.project.targets.outputs["machine"] / "manifest.json").exists())

    def test_transitive_prune_after_staging_refuses_to_commit_the_parent(self):
        from golf_live_worker import build_graph

        request = self.request()
        request.resolve("bracket", True)
        request.resolve("machine", True)
        stage = build_graph.publish_pickle

        def prune_after_staging(*args):
            stage(*args)
            cache(self.project, True)

        with patch.object(build_graph, "publish_pickle", prune_after_staging):
            with self.assertRaisesRegex(ValueError, "publication changed"):
                request.resolve("line", True, requested=True)
        self.assertFalse((self.project.targets.outputs["line"] / "manifest.json").exists())

        self.assertEqual(list((self.project.targets.outputs["line"] / "payloads").iterdir()), [])

    def test_recovers_interrupted_first_publish_and_preserves_foreign_manifests(self):
        folder = self.project.targets.outputs["bracket"]
        folder.mkdir(parents=True)
        staged = folder / (".golf-write-" + "a" * 32)
        staged.write_bytes(b"incomplete manifest")
        self.request().resolve("bracket", True)
        self.assertFalse(staged.exists())
        foreign = json.dumps({"schema": 3, "payloads": {"invoice": "abc"}}).encode()
        (folder / "manifest.json").write_bytes(foreign)
        with self.assertRaisesRegex(ValueError, "foreign manifest"):
            self.request().resolve("bracket", True)
        self.assertEqual((folder / "manifest.json").read_bytes(), foreign)

    def test_a_later_prune_cannot_revoke_a_successful_report(self):
        from golf_live_worker import build_graph
        from golf_live_worker.report import Publication, read_report

        outputs = self.project.targets.outputs
        for expect in ("built", "hit"):
            ordered = iter([("bracket", False), ("machine", False), ("volume", True)])

            def exchange(message):
                if "event" in message:
                    step = next(ordered, None)
                    if step:
                        return {"target": step[0], "value": step[1], "requested": step[1]}
                    cache(self.project, True)
                    return {"complete": True}
                if message["operation"] == "build":
                    return self.request().run(message)
                provenance = {"command": message["command"], "inputs": {}, "input_paths": {}}
                result = Publication(Path(message["output"]), provenance).publish({"volume": 6})
                return {"reply": result, "observed": {"load_seconds": {}, "build_seconds": 0.1}}

            with patch.object(build_graph, "environment", return_value={"editable": []}):
                result = build_graph.run_named(self.project, "analyse", "volume", [], None, exchange, "test", 1)
            self.assertEqual(result["targets"]["volume"]["status"], expect)
            current = read_report(outputs["volume"], {})
            self.assertEqual((current["status"], current["summary"]), ("complete", {"volume": 6}))

    def test_commit_lock_covers_final_manifest_swap(self):
        from golf_live_worker import build_graph

        request = self.request()
        request.resolve("bracket", True)
        swap = build_graph._replace
        locked = []

        def observe_swap(path, data):
            if path == self.project.targets.outputs["machine"] / "manifest.json":
                with self.assertRaises(BlockingIOError):
                    with _locked(request.commit_dir, name="project-commit", blocking=False):
                        pass
                locked.append(path)
            swap(path, data)

        with patch.object(build_graph, "_replace", observe_swap):
            request.resolve("machine", True, requested=True)
        self.assertEqual(locked, [self.project.targets.outputs["machine"] / "manifest.json"])
        cache(self.project, True)
        self.assertTrue(
            payload(
                self.project.targets.outputs["machine"], manifest(self.project.targets.outputs["machine"])
            ).is_file()
        )

    def test_rechecks_a_shared_target_after_waiting_for_its_builder(self):
        from golf_live_worker import build_graph

        request = self.request(lambda job: self.fail("duplicate execution"))
        other = self.request()
        pending = True

        @contextlib.contextmanager
        def concurrent_lock(folder, **options):
            nonlocal pending
            if folder.name == "execution" and pending:
                pending = False
                other.resolve("bracket", True)
            with _locked(folder, **options):
                yield

        with patch.object(build_graph, "_locked", concurrent_lock):
            result = request.resolve("bracket", True)
        self.assertEqual(request.trace["bracket"]["status"], "hit")
        self.assertTrue(result["path"].is_dir())

    def test_locked_stable_summary_keeps_last_good_report_and_failed_status(self):
        from golf_live_worker import build_graph
        from golf_live_worker.report import Publication, read_report

        output = self.project.targets.outputs["volume"]
        provenance = {"command": "golf analyse volume", "inputs": {}}
        Publication(output, provenance).publish("old")
        request = self.request()
        request.attempt = Publication(output, provenance)
        request.guards[output] = generation(manifest(output))
        stage = self.scratch / "staged"
        reply = Publication(stage, provenance).publish("new")
        replace = build_graph._replace

        def locked(path, data):
            if path == output / "report.json":
                raise PermissionError("summary is open")
            replace(path, data)

        with patch.object(build_graph, "_replace", locked):
            with self.assertRaisesRegex(PermissionError, "summary is open") as failure:
                request.publish(
                    "volume", stage, {"policy": True, "inputs": {}}, True, {"load_seconds": {}}, None, reply
                )
            request.attempt.fail(failure.exception)
        report = read_report(output, {})
        self.assertEqual((report["summary"], report["status"]), ("old", "failed"))
        self.assertEqual(json.loads((output / "report.json").read_bytes()), "old")
        self.assertFalse((output / ".summary-pending").exists())

    def test_snapshot_requires_its_original_python_envelope(self):
        name = "baseline"
        folder = self.project.targets.snapshots / name
        state = save_model(folder, golf_py.Part.cuboid(1, 1, 1), {"command": "golf build bracket"})
        state.update(kind="snapshot", python_version=[3, 1])
        (folder / "manifest.json").write_text(json.dumps(state))
        with self.assertRaisesRegex(ValueError, r"snapshot:baseline requires Python 3\.1 and pickle protocol"):
            self.request().resolve("snapshot:" + name, False)
        self.assertTrue(payload(folder, state).exists())

    def test_prune_reclaims_staging_left_before_first_model_commit(self):
        folder = self.project.targets.outputs["bracket"]
        directory = folder / "payloads"
        directory.mkdir(parents=True)
        orphan = directory / ("a" * 64 + ".pickle")
        orphan.write_bytes(b"staged")
        cache(self.project, True)
        self.assertFalse(orphan.exists())

    def test_auto_uses_time_spent_in_this_target(self):
        quick = {"build_seconds": 0.09, "write_seconds": 0.01}
        slow = {"build_seconds": 1.0, "write_seconds": 0.01}
        self.assertFalse(retention("auto", quick, 4, False)[0])
        self.assertTrue(retention("auto", slow, 4, False)[0])
        self.assertFalse(retention("auto", slow, 256 * 1024**2, False)[0])
        self.assertTrue(retention("auto", quick, 256 * 1024**2, True)[0])

    def _run_with_size(self, sizes, *, compare=False, send=None):
        def execute_job(job):
            w, d, h = sizes[job["target"]]
            part = golf_py.Part.cuboid(w, d, h)
            state = save_model(Path(job["output"]), part, {"command": job["command"], "inputs": {}})
            return {
                "reply": {"fingerprint": state["fingerprint"]},
                "observed": {
                    "build_seconds": 0.5,
                    "write_seconds": 0.01,
                    "load_seconds": {},
                    "assets": {},
                    "sources": {},
                },
            }

        return Request(
            self.project,
            self.scratch,
            execute_job,
            {"editable": [], "build": "test"},
            compare=compare,
            send=send,
        )

    def test_compare_snapshot_requires_retained_prior_and_new_with_different_fingerprints(self):
        # First build has no prior -> no snapshot.
        sent = []
        first = self._run_with_size({"bracket": (1, 2, 3)}, compare=True, send=sent.append)
        r1 = first.resolve("bracket", True, requested=True)
        self.assertEqual(sent, [])
        self.assertNotIn("snapshot", first.trace["bracket"])
        self.assertFalse((self.root / ".golf/compare").exists())

        # Equal fingerprint rebuild (force via volatile policy, copying exact prior staged output)
        # -> no snapshot.
        self.project.targets.specs["bracket"]["cache"] = "volatile"
        sent.clear()
        bracket_folder = self.project.targets.outputs["bracket"]
        prior_manifest = manifest(bracket_folder)
        prior_pickle = payload(bracket_folder, prior_manifest).read_bytes()

        def replay_same(job):
            out = Path(job["output"])
            (out / "payloads").mkdir(parents=True, exist_ok=True)
            (out / "payloads" / f"{prior_manifest['fingerprint']}.pickle").write_bytes(prior_pickle)
            (out / "manifest.json").write_text(json.dumps(prior_manifest))
            return {
                "reply": {"fingerprint": prior_manifest["fingerprint"]},
                "observed": {
                    "build_seconds": 0.5,
                    "write_seconds": 0.01,
                    "load_seconds": {},
                    "assets": {},
                    "sources": {},
                },
            }

        same = Request(
            self.project,
            self.scratch,
            replay_same,
            {"editable": [], "build": "test"},
            compare=True,
            send=sent.append,
        )
        same.resolve("bracket", True, requested=True)
        self.assertEqual(sent, [])
        self.assertNotIn("snapshot", same.trace["bracket"])
        self.assertFalse((self.root / ".golf/compare").exists())

        # Different fingerprint with both retained -> writes snapshot and sends `published`.
        sent.clear()
        changed = self._run_with_size({"bracket": (4, 2, 3)}, compare=True, send=sent.append)
        r2 = changed.resolve("bracket", True, requested=True)
        self.assertNotEqual(r1["fingerprint"], r2["fingerprint"])
        self.assertEqual(len(sent), 1)
        pub = sent[0]["published"]
        self.assertEqual(pub["target"], "bracket")
        self.assertEqual(pub["prior"], r1["fingerprint"])
        self.assertEqual(pub["fingerprint"], r2["fingerprint"])
        snap_id = pub["snapshot"]
        self.assertEqual(changed.trace["bracket"]["snapshot"], snap_id)
        self.assertEqual(changed.trace["bracket"]["fingerprint"], r2["fingerprint"])
        snap_dir = self.root / ".golf/compare" / snap_id
        self.assertTrue((snap_dir / "old/manifest.json").is_file())
        self.assertTrue((snap_dir / "old/.lock").is_file())
        self.assertTrue((snap_dir / "old/payloads" / f"{r1['fingerprint']}.pickle").is_file())
        self.assertTrue((snap_dir / "new/manifest.json").is_file())
        self.assertTrue((snap_dir / "new/.lock").is_file())
        self.assertTrue((snap_dir / "new/payloads" / f"{r2['fingerprint']}.pickle").is_file())

        # Without compare=True -> no snapshot and no message.
        sent.clear()
        no_compare = self._run_with_size({"bracket": (5, 2, 3)}, compare=False, send=sent.append)
        no_compare.resolve("bracket", True, requested=True)
        self.assertEqual(sent, [])
        self.assertNotIn("snapshot", no_compare.trace["bracket"])

        # Non-retained new value (cache = False, not requested) -> no snapshot.
        self.project.targets.specs["bracket"]["cache"] = False
        bracket_folder = self.project.targets.outputs["bracket"]
        prior_state = manifest(bracket_folder)
        prior_state["build_record"]["requested"] = False
        (bracket_folder / "manifest.json").write_text(json.dumps(prior_state))
        sent.clear()
        unretained_new = self._run_with_size({"bracket": (6, 2, 3)}, compare=True, send=sent.append)
        unretained_new.resolve("bracket", True, requested=False)
        self.assertEqual(sent, [])
        self.assertNotIn("snapshot", unretained_new.trace["bracket"])

        # Prior is now unretained -> rebuilding as retained produces no snapshot.
        self.project.targets.specs["bracket"]["cache"] = True
        sent.clear()
        unretained_prior = self._run_with_size({"bracket": (7, 2, 3)}, compare=True, send=sent.append)
        unretained_prior.resolve("bracket", True, requested=True)
        self.assertEqual(sent, [])
        self.assertNotIn("snapshot", unretained_prior.trace["bracket"])

    def test_failed_compare_snapshot_still_publishes_and_reports_reason(self):
        from golf_live_worker import build_graph

        self._run_with_size({"bracket": (1, 2, 3)}, compare=True).resolve("bracket", True, requested=True)
        self.project.targets.specs["bracket"]["cache"] = "volatile"
        sent = []
        req = self._run_with_size({"bracket": (9, 2, 3)}, compare=True, send=sent.append)
        real_link = build_graph.link

        def fail_snapshot_link(source, destination):
            if ".golf/compare/" in destination.as_posix():
                raise OSError("disk full")
            return real_link(source, destination)

        with patch.object(build_graph, "link", fail_snapshot_link):
            result = req.resolve("bracket", True, requested=True)
        self.assertEqual(manifest(self.project.targets.outputs["bracket"])["fingerprint"], result["fingerprint"])
        self.assertEqual(len(sent), 1)
        pub = sent[0]["published"]
        self.assertEqual(pub["target"], "bracket")
        self.assertNotIn("snapshot", pub)
        self.assertIn("disk full", pub["reason"])
        self.assertIn("disk full", req.trace["bracket"]["snapshot_error"])
        # Partial staging directory was cleaned up.
        compare_dir = self.root / ".golf/compare"
        self.assertEqual(list(compare_dir.iterdir()) if compare_dir.exists() else [], [])

    def test_published_sent_once_on_resolved_and_replacement_graph_branches(self):
        from golf_live_worker import build_graph

        # Build bracket and machine initially so both have retained priors.
        init = self._run_with_size({"bracket": (1, 2, 3), "machine": (2, 2, 3)}, compare=False)
        init.resolve("bracket", True)
        init.resolve("machine", True, requested=True)
        cache(self.project, True)
        self.project.targets.specs["machine"]["cache"] = "volatile"

        # Case 1: normal `resolved` branch via run_named.
        sent = []
        executions = []

        def run_graph(sizes):
            events_seen = []

            def make_schedule():
                steps = [
                    {"target": "bracket", "value": False, "requested": False},
                    {"target": "machine", "value": True, "requested": True},
                ]
                idx = 0

                def exchange(msg):
                    nonlocal idx
                    if "event" in msg:
                        events_seen.append(msg["event"])
                        if msg["event"] == "need":
                            return {"target": msg["targets"][0], "value": True, "requested": False}
                        if msg["event"] == "graph" and len(events_seen) > 1:
                            steps.clear()
                            steps.extend(
                                [
                                    {"target": "bracket", "value": True, "requested": False},
                                    {"target": "machine", "value": True, "requested": True},
                                ]
                            )
                            idx = 0
                        if idx < len(steps):
                            step = steps[idx]
                            idx += 1
                            return step
                        return {"complete": True}
                    executions.append(msg["target"])
                    w, d, h = sizes[msg["target"]]
                    part = golf_py.Part.cuboid(w, d, h)
                    state = save_model(Path(msg["output"]), part, {"command": msg["command"], "inputs": {}})
                    return {
                        "reply": {"fingerprint": state["fingerprint"]},
                        "observed": {
                            "build_seconds": 0.5,
                            "write_seconds": 0.01,
                            "load_seconds": {},
                            "assets": {},
                            "sources": {},
                        },
                    }

                return exchange

            with patch.object(build_graph, "environment", return_value={"editable": []}):
                result = build_graph.run_named(
                    self.project,
                    "build",
                    "machine",
                    [],
                    None,
                    make_schedule(),
                    "test",
                    1,
                    compare=True,
                    send=sent.append,
                )
            return result, events_seen

        result, events_seen = run_graph({"bracket": (1, 2, 3), "machine": (3, 2, 3)})
        self.assertIn("resolved", events_seen)
        self.assertEqual([m["published"]["target"] for m in sent], ["machine"])
        self.assertIn("snapshot", result["targets"]["machine"])

        # Case 2: replacement `graph` branch when a pruned intermediate rebuilds with a new fingerprint.
        self.project.targets.specs["bracket"]["cache"] = True
        self.project.targets.specs["machine"]["cache"] = True
        self.project.targets.specs["line"]["cache"] = "volatile"
        self.project.targets.specs["line"]["inputs"] = {"machine": "machine", "bracket": "bracket"}
        prep = self._run_with_size({"bracket": (1, 2, 3), "machine": (3, 2, 3), "line": (4, 2, 3)}, compare=False)
        prep.resolve("bracket", True)
        prep.resolve("machine", True, requested=True)
        prep.resolve("line", True, requested=True)
        # Prune bracket (non-requested); machine and line stay retained because requested=True.
        cache(self.project, True)
        sent.clear()
        executions.clear()
        events_seen2 = []
        plan_steps = [
            {"target": "bracket", "value": False, "requested": False},
            {"target": "machine", "value": False, "requested": False},
            {"target": "line", "value": True, "requested": True},
        ]
        step_idx = 0
        rebuilt_graph = False

        def exchange_replacement(msg):
            nonlocal step_idx, rebuilt_graph
            if "event" in msg:
                events_seen2.append(msg["event"])
                if msg["event"] == "need":
                    # Resolve missing inputs in reverse order so bracket (pruned) runs and
                    # changes fingerprint, triggering forget_consumers -> replacement graph.
                    return {"target": "bracket", "value": True, "requested": False}
                if msg["event"] == "graph" and len(events_seen2) > 1:
                    rebuilt_graph = True
                    plan_steps.clear()
                    plan_steps.extend(
                        [
                            {"target": "bracket", "value": True, "requested": False},
                            {"target": "machine", "value": True, "requested": False},
                            {"target": "line", "value": True, "requested": True},
                        ]
                    )
                    step_idx = 0
                if step_idx < len(plan_steps):
                    s = plan_steps[step_idx]
                    step_idx += 1
                    return s
                return {"complete": True}
            executions.append(msg["target"])
            sizes = {"bracket": (8, 2, 3), "machine": (9, 2, 3), "line": (10, 2, 3)}
            w, d, h = sizes[msg["target"]]
            part = golf_py.Part.cuboid(w, d, h)
            state = save_model(Path(msg["output"]), part, {"command": msg["command"], "inputs": {}})
            return {
                "reply": {"fingerprint": state["fingerprint"]},
                "observed": {
                    "build_seconds": 0.5,
                    "write_seconds": 0.01,
                    "load_seconds": {},
                    "assets": {},
                    "sources": {},
                },
            }

        with patch.object(build_graph, "environment", return_value={"editable": [], "build": "test"}):
            result2 = build_graph.run_named(
                self.project,
                "build",
                "line",
                [],
                None,
                exchange_replacement,
                "test",
                1,
                compare=True,
                send=sent.append,
            )
        self.assertTrue(rebuilt_graph, f"expected replacement graph event, got {events_seen2}")
        self.assertEqual(executions.count("bracket"), 1)
        self.assertEqual(executions.count("machine"), 1)
        self.assertEqual(executions.count("line"), 1)
        pub_targets = [m["published"]["target"] for m in sent]
        self.assertEqual(pub_targets, ["machine", "line"])
        self.assertIn("snapshot", result2["targets"]["machine"])
        self.assertIn("snapshot", result2["targets"]["line"])


class EntryArguments(unittest.TestCase):
    """`golf build module:function` builds the configured target with that entry, if one has it."""

    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        (self.root / "pyproject.toml").write_text(
            '[tool.golf]\nschema=2\ndefault="bracket"\n'
            '[tool.golf.models.bracket]\nentry="bracket:build"\n'
            '[tool.golf.models.plate]\nentry="plate:build"\nparams={thickness=4}\n'
            '[tool.golf.models.plate-thick]\nentry="plate:build"\nparams={thickness=8}\n'
            '[tool.golf.analyses.volume]\nentry="volume:analyse"\ninputs={bracket="bracket"}\n'
        )
        self.project = Project(self.root)

    def dispatch(self, command, entry, model=(), param=(), out=None):
        args = SimpleNamespace(
            job=None,
            command=command,
            entry=entry,
            model=list(model),
            param=list(param),
            out=out,
            runtime_build="test",
            runtime_protocol="1",
        )
        with (
            patch("golf_live_worker.build_graph.run_named", return_value="named") as named,
            patch("golf_live_worker.project.execute", return_value="one-off") as one_off,
        ):
            result = dispatch(self.project, args, None)
        return result, named, one_off

    def test_scratch_uses_saved_inputs_without_publishing(self):
        self.addCleanup(os.chdir, Path.cwd())
        source = self.root / "src" / "probe.py"
        source.parent.mkdir()
        source.write_text(
            "from golf_live_worker.report import Report, Overlay\n"
            "def inspect(model, scale=1):\n"
            "    return Report({'volume': model.volume() * scale})\n"
            "def private(model):\n"
            "    return Report({'volume': 1}, private={'secret': 2})\n"
            "def overlay(model):\n"
            "    return Report({'volume': 1}, {'part': Overlay(model)})\n"
            "def broken(model):\n"
            "    raise ValueError('probe failed')\n"
        )
        saved = self.root / "build" / "bracket"
        state = save_model(saved, golf_py.Part.cuboid(1, 2, 3), {"command": "build", "inputs": {}})
        result = execute(self.project, "scratch", "src/probe.py:inspect", ["build/bracket"], ["scale=2"], None)
        self.assertEqual(result, {"summary": {"volume": 12.0}, "inputs": {"model": state["fingerprint"]}})
        self.assertFalse((self.root / "build/reports").exists())
        self.assertFalse((self.root / ".golf/outputs/analyse").exists())
        for name, message in [("private", "private payloads"), ("overlay", "overlays"), ("broken", "probe failed")]:
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, message):
                execute(self.project, "scratch", f"src/probe.py:{name}", ["build/bracket"], [], None)
        with self.assertRaisesRegex(ValueError, "Cannot load"):
            execute(self.project, "scratch", "src/probe.py:inspect", ["build/missing"], [], None)
        with self.assertRaisesRegex(ValueError, "requires --model"):
            execute(self.project, "scratch", "src/probe.py:inspect", [], [], None)
        with self.assertRaisesRegex(ValueError, "cannot be used with --out"):
            execute(self.project, "scratch", "src/probe.py:inspect", ["build/bracket"], [], "build/other")
        self.assertFalse((self.root / "build/reports").exists())

    def test_scratch_blocks_publication_during_import_call_and_unpickle(self):
        from golf_live_worker import scratch

        self.addCleanup(os.chdir, Path.cwd())
        saved = self.root / "build/bracket"
        for operation, action in (("report", "publish a report"), ("model", "save a model")):
            for phase in ("import", "call", "unpickle", "caught"):
                with self.subTest(operation=operation, phase=phase):
                    escaped = self.root / f"escaped-{operation}-{phase}"
                    source = self.root / f"guard_{operation}_{phase}.py"
                    statement = (
                        f"Publication({str(escaped)!r}, {{'inputs': {{}}}})"
                        if operation == "report"
                        else f"save_model({str(escaped)!r}, {{}}, {{}})"
                    )
                    imports = "from golf_live_worker.report import Publication\nfrom golf_live_worker.artifact import save_model\n"
                    if phase == "import":
                        body = statement + "\ndef check(model): return {}\n"
                    elif phase == "caught":
                        body = (
                            "def check(model):\n    try:\n        "
                            + statement
                            + "\n    except ValueError:\n        return {'blocked': True}\n"
                        )
                    elif phase == "call":
                        body = "def check(model):\n    " + statement + "\n    return {}\n"
                    else:
                        body = "def check(model): return {}\n"
                    source.write_text(imports + body)
                    value = PublishOnLoad(operation, escaped) if phase == "unpickle" else {}
                    save_model(saved, value, {})
                    with patch.dict(os.environ, {}, clear=False):
                        os.environ.pop("GOLF_SCRATCH", None)
                        if phase == "caught":
                            self.assertEqual(
                                execute(self.project, "scratch", f"{source.name}:check", [str(saved)], [], None)[
                                    "summary"
                                ],
                                {"blocked": True},
                            )
                        else:
                            with self.assertRaisesRegex(ValueError, f"A scratch analysis cannot {action}"):
                                execute(self.project, "scratch", f"{source.name}:check", [str(saved)], [], None)
                        self.assertNotIn("GOLF_SCRATCH", os.environ)
                        scratch.check("publish a report")
                    self.assertFalse(escaped.exists())
                    save_model(saved, {}, {})
                    with patch.object(self.project, "entry", return_value=lambda model: {"ordinary": True}):
                        result = execute(
                            self.project,
                            "analyse",
                            "ordinary:check",
                            [str(saved)],
                            [],
                            f"build/ordinary-{operation}-{phase}",
                        )
                    self.assertEqual(result["result"], {"ordinary": True})

    def test_scratch_freezes_inputs_but_builds_edit_their_own_copy(self):
        self.addCleanup(os.chdir, Path.cwd())
        saved = self.root / "build/bracket"
        save_model(saved, golf_py.Part.cuboid(1, 2, 3), {})

        def edit(model):
            model.set_name("edited")
            return model

        with patch.object(self.project, "entry", return_value=edit):
            with self.assertRaisesRegex(Exception, "read.only|frozen"):
                execute(self.project, "scratch", "edit:build", [str(saved)], [], None)
            result = execute(self.project, "build", "edit:build", [str(saved)], [], "build/edit")
        self.assertEqual(self.project.load_model(result["model"]).load().name(), "edited")
        self.assertIsNone(self.project.load_model(saved).load().name())

    def test_named_scratch_reads_saved_models_snapshots_and_toml_params(self):
        self.addCleanup(os.chdir, Path.cwd())
        targets = self.project.targets
        targets.specs["volume"].update(
            inputs={"bracket": "bracket", "before": "snapshot:base"},
            params={"scale": 2, "label": "saved"},
        )
        state = save_model(targets.outputs["bracket"], golf_py.Part.cuboid(1, 2, 3), {})
        baseline = save_model(targets.snapshots / "base", golf_py.Part.cuboid(2, 2, 3), {})
        args = SimpleNamespace(job=None, command="scratch", entry="volume", model=[], param=[], out=None)
        with (
            patch.object(
                self.project,
                "entry",
                return_value=lambda bracket, before, scale, label: {
                    "volume": scale * bracket.volume(),
                    "before": before.volume(),
                    "label": label,
                },
            ),
            patch("golf_live_worker.build_graph.run_named", side_effect=AssertionError("builder ran")),
            patch.object(Request, "resolve", side_effect=AssertionError("resolved a builder")),
        ):
            result = dispatch(self.project, args, lambda _: self.fail("builder ran"))
        self.assertEqual(
            result,
            {
                "summary": {"volume": 12.0, "before": 12.0, "label": "saved"},
                "inputs": {"bracket": state["fingerprint"], "before": baseline["fingerprint"]},
            },
        )
        self.assertFalse((self.root / "build/reports").exists())
        self.assertFalse((self.root / ".golf/outputs").exists())

    def test_named_scratch_zero_inputs_and_refusals(self):
        self.addCleanup(os.chdir, Path.cwd())
        targets = self.project.targets
        targets.specs["volume"]["inputs"] = {}
        args = SimpleNamespace(job=None, command="scratch", entry="volume", model=[], param=[], out=None)
        with patch.object(self.project, "entry", return_value=lambda: {"ok": True}):
            self.assertEqual(dispatch(self.project, args, None), {"summary": {"ok": True}, "inputs": {}})
        for name, message in [("missing", "Unknown analysis"), ("bracket", "is not an analysis")]:
            args.entry = name
            with self.assertRaisesRegex(ValueError, message):
                dispatch(self.project, args, None)
        args.entry = "volume"
        for option in ("model", "param"):
            setattr(args, option, ["x=1"])
            with self.assertRaisesRegex(ValueError, "takes its inputs and parameters"):
                dispatch(self.project, args, None)
            setattr(args, option, [])
        with patch.object(self.project, "entry", return_value=lambda: (_ for _ in ()).throw(ValueError("failed"))):
            with self.assertRaisesRegex(ValueError, "failed"):
                dispatch(self.project, args, None)
        self.assertFalse((self.root / "build/reports").exists())

    def test_named_scratch_retention_and_missing_input_remedies(self):
        self.addCleanup(os.chdir, Path.cwd())
        targets = self.project.targets
        args = SimpleNamespace(job=None, command="scratch", entry="volume", model=[], param=[], out=None)
        with patch.object(self.project, "entry", return_value=lambda bracket: {"volume": bracket.volume()}):
            with self.assertRaisesRegex(ValueError, "Build bracket first: golf build bracket"):
                dispatch(self.project, args, None)
            for policy, retained in ((True, True), (False, False), ("auto", False), ("volatile", False)):
                with self.subTest(cache=policy):
                    targets.specs["bracket"]["cache"] = policy

                    def quick_build(job):
                        state = save_model(
                            Path(job["output"]), golf_py.Part.cuboid(1, 2, 3), {"command": job["command"], "inputs": {}}
                        )
                        return {
                            "reply": {"fingerprint": state["fingerprint"]},
                            "observed": {
                                "build_seconds": 0.01,
                                "write_seconds": 0.01,
                                "load_seconds": {},
                                "assets": {},
                                "sources": {},
                            },
                        }

                    scratch = self.root / ".golf/request"
                    scratch.mkdir(parents=True, exist_ok=True)
                    Request(self.project, scratch, quick_build, {"editable": [], "build": "test"}).resolve(
                        "bracket", True
                    )
                    folder = targets.outputs["bracket"]
                    state = manifest(folder)
                    self.assertEqual(state["build_record"]["retained"], retained)
                    self.assertEqual(payload(folder, state).exists(), retained)
                    if retained:
                        self.assertEqual(dispatch(self.project, args, None)["summary"], {"volume": 6.0})
                    else:
                        with self.assertRaisesRegex(ValueError, "Build bracket first: golf build bracket"):
                            dispatch(self.project, args, None)
            targets.specs["volume"]["inputs"] = {"bracket": "snapshot:absent"}
            with self.assertRaisesRegex(ValueError, "golf snapshot TARGET --as absent"):
                dispatch(self.project, args, None)
            broken = targets.snapshots / "absent"
            broken.mkdir(parents=True)
            (broken / "manifest.json").write_text("not json")
            with self.assertRaisesRegex(ValueError, "golf snapshot TARGET --as absent --replace"):
                dispatch(self.project, args, None)

    def test_the_entry_of_one_target_builds_that_target(self):
        result, named, one_off = self.dispatch("build", "bracket:build")
        self.assertEqual(result, "named")
        self.assertEqual(named.call_args.args[:3], (self.project, "build", "bracket"))
        one_off.assert_not_called()
        result, named, _ = self.dispatch("analyse", "volume:analyse")
        self.assertEqual((result, named.call_args.args[2]), ("named", "volume"))

    def test_parameters_go_to_the_target_which_asks_for_an_output(self):
        _, named, _ = self.dispatch("build", "bracket:build", param=["width=3"])
        self.assertEqual(named.call_args.args[2:4], ("bracket", ["width=3"]))

    def test_an_entry_of_several_targets_asks_for_a_name(self):
        with self.assertRaisesRegex(ValueError, "several build targets: plate, plate-thick"):
            self.dispatch("build", "plate:build")

    def test_other_entries_stay_one_off_runs(self):
        for command, entry, options in [
            ("build", "rib:build", {}),
            ("build", "bracket:build", {"out": "build/trial"}),
            ("build", "bracket:build", {"model": ["build/bracket"]}),
            ("build", "plate:build", {"out": "build/plate-trial"}),
            # A build target's entry is not an analysis.
            ("analyse", "bracket:build", {}),
        ]:
            with self.subTest(command=command, entry=entry, **options):
                result, named, one_off = self.dispatch(command, entry, **options)
                self.assertEqual(result, "one-off")
                named.assert_not_called()
                self.assertEqual(one_off.call_args.args[2], entry)
