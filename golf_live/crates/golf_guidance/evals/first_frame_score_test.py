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
        self.assertEqual(result["artifact_links"], ["https://claude.ai/artifact/demoStage01"])

    def test_incident_order_fails(self):
        result = score(FIXTURES / "incident_order.jsonl")
        self.assertEqual(result["status"], "fail")
        self.assertEqual(result["artifact_links"], ["https://claude.ai/artifacts/late"])

    def test_cost_cap_invalid(self):
        self.assertEqual(score(FIXTURES / "cost_cap.jsonl")["status"], "invalid")

    def test_timeout_invalid(self):
        self.assertEqual(score(FIXTURES / "passing.jsonl", timed_out=True)["status"], "invalid")

    def test_write_before_record_fails(self):
        import tempfile

        lines = (FIXTURES / "passing.jsonl").read_text().splitlines()
        # Swap record and send so db_write_files happens before golf page record.
        rec_idx = next(i for i, line in enumerate(lines) if '"id":"record"' in line)
        send_idx = next(i for i, line in enumerate(lines) if '"id":"send"' in line)
        reordered = (
            lines[:rec_idx]
            + lines[send_idx : send_idx + 2]
            + lines[rec_idx : rec_idx + 2]
            + lines[rec_idx + 2 : send_idx]
            + lines[send_idx + 2 :]
        )
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "wrong_order.jsonl"
            path.write_text("\n".join(reordered) + "\n")
            self.assertEqual(score(path)["status"], "fail")


if __name__ == "__main__":
    unittest.main()
