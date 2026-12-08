# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""A change to any one part of a distribution gives another build id."""

import tempfile
import unittest
from unittest.mock import patch
from pathlib import Path

from build_id import build_id, main, worker_sources

MAIN = "golf_live_worker/__main__.py"


class BuildIdTest(unittest.TestCase):
    def test_each_part_changes_the_id(self):
        parts = {
            "executable": b"executable",
            "extension": b"extension",
            "worker": {MAIN: b"print('worker')\n"},
            "protocol": "1\n",
        }
        first = build_id(**parts)
        self.assertRegex(first, "^[0-9a-f]{32}$")
        self.assertEqual(build_id(**parts), first)
        changes = [
            # Only the worker's Python.
            {"worker": {MAIN: b"print('worker, changed')\n"}},
            # Only the native extension.
            {"extension": b"extension, changed"},
            # A file added to the worker.
            {"worker": {MAIN: b"print('worker')\n", "golf_live_worker/cad_imports.py": b""}},
            {"executable": b"executable, changed"},
            {"protocol": "2\n"},
        ]
        ids = [build_id(**(parts | change)) for change in changes]
        self.assertEqual(len({first, *ids}), len(changes) + 1, ids)

    def test_writes_channel_beside_build_id(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / "executable").write_bytes(b"exe")
            (root / "extension").write_bytes(b"extension")
            (root / "protocol").write_text("1\n")
            (root / MAIN).parent.mkdir(parents=True)
            (root / MAIN).write_text("print('worker')\n")
            args = [
                "build_id",
                "--out",
                str(root / "data/build-id"),
                "--executable",
                str(root / "executable"),
                "--extension",
                str(root / "extension"),
                "--worker",
                str(root),
                "--protocol",
                str(root / "protocol"),
            ]
            for channel in ["dev", "full", "nightly", "branch-feature-foo"]:
                with patch("sys.argv", args + ["--channel", channel]):
                    main()
                self.assertEqual((root / "data/channel").read_text(), channel + "\n")
                self.assertRegex((root / "data/build-id").read_text(), r"^[0-9a-f]{32}\n$")
            with patch("sys.argv", args + ["--channel", "branch-bad/name"]):
                with self.assertRaises(SystemExit):
                    main()

    def test_bytes_cannot_move_between_parts(self):
        worker = {MAIN: b""}
        self.assertNotEqual(build_id(b"ab", b"c", worker, "1"), build_id(b"a", b"bc", worker, "1"))

    def test_a_worker_without_its_main_file_is_refused(self):
        with self.assertRaises(ValueError):
            build_id(b"executable", b"extension", {}, "1")

    def test_bytecode_beside_the_sources_is_not_hashed(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / "golf_live_worker/__pycache__").mkdir(parents=True)
            (root / MAIN).write_text("print('worker')\n")
            before = worker_sources(root)
            (root / "golf_live_worker/__pycache__/__main__.cpython-311.pyc").write_bytes(b"bytecode")
            self.assertEqual(worker_sources(root), before)
            self.assertEqual(list(before), [MAIN])


if __name__ == "__main__":
    unittest.main()
