# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import contextlib
import csv
import gzip
import io
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from test_costs import Costs, main


def event(kind, name, payload):
    return {"Event": {"data": {kind: {"data": {name: payload}}}}}


def action(configuration="test", cached=False, metadata=None):
    return event(
        "SpanEnd",
        "ActionExecution",
        {
            "key": {
                "owner": {
                    "TargetLabel": {
                        "label": {"package": "oss//example", "name": "library"},
                        "configuration": {"full_name": configuration},
                    }
                }
            },
            "name": {"category": "rustc", "identifier": "link"},
            "wall_time_us": 90_000_000,
            "commands": [
                {
                    "details": {
                        "command_kind": {"command": {"RemoteCommand": {"cache_hit": cached}}},
                        "metadata": metadata,
                    }
                }
            ],
        },
    )


class CostReporting(unittest.TestCase):
    def test_cache_history_does_not_count_as_current_execution(self):
        costs = Costs()
        metadata = {"execution_time_us": 2_000_000, "queue_duration_us": 60_000_000}
        costs.event(action(metadata=metadata))
        costs.event(action(cached=True, metadata=metadata))
        matrix = costs.matrix()[0]
        self.assertEqual(matrix["execution_s"], 2)
        self.assertEqual(matrix["queue_s"], 60)
        self.assertEqual(matrix["commands"], 2)
        self.assertEqual(matrix["cache_hits"], 1)
        self.assertEqual(costs.actions[0]["action_wall_s"], 90)
        self.assertIsNone(costs.actions[1]["execution_s"])

    def test_retries_are_counted_but_missing_metadata_is_not_invented(self):
        record = action(metadata={"execution_time_us": 1_000_000})
        payload = record["Event"]["data"]["SpanEnd"]["data"]["ActionExecution"]
        payload["commands"].append({"details": {"metadata": {"execution_time_us": 3_000_000}}})
        costs = Costs()
        costs.event(record)
        costs.event(action(metadata=None))
        self.assertEqual(costs.actions[0]["execution_s"], 4)
        self.assertIsNone(costs.actions[0]["queue_s"])
        self.assertIsNone(costs.actions[1]["execution_s"])

    def test_configurations_remain_separate_and_late_definitions_are_used(self):
        costs = Costs()
        costs.event(action(configuration="native"))
        costs.event(action(configuration="wasm"))
        constraints = [{"setting": "cpu", "value": "wasm32"}]
        costs.event(
            event(
                "Instant",
                "ConfigurationCreated",
                {
                    "cfg": {
                        "full_name": "wasm",
                        "constraint": constraints,
                    }
                },
            )
        )
        matrix = costs.matrix()
        self.assertEqual(len(matrix), 2)
        self.assertEqual(json.loads(matrix[0]["constraints"]), None)
        self.assertEqual(json.loads(matrix[1]["constraints"]), constraints)

    def test_offline_gzip_report_handles_listing_results_and_partial_runs(self):
        records = [
            action(metadata={"execution_time_us": 1_500_000}),
            event("Instant", "TestResult", {"name": "listing", "status": 9}),
            event("Instant", "TestResult", {"name": "example", "status": 2, "duration_us": 250_000}),
        ]
        with tempfile.TemporaryDirectory() as temporary, contextlib.redirect_stdout(io.StringIO()) as output:
            root = Path(temporary)
            source = root / "events.json.gz"
            source.write_bytes(gzip.compress("\n".join(map(json.dumps, records)).encode()))
            destination = root / "costs"
            with patch("sys.argv", ["test_costs", str(source), "--output-dir", str(destination)]):
                main()
            with (destination / "test-costs.csv").open() as stream:
                tests = list(csv.DictReader(stream))
            self.assertEqual(
                [(row["test"], row["status"], row["duration_s"]) for row in tests],
                [
                    ("example", "2", "0.25"),
                ],
            )
            self.assertIn("test results ended: False", output.getvalue())
            self.assertTrue((destination / "build-configurations.csv").exists())
        costs = Costs()
        costs.event(event("Instant", "EndOfTestResults", {}))
        self.assertIn("test results ended: True", next(costs.summary()))


if __name__ == "__main__":
    unittest.main()
