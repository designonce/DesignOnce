# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""A real local stage sends browser selections to golf live selection."""

import hashlib
import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

DIST = Path(os.environ["GOLF_DIST"])
GOLF = str(DIST / "bin/golf-live")


class LiveStageSelection(unittest.TestCase):
    def setUp(self):
        scratch_base = Path.home() / ".cache/hotel-scratch/live-stage-selection"
        scratch_base.mkdir(parents=True, exist_ok=True)
        self.scratch = Path(tempfile.mkdtemp(dir=scratch_base))
        self.addCleanup(shutil.rmtree, self.scratch, ignore_errors=True)
        self.project = self.scratch / "project"
        self.project.mkdir()
        wheel = next(Path(os.environ["GOLF_WHEEL_PYPI"]).glob("*manylinux*.whl")).resolve()
        uv = Path(os.environ["GOLF_WHEEL_UV"]).resolve()
        venv = self.scratch / "venv"
        subprocess.run([sys.executable, "-m", "venv", "--without-pip", venv], check=True)
        self.env = {
            **{k: v for k, v in os.environ.items() if not k.startswith(("GOLF_", "CLAUDE", "CODEX_", "PYTHONPATH"))},
            "PYTHONPATH": str(DIST / "python"),
            "PYTHONDONTWRITEBYTECODE": "1",
            "GIT_CEILING_DIRECTORIES": str(self.scratch.resolve()),
            "XDG_CACHE_HOME": str(self.scratch / "cache"),
            "GOLF_RENDER_BROWSER": "none",
        }
        with wheel.open("rb") as stream:
            digest = hashlib.file_digest(stream, "sha256").hexdigest()
        self.golf(
            "init",
            "--venv",
            str(venv),
            env={
                **self.env,
                "GOLF_DEV_WHEEL": str(wheel),
                "GOLF_DEV_WHEEL_SHA256": digest,
                "UV_OFFLINE": "true",
                "PATH": os.pathsep.join([str(uv.parent), self.env["PATH"]]),
                "TMPDIR": str(self.scratch),
            },
        )
        (model,) = (self.project / "src").glob("*/model.py")
        model.write_text("from golf_py import Part\n\ndef build():\n    return Part.cuboid(10, 10, 10)\n")
        self.built = self.golf("build")

    def golf(self, *args, env=None):
        done = subprocess.run(
            [GOLF, "--project", str(self.project), *args],
            capture_output=True,
            text=True,
            timeout=120,
            env=env or self.env,
        )
        self.assertEqual(done.returncode, 0, done.stderr)
        return json.loads(done.stdout)

    def test_stage_selection_reaches_the_live_server(self):
        process = subprocess.Popen(
            [GOLF, "--project", str(self.project), "live", "open", "--no-browser"],
            env=self.env,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            start_new_session=True,
        )
        try:
            deadline = time.monotonic() + 30
            while not (self.project / ".golf/live/live-status.json").is_file():
                self.assertIsNone(process.poll(), "live open exited before serving")
                self.assertLess(time.monotonic(), deadline, "live server did not start")
                time.sleep(0.05)
            status = self.golf("live", "status")
            browser_env = {
                **self.env,
                **(
                    {"GOLF_TEST_REMOVE_GENERATION": "1"} if os.environ.get("GOLF_TEST_REMOVE_GENERATION") == "1" else {}
                ),
                "PLAYWRIGHT_BROWSERS_PATH": os.environ["GOLF_TEST_CHROMIUM_BROWSERS"],
                "PLAYWRIGHT_MODULE": os.environ["GOLF_TEST_PLAYWRIGHT_MODULE"],
            }
            done = subprocess.run(
                [os.environ["GOLF_TEST_NODE"], os.environ["GOLF_TEST_STAGE_SCENARIO"], status["stage_url"]],
                capture_output=True,
                text=True,
                timeout=90,
                env=browser_env,
            )
            self.assertEqual(done.returncode, 0, f"{done.stdout}\n{done.stderr}")
            expected = json.loads(done.stdout.strip().splitlines()[-1])
            deadline = time.monotonic() + 10
            while True:
                selection = self.golf("live", "selection")["golf_selection"]
                if selection and any(group["references"] for group in selection["groups"]):
                    break
                self.assertLess(time.monotonic(), deadline, f"selection was not shared: {selection}")
                time.sleep(0.1)
            self.assertEqual(selection, expected)
            self.assertEqual(selection["generation"], status["generation"])
            self.assertEqual(selection["format"], 5)
            self.assertIsNone(selection["revisions"])
            self.assertEqual(len(selection["sections"]), 1)
            section = selection["sections"][0]
            self.assertEqual((section["name"], section["by"], section["on"]), ("user", "user", False))
            self.assertEqual(len(section["plane"]), 4)
            self.assertAlmostEqual(sum(n * n for n in section["plane"][:3]), 1, delta=1e-12)
            self.assertEqual(selection["omitted"], 0)
            self.assertEqual(selection["unsupported"], 0)
            group = next(group for group in selection["groups"] if group["colour"] == "orange")
            self.assertEqual(len(group["faces"]), 1, selection)
            face = group["faces"][0]
            self.assertEqual(len(face["ids"]), 1, selection)
            face_id = face["ids"][0]["id"]
            self.assertRegex(face_id, r"^Face\([0-9]+v[0-9]+\)$")
            self.assertEqual(face["fingerprint"], self.built["fingerprint"])
            self.assertEqual(len(group["references"]), 1, selection)
            point = group["references"][0]
            self.assertEqual(point["kind"], "point")
            self.assertEqual(point["on"]["id"], face_id)
            self.assertEqual(point["occurrence"], face["occurrence"])
            self.assertEqual(point["fingerprint"], face["fingerprint"])
            self.assertEqual(len(point["at"]), 3)
            self.assertTrue(all(isinstance(value, (int, float)) for value in point["at"]))
        finally:
            if process.poll() is None:
                os.killpg(process.pid, signal.SIGKILL)
            process.wait(timeout=10)


if __name__ == "__main__":
    unittest.main()
