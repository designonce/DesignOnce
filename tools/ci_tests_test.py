# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import contextlib
import gzip
import io
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from ci_tests import Events, Reporter


class Reporting(unittest.TestCase):
    def test_empty_rust_harness_warns_without_turning_success_into_failure(self):
        reporter = Reporter()
        output = io.StringIO()
        result = {
            "name": "oss//example:example-unittest",
            "status": 1,
            "details": "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;",
        }
        with contextlib.redirect_stdout(output):
            reporter.event({"Event": {"data": {"Instant": {"data": {"TestResult": result}}}}})
        self.assertIn("ran no Rust tests", output.getvalue())
        self.assertEqual(reporter.results, [result])

    def test_failure_output_is_deferred(self):
        reporter = Reporter()
        output = io.StringIO()
        with tempfile.TemporaryDirectory() as directory, contextlib.redirect_stdout(output):
            log = Path(directory) / "buck.log"
            log.write_text("raw output")
            reporter.event(
                {
                    "Event": {
                        "data": {
                            "Instant": {
                                "data": {
                                    "TestResult": {
                                        "name": "rendering::clip_edges",
                                        "status": 2,
                                        "details": "assertion failed",
                                    }
                                }
                            }
                        }
                    }
                }
            )
            self.assertEqual(output.getvalue(), "[FAIL] rendering::clip_edges\n")
            reporter.ended = True
            self.assertEqual(reporter.finish(1, log), 1)
            self.assertTrue((log.parent / "build-costs.csv").exists())
            self.assertIn("rendering::clip_edges", (log.parent / "test-costs.csv").read_text())
        text = output.getvalue()
        self.assertLess(text.index("Job Finished"), text.index("assertion failed"))
        self.assertLess(text.index("assertion failed"), text.index("Test overview"))
        self.assertIn("  Passed    0/1 (Buck test results)", text)

    def test_incremental_compressed_events(self):
        record = {"Event": {"data": {"Instant": {"data": {"EndOfTestResults": {}}}}}}
        compressed = gzip.compress((json.dumps(record) + "\n").encode())
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "events.gz"
            reader = Events(path)
            reporter = Reporter()
            for byte in compressed:
                with path.open("ab") as stream:
                    stream.write(bytes([byte]))
                reader.read(reporter)
            self.assertTrue(reporter.ended)

    def test_current_test_run_events_track_running_targets(self):
        reporter = Reporter()
        suite = {"target_label": {"label": {"package": "oss//tools", "name": "example"}}}
        reporter.event({"Event": {"span_id": 1, "data": {"SpanStart": {"data": {"TestRun": {"suite": suite}}}}}})
        self.assertEqual(reporter.running, {1: "oss//tools:example"})
        reporter.event({"Event": {"span_id": 1, "data": {"SpanEnd": {"data": {"TestRun": {}}}}}})
        self.assertEqual(reporter.running, {})

    def test_progress_tracks_overlapping_builds_and_tests(self):
        reporter = Reporter()
        label = {"label": {"package": "oss//tools", "name": "example"}}

        def event(kind, name, payload, span):
            reporter.event({"Event": {"span_id": span, "data": {kind: {"data": {name: payload}}}}})

        action = {"key": {"owner": {"TargetLabel": label}}, "name": {"category": "compile"}}
        event("SpanStart", "ActionExecution", action, 1)
        event("SpanStart", "ActionExecution", action, 2)
        event("SpanEnd", "ActionExecution", {"failed": False}, 1)
        event("SpanStart", "TestStart", {"suite": {"target_label": label}}, 3)
        output = io.StringIO()
        with (
            contextlib.redirect_stdout(output),
            patch("ci_tests.time.monotonic", return_value=reporter.started_at + 65),
        ):
            reporter.progress()
        lines = [" ".join(line.split()) for line in output.getvalue().splitlines() if line.strip()]
        self.assertEqual(lines[0].strip("- "), "Progress · elapsed 00:01:05")
        self.assertEqual(
            lines[1:],
            [
                "Tests 1 discovered 0 passed 1 running 0 failed",
                "Builds 2 discovered 1 built 1 active (actions)",
                "Building:",
                "oss//tools:example",
                "Running:",
                "oss//tools:example",
            ],
        )
        event("SpanEnd", "ActionExecution", {"failed": True}, 2)
        event("SpanEnd", "TestEnd", {}, 3)
        self.assertEqual(reporter.building, {})
        self.assertEqual(reporter.running, {})
        self.assertEqual(reporter.built, 1)

    def test_building_groups_unique_targets_by_package(self):
        reporter = Reporter()
        reporter.building = {
            1: "oss//golf_live/fog_style:a",
            2: "oss//golf_live/fog_style:a",
            3: "oss//golf_live/fog_style:b",
            4: "oss//bindings:macro",
        }
        output = io.StringIO()
        with (
            contextlib.redirect_stdout(output),
            patch("ci_tests.time.monotonic", return_value=reporter.started_at + 65),
        ):
            reporter.progress()
        lines = [line.strip() for line in output.getvalue().splitlines() if line.strip()]
        self.assertEqual(
            lines[lines.index("Building:") + 1 :],
            ["oss//bindings:macro", "oss//golf_live/fog_style: (2 Targets)", "Running: none"],
        )

    def test_compaction_rolls_up_paths_and_preserves_unique_counts(self):
        targets = [
            "oss//golf_live/crates/a:test",
            "oss//golf_live/crates/a:test",
            "oss//golf_live/crates/b:test",
            "oss//golf_live/crates/c:test",
            "oss//bindings/python:test",
            "oss//bindings/wasm:test",
            "oss//tools:check",
        ]
        self.assertEqual(
            Reporter.compact_targets(targets, 4),
            [
                "oss//bindings/python:test",
                "oss//bindings/wasm:test",
                "oss//golf_live/crates/ (3 Targets)",
                "oss//tools:check",
            ],
        )
        self.assertEqual(Reporter.compact_targets(targets, 2), ["oss// (6 Targets)"])
        self.assertEqual(Reporter.compact_targets([], 5), [])
        self.assertEqual(Reporter.compact_targets(["oss//a:t", "root//a:t"], 1), ["All targets (2 Targets)"])

    def test_missing_results_is_failure(self):
        with tempfile.TemporaryDirectory() as directory, contextlib.redirect_stdout(io.StringIO()):
            path = Path(directory) / "buck.log"
            path.write_text("build error")
            self.assertEqual(Reporter().finish(0, path), 1)


if __name__ == "__main__":
    unittest.main()
