# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""A real local stage sends browser selections to golf live selection."""

import hashlib
import json
import os
import select
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import tomllib
import unittest
import urllib.request
from pathlib import Path

DIST = Path(os.environ["GOLF_DIST"]).resolve()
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
            "GOLF_LAUNCHER_PYTHON": str(venv / "bin/python"),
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
        if done.returncode:
            logs = [path.read_text()[-1000:] for path in self.project.rglob("worker.log")]
            self.fail(done.stderr + "\n".join(logs))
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
            alias = tomllib.loads((self.project / "pyproject.toml").read_text())["tool"]["golf"]["default"]
            explorer = self.golf("explore", alias)
            browser_env = {
                "GOLF_EXPLORER_URL": explorer["url"],
                **self.env,
                **(
                    {"GOLF_TEST_REMOVE_GENERATION": "1"} if os.environ.get("GOLF_TEST_REMOVE_GENERATION") == "1" else {}
                ),
                "PLAYWRIGHT_BROWSERS_PATH": os.environ["GOLF_TEST_CHROMIUM_BROWSERS"],
                "PLAYWRIGHT_MODULE": os.environ["GOLF_TEST_PLAYWRIGHT_MODULE"],
            }
            done = subprocess.run(
                [os.environ["GOLF_TEST_NODE"], os.environ["GOLF_TEST_STAGE_SCENARIO"], status["url"]],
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
            self.assertEqual(selection["format"], 6)
            self.assertIsNone(selection["revisions"])
            self.assertEqual(len(selection["sections"]), 1)
            section = selection["sections"][0]
            self.assertEqual((section["name"], section["by"], section["on"]), ("user", "user", False))
            self.assertEqual(len(section["plane"]), 4)
            self.assertAlmostEqual(sum(n * n for n in section["plane"][:3]), 1, delta=1e-12)
            self.assertEqual(selection["omitted"], 0)
            self.assertEqual(selection["unsupported"], 0)
            group = next(group for group in selection["groups"] if group["colour"] == "orange")
            self.assertEqual(len(group["entities"]), 1, selection)
            face = group["entities"][0]
            self.assertEqual(len(face["ids"]), 1, selection)
            face_id = face["ids"][0]["id"]
            saved = face["ids"][0]["selection"]
            self.assertEqual(saved["id"], face_id)
            self.assertEqual(saved["model"], alias)
            self.assertEqual(saved["fingerprint"], self.built["fingerprint"])
            self.assertRegex(face_id, r"^Face#[0-9]+@[0-9a-f]{48}\.[0-9a-f]{16}$")
            self.assertEqual(face["fingerprint"], self.built["fingerprint"])
            self.assertEqual(len(group["references"]), 1, selection)
            point = group["references"][0]
            self.assertEqual(point["kind"], "point")
            self.assertEqual(point["on"]["id"], face_id)
            self.assertEqual(point["occurrence"], face["occurrence"])
            self.assertEqual(point["fingerprint"], face["fingerprint"])
            self.assertEqual(len(point["at"]), 3)
            self.assertTrue(all(isinstance(value, (int, float)) for value in point["at"]))

            (model,) = (self.project / "src").glob("*/model.py")
            model.write_text(
                "import golf_py as g\ndef build():\n"
                "    spacer = g.Part.cuboid(10, 10, 2)\n"
                "    pair = g.Assembly('pair')\n"
                "    pair.place(spacer, 'spacer')\n"
                "    pair.place(spacer, 'spacer', g.Location.translation(20, 0, 0))\n"
                "    return {'pair': pair}\n"
            )
            built = self.golf("build")
            target = ("--model", built["model"])
            rendered = self.golf(
                "render", *target, "--view", "top", "--renderer", "cpu", "--cpu-fallback", "--size", "200x100"
            )
            image = rendered["paths"]["view_1_top.png"]

            def progress():
                with urllib.request.urlopen(status["url"].rstrip("/") + "/state", timeout=5) as response:
                    return json.load(response)["progress_id"]

            before = progress()
            probe = self.golf("pick", image, "--at", "40,50", "--no-record")
            self.assertEqual(progress(), before)
            self.assertNotIn("page", probe)
            picks = self.golf("pick", image, "--at", "40,50", "--at", "160,50")
            self.assertEqual(probe["groups"][0], picks["groups"][0])
            self.assertGreater(progress(), before)
            expected_pair = [group["hits"][0]["selection"] for group in picks["groups"]]
            browser_env["GOLF_EXPLORER_URL"] = self.golf("explore", alias)["url"]
            through = self.golf("pick", image, "--at", "160,50", "--all")
            queries = {
                kind: self.golf("pick", image, "--box", "100,0,200,100", "--kind", kind) for kind in ("edge", "vertex")
            }
            browser_env["GOLF_TEST_PAIR"] = json.dumps(
                {
                    "expected": expected_pair,
                    "through": [hit["selection"]["id"] for hit in through["groups"][0]["hits"]],
                    "visible": {
                        kind: [hit["selection"]["id"] for hit in query["groups"][0]["hits"]]
                        for kind, query in queries.items()
                    },
                }
            )
            with subprocess.Popen(
                [os.environ["GOLF_TEST_NODE"], os.environ["GOLF_TEST_STAGE_SCENARIO"], status["url"]],
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                text=True,
                env=browser_env,
            ) as pair:
                try:
                    self.assertTrue(select.select([pair.stdout], [], [], 90)[0], "No browser pick")
                    selected = json.loads(pair.stdout.readline())
                    self.assertEqual(selected, expected_pair[1])
                    inspected = self.golf("inspect", "spacer_2", *target, "--id", json.dumps(selected))
                    self.assertEqual(inspected["entities"]["faces"][0]["selection"], selected)
                    model.write_text(model.read_text().replace("translation(20", "translation(30"))
                    self.golf("build")
                    pair.communicate("rebuilt\n", timeout=90)
                    self.assertEqual(pair.returncode, 0)
                finally:
                    if pair.poll() is None:
                        pair.kill()
        finally:
            if process.poll() is None:
                os.killpg(process.pid, signal.SIGKILL)
            process.wait(timeout=10)


if __name__ == "__main__":
    unittest.main()
