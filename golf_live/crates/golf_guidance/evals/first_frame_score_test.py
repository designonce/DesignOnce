# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Saved stream-json sessions for the artifact order scorer."""

import unittest
from pathlib import Path

from first_frame_score import score

FIXTURES = Path(__file__).with_name("fixtures")


class FirstFrameScoreTest(unittest.TestCase):
    def test_passing_artifact_order(self):
        result = score(FIXTURES / "passing.jsonl")
        self.assertEqual(result["status"], "pass")
        self.assertEqual(result["artifact_links"], ["https://claude.ai/artifacts/a123"])

    def test_incident_order_fails(self):
        self.assertEqual(score(FIXTURES / "incident_order.jsonl")["status"], "fail")

    def test_cost_cap_invalid(self):
        self.assertEqual(score(FIXTURES / "cost_cap.jsonl")["status"], "invalid")

    def test_timeout_invalid(self):
        self.assertEqual(score(FIXTURES / "passing.jsonl", timed_out=True)["status"], "invalid")


if __name__ == "__main__":
    unittest.main()
