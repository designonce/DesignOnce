# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""golf-live end to end: the command line with a real worker, each way a run can
fail, and restoring the session afterwards.

    GOLF_LIVE=path/to/golf-live GOLF_LIVE_SCRIPTS=tests/scripts python3 -m unittest test_server
"""

import hashlib
import json
import math
import os
import runpy
import signal
import shutil
import struct
import subprocess
import sys
import tempfile
import textwrap
import time
import tomllib
import unittest
import urllib.error
import urllib.request
import zlib
from pathlib import Path

GOLF_LIVE = os.environ["GOLF_LIVE"]
# A distribution whose golf-live executable and worker report one build.
DIST = Path(os.environ["GOLF_DIST"])
GOLF_LIVE_BUILT = os.environ["GOLF_LIVE_BUILT"]
DIST_PYTHON = os.environ["GOLF_DIST_PYTHON"]
# Another build of the same executable: only its `build-id` differs.
OTHER_BUILD = "0" * 32
# Give ordinary setup its own allowance. Deliberate timeouts use an import sleep or
# the test-only phase stall, never the speed of ordinary mesh work.
QUICK = ["--timeout-script", "12", "--timeout-mesh", "12", "--timeout-validate", "3"]


def stop_run(process):
    if process.poll() is None:
        try:
            os.killpg(process.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        process.wait(timeout=10)
    if process.stdout is not None:
        process.stdout.close()


class Project:
    def __init__(self, root=None):
        self.root = root if root is not None else Path(tempfile.mkdtemp(dir=os.environ.get("TMPDIR")))

    def cli(self, *args, timeout=120, env=None, golf=GOLF_LIVE):
        """The command's JSON and exit code."""
        environment = dict(os.environ)
        # Buck's temporary folder can sit inside the source checkout, whose repository other tools
        # rewrite while tests run. Git and golf init look for a repository only in the test's folder.
        environment["GIT_CEILING_DIRECTORIES"] = str(Path(tempfile.gettempdir()).resolve())
        if golf == GOLF_LIVE_BUILT:
            environment["PYTHONPATH"] = DIST_PYTHON
        environment.update(env or {})
        done = subprocess.run(
            [golf, "--project", str(self.root), *args],
            capture_output=True,
            text=True,
            timeout=timeout,
            env=environment,
        )
        self.last_stderr = done.stderr
        try:
            return json.loads(done.stdout), done.returncode
        except ValueError:
            raise AssertionError(f"not JSON: {done.stdout!r}, stderr: {done.stderr}") from None

    def gate(self):
        directory = self.root / "gate"
        directory.mkdir()
        return directory

    def wait_started(self, directory, process):
        deadline = time.monotonic() + 60
        while not (directory / "started").exists():
            if process.poll() is not None:
                raise AssertionError(f"process exited before reaching the gate: {process.returncode}")
            if time.monotonic() >= deadline:
                raise AssertionError("worker did not reach the gate within 60 seconds")
            time.sleep(0.01)

    def remove(self):
        shutil.rmtree(self.root, ignore_errors=True)


# Register each class in BUCK under test-server or its own test-saved-* target.
class InitializedProject(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        scratch = Path(cls.enterClassContext(tempfile.TemporaryDirectory()))
        wheel = Path(os.environ["GOLF_WHEEL_LINUX"]).resolve()
        uv = Path(os.environ["GOLF_WHEEL_UV"]).resolve()
        cls.sdk = scratch / "sdk"
        subprocess.run([sys.executable, "-m", "venv", "--without-pip", cls.sdk], check=True)
        with wheel.open("rb") as stream:
            digest = hashlib.file_digest(stream, "sha256").hexdigest()
        cls.init_env = {
            "GOLF_DEV_WHEEL": str(wheel),
            "GOLF_DEV_WHEEL_SHA256": digest,
            "UV_OFFLINE": "true",
            "XDG_CACHE_HOME": str(scratch / "cache"),
            "PATH": os.pathsep.join([str(uv.parent), os.environ["PATH"]]),
            "PYTHONPATH": DIST_PYTHON,
        }

        cls.template = scratch / "fixture"
        cls.template.mkdir()
        reply, code = Project(cls.template).cli("init", "--venv", str(cls.sdk), env=cls.init_env, golf=GOLF_LIVE_BUILT)
        if code:
            raise AssertionError(reply)
        (cls.project_src,) = cls.sdk.rglob("golf_project_src.pth")
        if Path(cls.project_src.read_text().strip()) != (cls.template / "src").resolve():
            raise AssertionError("golf init did not register the template sources")

    def setUp(self):
        # The project name determines the Python package. Keep it when copying into a fresh parent.
        parent = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.project = Project(shutil.copytree(self.template, parent / self.template.name, symlinks=True))
        # init registers an absolute path in the shared SDK. Never import the template or a previous copy.
        self.project_src.write_text(str((self.project.root / "src").resolve()) + "\n")
        self.assertTrue((self.project.root / "pyproject.toml").is_file())
        self.assertTrue((self.project.root / "pages/index.html").is_file())

    def set_height(self, height):
        model = next((self.project.root / "src").glob("*/model.py"))
        source = model.read_text()
        left, _, right = source.partition("def build(height=")
        model.write_text(left + f"def build(height={height}" + right[right.index(")") :])

    def use_legacy_project(self):
        # Concurrent CLI parameter overrides of one publication are a schema-1 interface.
        config = self.project.root / "pyproject.toml"
        original = config.read_text()
        settings = tomllib.loads(original)["tool"]["golf"]
        name = settings["default"]
        entry = settings["models"][name]["entry"]
        before = original.split("[tool.golf]", 1)[0]
        config.write_text(
            before + f'[tool.golf]\nschema = 1\nsrc = "src"\ndefault = "{entry}"\n'
            f'[tool.golf.models]\n"{entry}" = "build/{name}"\n'
        )


class CommandLine(InitializedProject):
    def test_init_explains_missing_git_before_creating_the_project(self):
        root = self.project.root / "missing-git"
        golf = self.sdk / "bin/golf"
        env = {**os.environ, "PATH": str(self.project.root / "empty-path")}
        env.pop("PYTHONPATH", None)
        result = subprocess.run(
            [golf, "init", "--directory", root], cwd=self.project.root, env=env, text=True, capture_output=True
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("Install Git", result.stderr)
        self.assertFalse(root.exists())

    def test_build_without_a_page_publishes_only_the_saved_model(self):
        built, code = self.project.cli("build", golf=GOLF_LIVE_BUILT)
        self.assertEqual(code, 0, built)
        self.assertTrue((Path(built["model"]) / "manifest.json").is_file())
        self.assertFalse((self.project.root / ".golf/live/live-status.json").exists())
        self.assertFalse((self.project.root / "golf_out").exists())
        self.assertFalse(list(Path(built["model"]).rglob("*.py")))
        self.assertFalse(list(Path(built["model"]).rglob("*.step")))

    def test_build_with_supplied_inputs_reminds_without_setup(self):
        config = self.project.root / "pyproject.toml"
        config.write_text(config.read_text().replace("[tool.golf]\n", '[tool.golf]\ninput_sha256 = ["supplied"]\n', 1))
        built, code = self.project.cli("build", golf=GOLF_LIVE_BUILT)
        self.assertEqual(code, 0, built)
        self.assertIn("Show the supplied models before analysis", built["next_required_step"])
        self.assertTrue(built["fingerprint"])

    def test_diff_parts_compares_a_rebuilt_part_exactly_and_by_meshes_when_exact_is_out_of_time(self):
        built, code = self.project.cli("build", golf=GOLF_LIVE_BUILT)
        self.assertEqual(code, 0, built)
        model = Path(built["model"])
        # Build a comparison snapshot as the worker writes it: old/ and new/ under .golf/compare/.
        snapshot = self.project.root / ".golf/compare/test-snap"
        old = snapshot / "old"
        new = snapshot / "new"
        for side, build_step in ((old, None), (new, 6)):
            if build_step is not None:
                self.set_height(build_step)
                rebuilt, code = self.project.cli("build", golf=GOLF_LIVE_BUILT)
                self.assertEqual(code, 0, rebuilt)
            manifest = json.loads((model / "manifest.json").read_text())
            (side / "payloads").mkdir(parents=True)
            shutil.copy(model / "manifest.json", side / "manifest.json")
            (side / ".lock").touch()
            payload = f"{manifest['payloads']['python']}.pickle"
            shutil.copy(model / "payloads" / payload, side / "payloads" / payload)
        fingerprint = json.loads((new / "manifest.json").read_text())["fingerprint"]
        page_files = self.project.root / ".golf/page-files"

        def diff(exact_seconds, writer_version):
            start = {
                "root": str(self.project.root),
                "exact_seconds": exact_seconds,
                "writer_version": writer_version,
            }
            job = {"id": 7, "snapshot": str(snapshot), "fingerprint": fingerprint, "skip": []}
            began = time.monotonic()
            done = subprocess.run(
                [GOLF_LIVE_BUILT, "--project", str(self.project.root), "live", "diff-parts"],
                input=f"{json.dumps(start)}\n{json.dumps(job)}\n",
                capture_output=True,
                text=True,
                timeout=120,
                env={**os.environ, "PYTHONPATH": DIST_PYTHON},
            )
            print(f"diff-parts with {exact_seconds} s for exact: {time.monotonic() - began:.2f} s", file=sys.stderr)
            self.assertEqual(done.returncode, 0, done.stderr)
            lines = [json.loads(line) for line in done.stdout.splitlines()]
            self.assertTrue(all(line["id"] == 7 for line in lines), lines)
            changes = [line["record"] for line in lines if "record" in line]
            self.assertEqual(len(changes), 1, lines)
            return lines, changes[0]

        lines, change = diff(5, "exact-v1")
        self.assertEqual(change["change"], "changed", change)
        self.assertEqual(change["method"], "exact", change)
        self.assertEqual(change["fingerprint"], fingerprint)
        self.assertEqual(change["uses"], [[0, 0]])
        # The 10 mm square box grew from 4 to 6 mm about its middle: 1 mm more at each end.
        self.assertAlmostEqual(change["added_mm3"], 200, places=3)
        self.assertEqual(change["removed_mm3"], 0)
        for sha, size in change["files"]:
            blob = (page_files / sha).read_bytes()
            self.assertEqual(len(blob), size)
            self.assertEqual(hashlib.sha256(blob).hexdigest(), sha)
        self.assertIn(change["blob"], [sha for sha, _ in change["files"]])
        self.assertEqual(sorted(change["hidden"]), ["added[0]", "added[1]", "kept[0]"], change)
        self.assertEqual(lines[-1], {"id": 7, "done": True})

        # With no time for the exact Booleans (and a fresh writer version so the cache does not
        # serve the exact result), the meshes give the change and the child finishes the job before
        # exiting.
        lines, change = diff(0, "mesh-v1")
        self.assertEqual(change["change"], "changed", change)
        self.assertEqual(change["method"], "mesh", change)
        self.assertIn("exact Booleans took more than 0", change["fallback"])
        self.assertAlmostEqual(change["added_mm3"], 200, delta=1)
        self.assertEqual(lines[-1], {"id": 7, "done": True})

    def test_site_snapshot_serves_authored_pages_and_saved_geometry(self):
        root = self.project.root
        built, code = self.project.cli("build", golf=GOLF_LIVE_BUILT)
        self.assertEqual(code, 0, built)
        (root / "pages/notes").mkdir()
        (root / "pages/notes/view.html").write_text("<p>project inspection</p>")
        _, code = self.project.cli("site", "init", str(root), "--snapshot", golf=GOLF_LIVE_BUILT)
        self.assertEqual(code, 0)
        deployed = root / "dist"
        for name in ("index.html", "notes/view.html"):
            self.assertEqual((deployed / name).read_bytes(), (root / "pages" / name).read_bytes())
        self.assertEqual(json.loads((deployed / "golf-host.json").read_bytes())["golf_host"], "site")
        catalog = json.loads((deployed / "golf/project.json").read_bytes())
        model = catalog["models"][built["artifact"]]
        self.assertEqual(model["fingerprint"], built["fingerprint"])
        geometry = deployed / model["geometry"].lstrip("/")
        self.assertEqual(geometry.name, f"{built['fingerprint']}.golf-index")
        # Clearing .golf/page-files/ and running verify_feed with no server running generates them via golf page files.
        shutil.rmtree(root / ".golf/page-files", ignore_errors=True)
        _, code = self.project.cli(
            "page",
            "prepare",
            "--out",
            "verify-prep",
            golf=GOLF_LIVE_BUILT,
            env={"GOLF_LIVE_ASSETS": str(DIST / "live")},
        )
        self.assertEqual(code, 0)
        verify_mod = runpy.run_path(str(root / ".golf/pages/verify_feed.py"))
        fp, index_sha, part_shas = verify_mod["local_page_files"](
            built["artifact"], project=root, golf_command=[GOLF_LIVE_BUILT, "--project", str(root)]
        )
        self.assertEqual(fp, built["fingerprint"])
        self.assertTrue(part_shas)
        self.assertEqual(geometry.read_bytes(), (root / ".golf/page-files" / index_sha).read_bytes())
        for part_sha in part_shas:
            self.assertEqual(
                (deployed / "files" / part_sha).read_bytes(),
                (root / ".golf/page-files" / part_sha).read_bytes(),
            )
        manifest = json.loads((Path(built["model"]) / "manifest.json").read_text())

        def read_deployed(path):
            target = deployed / path.lstrip("/")
            if not target.is_file():
                raise KeyError(path)
            return target.read_bytes()

        verify_mod["verify"](read_deployed, None, True, built["artifact"], manifest, index_sha, part_shas)
        missing_part = deployed / "files" / part_shas[0]
        missing_part.unlink()
        with self.assertRaisesRegex(ValueError, "missing hosted part"):
            verify_mod["verify"](read_deployed, None, True, built["artifact"], manifest, index_sha, part_shas)
        self.assertFalse(list(deployed.rglob("*.pickle")))

    def test_page_prepare_maps_authored_files_and_checkpoints_saved_geometry(self):
        root = self.project.root
        built, code = self.project.cli("build", golf=GOLF_LIVE_BUILT)
        self.assertEqual(code, 0, built)
        extra = root / "pages/notes.html"
        extra.write_text("<p>model notes</p>")
        runtime = root / ".venv/test-runtime"
        shutil.copytree(DIST / "live", runtime)
        cached = root / "cached-stage.js"
        os.link(runtime / "stage.js", cached)
        reply, code = self.project.cli(
            "page",
            "prepare",
            env={"GOLF_PAGE_SESSION_ID": "project-qa", "GOLF_LIVE_ASSETS": str(runtime)},
            golf=GOLF_LIVE_BUILT,
        )
        self.assertEqual(code, 0, reply)
        publication = reply["publish"]
        self.assertTrue(Path(publication["file_path"]).samefile(root / "pages/index.html"))
        self.assertTrue(Path(publication["files"]["notes.html"]).samefile(extra))
        self.assertFalse(any(path.endswith(".pickle") for path in publication["files"].values()))
        self.assertNotIn("page", reply)
        publish = root / ".golf/publish"
        self.assertTrue((publish / "state.json").is_file())
        self.assertTrue((publish / "publish.json").is_file())
        # Host attachment preflight rejects multiply linked wheel files.
        stage = Path(publication["files"]["stage.js"])
        self.assertTrue(stage.is_relative_to(publish / "runtime"))
        self.assertEqual(stage.stat().st_nlink, 1)
        self.assertFalse(stage.samefile(cached))
        self.assertEqual(stage.read_bytes(), (DIST / "live/stage.js").read_bytes())

    def test_page_prepare_restores_stale_helpers_and_archives_edits(self):
        pages = self.project.root / ".golf/pages"
        pages.mkdir(parents=True)
        helper = pages / "prepare.py"
        helper.write_text("my helper changes\n")
        (pages / ".golf-build.json").write_text('{"golf":"old","build":"old"}')
        reply, code = self.project.cli(
            "page", "prepare", "--out", "refresh-page", env={"GOLF_LIVE_ASSETS": str(DIST / "live")}
        )
        self.assertEqual(code, 0, reply)
        self.assertEqual(reply["helpers"], ".golf/pages/")
        self.assertEqual(reply["warnings"], [])
        self.assertNotEqual(helper.read_text(), "my helper changes\n")
        self.assertEqual(
            (self.project.root / ".agents/retired-golf-skills/pages/prepare.py").read_text(), "my helper changes\n"
        )
        self.assertTrue((pages / "components/revisions.js").is_file())

    @unittest.skipUnless(os.name == "posix", "symlinks require POSIX")
    def test_page_prepare_refuses_to_write_helpers_outside_the_project(self):
        pages = self.project.root / ".golf/pages"
        with tempfile.TemporaryDirectory() as outside:
            pages.symlink_to(outside, target_is_directory=True)
            refused = subprocess.run(
                [GOLF_LIVE_BUILT, "--project", str(self.project.root), "page", "prepare", "--out", "linked-page"],
                capture_output=True,
                text=True,
                timeout=30,
            )
            self.assertNotEqual(refused.returncode, 0)
            self.assertIn("linked folder", refused.stderr)
            self.assertFalse(list(Path(outside).iterdir()))

    def _deliver_page(self, page, *, env=None, golf=GOLF_LIVE_BUILT, prefix="asset"):
        if page["next"] == "write":
            return page
        self.assertEqual(page["next"], "upload", page)
        assets = []
        pending_id = None
        for entry in page["upload"]:
            then = entry["then"]
            self.assertTrue(then.startswith("golf page deliver --pending "), then)
            self.assertTrue(then.endswith(" --uploaded -"), then)
            pending_id = then.removeprefix("golf page deliver --pending ").removesuffix(" --uploaded -")
            for item in entry["input"]["files"]:
                self.assertEqual(item["name"], "golf.b64.txt")
                path = Path(item["path"])
                self.assertTrue(path.is_absolute(), path)
                data = path.read_bytes()
                sha = hashlib.sha256(data).hexdigest()
                opaque_id = f"{prefix}{len(assets):04d}"
                assets.append(
                    {
                        "opaque_id": opaque_id,
                        "url": f"/_blob/{opaque_id}",
                        "size_bytes": len(data),
                        "content_type": "text/plain",
                        "sha256": sha,
                        "source_sha256": sha,
                    }
                )
        environment = dict(os.environ)
        if golf == GOLF_LIVE_BUILT:
            environment["PYTHONPATH"] = DIST_PYTHON
        environment.update(env or {})
        done = subprocess.run(
            [golf, "--project", str(self.project.root), "page", "deliver", "--pending", pending_id, "--uploaded", "-"],
            input=json.dumps({"assets": assets}),
            capture_output=True,
            text=True,
            timeout=60,
            env=environment,
        )
        self.assertEqual(done.returncode, 0, done.stderr)
        delivered = json.loads(done.stdout)
        self.assertEqual(delivered["unmapped"], 0, delivered)
        return delivered["page"]

    def _written_records(self, page):
        self.assertEqual(page["next"], "write", page)
        records = []
        for call in page["write"]:
            self.assertEqual(call["tool"], "db_write_files")
            for entry in call["input"]["files"]:
                path = Path(entry["file_path"])
                self.assertTrue(path.is_absolute(), path)
                records.extend(json.loads(path.read_text())["records"])
        return records

    def test_page_record_upload_deliver_write_and_status(self):
        session = {"GOLF_PAGE_SESSION_ID": "record-flow"}
        first, code = self.project.cli("build", golf=GOLF_LIVE_BUILT, env=session)
        self.assertEqual(code, 0, first)
        prepared, code = self.project.cli(
            "page",
            "prepare",
            "--out",
            "record-stage",
            golf=GOLF_LIVE_BUILT,
            env={**session, "GOLF_LIVE_ASSETS": str(DIST / "live")},
        )
        self.assertEqual(code, 0, prepared)
        self.assertNotIn("page", prepared)
        self.assertIn("before uploading", prepared["audience_check"])
        self.set_height(7)
        newer, code = self.project.cli("build", golf=GOLF_LIVE_BUILT, env=session)
        self.assertEqual(code, 0, newer)
        self.assertNotEqual(first["fingerprint"], newer["fingerprint"])
        slug = "00000000-0000-4000-8000-0000000000aa"
        recorded, code = self.project.cli(
            "page",
            "record",
            "--url",
            "https://claude.ai/artifact/one",
            "--slug",
            slug,
            "--audience",
            "private",
            golf=GOLF_LIVE_BUILT,
            env=session,
        )
        self.assertEqual(code, 0, recorded)
        self.assertIn("before any later upload", recorded["audience_check"])
        self.assertEqual(recorded["page"]["next"], "upload")
        self.assertEqual(recorded["page"]["upload"][0]["input"]["slug"], slug)
        before_status, code = self.project.cli("page", "status", golf=GOLF_LIVE_BUILT, env=session)
        self.assertEqual(code, 0, before_status)
        self.assertEqual(before_status["assets"]["count"], 0)
        self.assertEqual(len(before_status["pending_send"]["unmapped_files"]), 1)

        written = self._deliver_page(recorded["page"], env=session)
        self.assertEqual(written["write"][0]["input"]["slug"], slug)
        self.assertEqual(written["acknowledgement"]["tool"], "db_get")
        records = self._written_records(written)
        checkpoint = next(record["data"] for record in records if record["type"] == "state_changed")
        self.assertEqual(checkpoint["catalog"]["models"][newer["artifact"]]["fingerprint"], newer["fingerprint"])
        self.assertEqual(written["acknowledgement"]["catalog_id"], checkpoint["catalog_id"])
        self.assertEqual(written["acknowledgement"]["models"], {newer["artifact"]: newer["fingerprint"]})

        after_status, code = self.project.cli("page", "status", golf=GOLF_LIVE_BUILT, env=session)
        self.assertEqual(code, 0, after_status)
        self.assertEqual(after_status["assets"]["count"], 1)
        self.assertIsNone(after_status["pending_send"])
        ack = after_status["acknowledgement"]
        self.assertEqual(ack["models"], {newer["artifact"]: newer["fingerprint"]})
        self.assertEqual(ack["catalog_id"], checkpoint["catalog_id"])
        self.assertIn("golf_context/runtime", ack["read"])

        sent, code = self.project.cli("page", "send", golf=GOLF_LIVE_BUILT, env=session)
        self.assertEqual(code, 0, sent)
        self.assertEqual(sent, {"page": None})

    def test_failed_build_and_render_emit_json_with_page_and_stderr(self):
        session = {"GOLF_PAGE_SESSION_ID": "fail-flow"}
        built, code = self.project.cli("build", golf=GOLF_LIVE_BUILT, env=session)
        self.assertEqual(code, 0, built)
        recorded, code = self.project.cli(
            "page",
            "record",
            "--url",
            "https://claude.ai/artifact/fail",
            "--audience",
            "private",
            golf=GOLF_LIVE_BUILT,
            env=session,
        )
        self.assertEqual(code, 0, recorded)
        self._deliver_page(recorded["page"], env=session)

        model_file = next((self.project.root / "src").glob("*/model.py"))
        original = model_file.read_text()
        try:
            model_file.write_text(original + "\nraise RuntimeError('broken geometry')\n")
            failed_build, code = self.project.cli("build", golf=GOLF_LIVE_BUILT, env=session)
            self.assertNotEqual(code, 0)
            self.assertIn("broken geometry", self.project.last_stderr)
            self.assertIn("error", failed_build)
            self.assertEqual(failed_build["page"]["next"], "write")
            records = self._written_records(failed_build["page"])
            self.assertTrue(any(r["type"] == "activity_finished" for r in records))
        finally:
            model_file.write_text(original)

        rebuilt, code = self.project.cli("build", golf=GOLF_LIVE_BUILT, env=session)
        self.assertEqual(code, 0, rebuilt)
        if rebuilt.get("page"):
            self._deliver_page(rebuilt["page"], env=session)

        failed_render, code = self.project.cli(
            "render",
            "--view",
            "iso",
            golf=GOLF_LIVE_BUILT,
            env={**session, "GOLF_RENDER_BROWSER": "none"},
        )
        self.assertNotEqual(code, 0)
        self.assertTrue(self.project.last_stderr.strip())
        self.assertIn("error", failed_render)
        self.assertEqual(failed_render["page"]["next"], "write")

    def test_remote_claude_setup_routes_to_the_stage_without_a_separate_check_page(self):
        env = {
            "CLAUDE_CODE_SESSION_ID": "",
            "CLAUDE_CODE_REMOTE": "",
            "CODEX_THREAD_ID": "",
            "GOLF_SETUP_CACHE": str(self.project.root / "setup-cache"),
        }
        waiting, code = self.project.cli("setup", "--harness", "claude-remote", env=env)
        self.assertEqual(code, 0, waiting)
        self.assertEqual(waiting["step"], "artifact")
        self.assertEqual(waiting["harness"], "claude-remote")
        self.assertNotIn("publish", waiting)
        self.assertNotIn("image", waiting)
        self.assertNotIn("tell_user", waiting)
        self.assertIn("golf page prepare --out", waiting["next"])
        self.assertIn("golf setup --page", waiting["next"])
        self.assertFalse((self.project.root / "golf_out/setup-check").exists())
        prepared, code = self.project.cli(
            "page", "prepare", "--out", "remote-stage", env={**env, "GOLF_LIVE_ASSETS": str(DIST / "live")}
        )
        self.assertEqual(code, 0, prepared)
        self.assertEqual(prepared["publish"]["entry"], "index.html")
        recorded, code = self.project.cli(
            "setup", "--page", "https://claude.ai/artifact/stage", "--audience", "private", env=env
        )
        self.assertEqual(code, 0, recorded)
        self.assertIn("golf_context/runtime", recorded["acknowledgement"]["read"])
        done, code = self.project.cli("setup", "--harness", "claude-remote", env=env)
        self.assertEqual(code, 0, done)
        self.assertTrue(done["complete"], done)
        self.assertEqual(done["profile"], "claude-artifact")
        detected, code = self.project.cli("setup", env={**env, "CLAUDE_CODE_REMOTE": "true"})
        self.assertEqual(code, 0, detected)
        self.assertEqual(detected["harness"], "claude-remote")
        self.assertEqual(detected["profile"], "claude-artifact")
        status, code = self.project.cli("live", "status", env={**env, "CLAUDE_CODE_REMOTE": "true"})
        self.assertEqual(code, 0, status)
        self.assertEqual(status["profile"], detected["profile"])
        obsolete = subprocess.run(
            [GOLF_LIVE, "--project", str(self.project.root), "setup", "--anyway"],
            capture_output=True,
            text=True,
            timeout=60,
            env={**os.environ, **env},
        )
        self.assertNotEqual(obsolete.returncode, 0)
        self.assertIn("unexpected argument '--anyway'", obsolete.stderr)

    def test_setup_page_private_alias_records_the_url(self):
        reply, code = self.project.cli(
            "setup",
            "--harness",
            "claude-remote",
            "--page",
            "https://claude.ai/artifact/alias",
            "--slug",
            "alias-slug",
            "--audience",
            "private",
        )
        self.assertEqual(code, 0, reply)
        status, code = self.project.cli("page", "status")
        self.assertEqual(code, 0, status)
        self.assertEqual(status["artifact_page"]["url"], "https://claude.ai/artifact/alias")
        self.assertEqual(status["artifact_page"]["audience"], "private")
        self.assertEqual(status["slug"], "alias-slug")

    def test_page_audience_and_session_guards_and_prepare(self):
        def command(*args, session="session-a"):
            return subprocess.run(
                [GOLF_LIVE, "--project", str(self.project.root), *args],
                capture_output=True,
                text=True,
                timeout=60,
                env={**os.environ, "GOLF_PAGE_SESSION_ID": session},
            )

        denied = command("page", "record", "--url", "https://claude.ai/artifact/one", "--audience", "org")
        self.assertNotEqual(denied.returncode, 0)
        self.assertIn("ask the user", denied.stderr)
        denied_users = command("page", "record", "--url", "https://claude.ai/artifact/one", "--audience", "users")
        self.assertNotEqual(denied_users.returncode, 0)
        self.assertIn("ask the user", denied_users.stderr)
        private = command("page", "record", "--url", "https://claude.ai/artifact/one", "--audience", "private")
        self.assertEqual(private.returncode, 0, private.stderr)
        reused = command("page", "record", "--url", "https://claude.ai/artifact/one", "--audience", "private")
        self.assertEqual(reused.returncode, 0, reused.stderr)
        self.assertIn("before publishing", json.loads(reused.stdout)["audience_check"])
        other = command(
            "page", "record", "--url", "https://claude.ai/artifact/two", "--audience", "private", session="session-b"
        )
        self.assertNotEqual(other.returncode, 0)
        self.assertIn("another session", other.stderr)
        send = command("page", "send", "--full", session="session-b")
        self.assertNotEqual(send.returncode, 0)
        self.assertIn("another session", send.stderr)
        missing_title = command(
            "page",
            "record",
            "--url",
            "https://claude.ai/artifact/two",
            "--audience",
            "public",
            "--confirmed-by-user",
            "--replace-other-session",
            session="session-b",
        )
        self.assertNotEqual(missing_title.returncode, 0)
        self.assertIn("--title", missing_title.stderr)
        confirmed = command(
            "page",
            "record",
            "--url",
            "https://claude.ai/artifact/two",
            "--audience",
            "public",
            "--title",
            "Public model",
            "--confirmed-by-user",
            "--replace-other-session",
            session="session-b",
        )
        self.assertEqual(confirmed.returncode, 0, confirmed.stderr)
        prepared, code = self.project.cli(
            "page",
            "prepare",
            "--out",
            "stage-page",
            env={"GOLF_LIVE_ASSETS": str(DIST / "live"), "GOLF_PAGE_SESSION_ID": "session-b"},
        )
        self.assertEqual(code, 0, prepared)
        self.assertTrue(Path(prepared["publish"]["files"]["history.js"]).is_file())
        self.assertNotIn("live.html", prepared["publish"]["files"])

    def test_page_without_session_id_never_sends_to_a_stored_url(self):
        no_session = {
            name: value
            for name, value in os.environ.items()
            if name not in ("GOLF_PAGE_SESSION_ID", "CLAUDE_CODE_SESSION_ID", "CODEX_THREAD_ID")
        }

        def command(root, *args, env=None):
            return subprocess.run(
                [GOLF_LIVE, "--project", str(root), *args],
                capture_output=True,
                text=True,
                timeout=60,
                env={**no_session, **(env or {})},
            )

        url = "https://claude.ai/artifact/old"
        recorded = command(self.project.root, "page", "record", "--url", url, "--audience", "private")
        self.assertEqual(recorded.returncode, 0, recorded.stderr)
        denied = command(self.project.root, "page", "send", "--full")
        self.assertNotEqual(denied.returncode, 0)
        self.assertIn("publish a new page", denied.stderr)
        self.assertIn("page record --url", denied.stderr)
        prepared = command(
            self.project.root, "page", "prepare", "--out", "new-stage", env={"GOLF_LIVE_ASSETS": str(DIST / "live")}
        )
        self.assertEqual(prepared.returncode, 0, prepared.stderr)
        self.assertTrue(
            Path(json.loads(prepared.stdout)["publish"]["file_path"]).samefile(self.project.root / "pages/index.html")
        )
        reused = command(self.project.root, "page", "record", "--url", url, "--audience", "private")
        self.assertEqual(reused.returncode, 0, reused.stderr)
        self.assertIn("before publishing", json.loads(reused.stdout)["audience_check"])
        fresh = command(
            self.project.root, "page", "prepare", "--out", "fresh-stage", env={"GOLF_LIVE_ASSETS": str(DIST / "live")}
        )
        self.assertEqual(fresh.returncode, 0, fresh.stderr)
        self.assertIn("Publish a new page", json.loads(fresh.stdout)["audience_check"])
        self.assertTrue(
            Path(json.loads(fresh.stdout)["publish"]["file_path"]).samefile(self.project.root / "pages/index.html")
        )

        other_root = Project()
        try:
            initialized, code = other_root.cli("init", "--venv", str(self.sdk), env=self.init_env, golf=GOLF_LIVE_BUILT)
            self.assertEqual(code, 0, initialized)
            known = command(
                other_root.root,
                "page",
                "record",
                "--url",
                url,
                "--audience",
                "private",
                env={"GOLF_PAGE_SESSION_ID": "previous"},
            )
            self.assertEqual(known.returncode, 0, known.stderr)
            denied = command(other_root.root, "page", "send", "--full", "--replace-other-session")
            self.assertNotEqual(denied.returncode, 0)
            self.assertIn("publish a new page", denied.stderr)
            fresh = command(
                other_root.root, "page", "prepare", "--out", "new-stage", env={"GOLF_LIVE_ASSETS": str(DIST / "live")}
            )
            self.assertEqual(fresh.returncode, 0, fresh.stderr)
            self.assertIn("Publish a new page", json.loads(fresh.stdout)["audience_check"])
        finally:
            other_root.remove()

    def test_live_stage_route_and_open_reply(self):
        environment = {**os.environ, "GOLF_LIVE_ASSETS": str(DIST / "live")}
        process = subprocess.Popen(
            [GOLF_LIVE, "--project", str(self.project.root), "live", "open"],
            env=environment,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            start_new_session=True,
        )
        try:
            status_file = self.project.root / ".golf/live/live-status.json"
            deadline = time.monotonic() + 30
            while not status_file.is_file():
                self.assertIsNone(process.poll(), "live open exited before serving")
                self.assertLess(time.monotonic(), deadline, "live page did not start")
                time.sleep(0.05)
            status, code = self.project.cli("live", "status", env=environment)
            self.assertEqual(code, 0, status)
            stage = status["url"]
            self.assertIsNone(status["renderer_stage"], "opening a page is not a renderer signal")
            generation = status["generation"]
            self.assertIsInstance(generation, str)
            with urllib.request.urlopen(stage + "state", timeout=10) as response:
                self.assertEqual(json.load(response)["generation"], generation, "pages read the generation")
            selection = {
                "format": 6,
                "generation": generation,
                "version": 1,
                "at": int(time.time() * 1000),
                "groups": [
                    {
                        "colour": "blue",
                        "entities": [],
                        "references": [
                            {"kind": "plane", "name": "blue plane 1", "origin": [1, 2, 3], "normal": [0, 0, 1]}
                        ],
                    }
                ],
                "tree": {"selected": {"artifact": "bracket", "fingerprint": "abc", "model": "bracket"}, "hidden": []},
                "revisions": None,
                "sections": [
                    {"name": "user", "plane": [0, 0, 1, 2], "by": "user", "on": False},
                    {"name": "cut", "plane": [1, 0, 0, 3], "by": "agent", "on": True},
                ],
                "omitted": 0,
                "unsupported": 0,
            }
            event = urllib.request.Request(
                stage + "event",
                data=json.dumps({"action": "selection", "value": selection}).encode(),
                headers={"Content-Type": "application/json", "Origin": stage.rstrip("/")},
                method="POST",
            )
            with urllib.request.urlopen(event, timeout=3) as response:
                self.assertEqual(response.status, 200)
            for old_format in (1, 2, 3, 4, 5, 7):
                obsolete = urllib.request.Request(
                    stage + "event",
                    data=json.dumps({"action": "selection", "value": {"format": old_format}}).encode(),
                    headers={"Content-Type": "application/json", "Origin": stage.rstrip("/")},
                    method="POST",
                )
                with self.assertRaises(urllib.error.HTTPError) as refused:
                    urllib.request.urlopen(obsolete, timeout=3)
                self.assertEqual(refused.exception.code, 400)
                self.assertIn(
                    "golf selection requires format 6; reload the page to replace an older selection",
                    refused.exception.read().decode(),
                )
            broken = {**selection, "sections": [{"name": "user", "plane": [0, 0, 2, 0], "by": "user", "on": True}]}
            invalid = urllib.request.Request(
                stage + "event",
                data=json.dumps({"action": "selection", "value": broken}).encode(),
                headers={"Content-Type": "application/json", "Origin": stage.rstrip("/")},
                method="POST",
            )
            with self.assertRaises(urllib.error.HTTPError) as refused:
                urllib.request.urlopen(invalid, timeout=3)
            self.assertEqual(refused.exception.code, 400)
            self.assertIn("selection requires a valid format 6 record or null", refused.exception.read().decode())
            received, code = self.project.cli("live", "selection", env=environment)
            self.assertEqual(received, {"golf_selection": selection})
            prompt = {"hook_event_name": "UserPromptSubmit", "session_id": "prompt-test"}

            def prompt_hook():
                return subprocess.run(
                    [GOLF_LIVE, "--project", str(self.project.root), "live", "hook", "--prompt"],
                    input=json.dumps(prompt),
                    capture_output=True,
                    text=True,
                    env=environment,
                    timeout=10,
                )

            first = prompt_hook()
            self.assertEqual(first.returncode, 0, first.stderr)
            self.assertEqual(
                json.loads(first.stdout),
                {
                    "hookSpecificOutput": {
                        "hookEventName": "UserPromptSubmit",
                        "additionalContext": "The user's selection on the golf page (format 6):\n"
                        + json.dumps(selection, separators=(",", ":"), sort_keys=True)
                        + '\nSection "user" (user, off): [0,0,1,2]\nSection "cut" (agent, on): [1,0,0,3]',
                    }
                },
            )
            again = prompt_hook()
            self.assertEqual(again.returncode, 0, again.stderr)
            self.assertEqual(again.stdout, "")

            def renderer_event(state, reason):
                request = urllib.request.Request(
                    stage + "event",
                    data=json.dumps(
                        {
                            "action": "project_display",
                            "generation": generation,
                            "page": "stage",
                            "catalog_id": None,
                            "models": {},
                            "renderer": {"status": state, "error": reason},
                        }
                    ).encode(),
                    headers={"Content-Type": "application/json", "Origin": stage.rstrip("/")},
                    method="POST",
                )
                with urllib.request.urlopen(request, timeout=3) as response:
                    self.assertEqual(response.status, 200)

            renderer_event("failed", "WebGL context lost")
            failed, code = self.project.cli("live", "status", env=environment)
            self.assertEqual(code, 0, failed)
            self.assertEqual(failed["renderer_stage"]["status"], "failed")
            self.assertEqual(failed["renderer_stage"]["generation"], generation)
            self.assertIn("Renderer stage failed: WebGL context lost.", failed["renderer_message"])
            first_failure = prompt_hook()
            self.assertIn(
                "Renderer stage failed: WebGL context lost.",
                json.loads(first_failure.stdout)["hookSpecificOutput"]["additionalContext"],
            )
            self.assertEqual(prompt_hook().stdout, "")
            renderer_event("ready", None)
            restored, code = self.project.cli("live", "status", env=environment)
            self.assertEqual(code, 0, restored)
            self.assertEqual(restored["renderer_stage"]["status"], "ready")
            self.assertNotIn("renderer_message", restored)
            self.assertEqual(prompt_hook().stdout, "")
            renderer_event("failed", "WebGL context lost")
            self.assertIn("Renderer stage failed", prompt_hook().stdout)
            self.assertEqual(stage, status["url"])
            self.assertNotIn("full_page_url", status)
            self.assertIn(status["profile"], ("claude-live", "codex-live"))
            self.assertIsInstance(status["browser_reachable"], bool)
            with urllib.request.urlopen(stage, timeout=3) as response:
                self.assertEqual(response.status, 200)
                html = response.read().decode()
                self.assertIn('src="./stage.js"', html)
            self.assertIn('src="/dev-reload.js"', html)
            with urllib.request.urlopen(stage + "index.html", timeout=3) as response:
                self.assertEqual(response.read().decode(), html)
            for path in ("stage.js", "selection.js", "components/viewer.js", "components/selection.js", "golf-feed.js"):
                with urllib.request.urlopen(stage + path, timeout=3) as response:
                    self.assertEqual(response.status, 200)
            attached, code = self.project.cli("live", "open", env=environment)
            self.assertEqual(code, 0, attached)
            self.assertEqual(attached["url"], stage)
            self.assertTrue(attached["already_running"])
            remote, code = self.project.cli("live", "status", env={**environment, "SSH_CONNECTION": "remote"})
            self.assertEqual(code, 0, remote)
            self.assertFalse(remote["browser_reachable"])
            self.assertIn("renderer stage reachable", remote["browser_reachability"])
            self.assertNotIn("images in chat", remote["browser_reachability"])
            codex, code = self.project.cli(
                "live",
                "status",
                env={
                    **environment,
                    "CODEX_THREAD_ID": "remote-thread",
                    "CODEX_HOME": str(self.project.root / "missing-codex-home"),
                },
            )
            self.assertEqual(code, 0, codex)
            self.assertEqual(codex["profile"], "codex-live")
            self.assertFalse(codex["browser_reachable"])
            fake_claude = self.project.root / "fake-claude"
            fake_claude.write_text("#!/bin/sh\nprintf '2.1.325 (Claude Code)\\n'\n")
            fake_claude.chmod(0o755)
            claude_env = {
                **environment,
                "CLAUDE_CODE_SESSION_ID": "stage-test",
                "CLAUDE_CODE_EXECPATH": str(fake_claude),
            }
            checked, code = self.project.cli("live", "open", env=claude_env)
            self.assertEqual(code, 0, checked)
            self.assertIn("Stop and UserPromptSubmit hooks installed", checked["hook_setup"])
            settings = self.project.root / ".claude/settings.local.json"
            self.assertTrue(settings.is_file())
            installed = json.loads(settings.read_text())
            self.assertEqual(set(installed["hooks"]), {"Stop", "UserPromptSubmit"})
            removed, code = self.project.cli("live", "hook", "--remove", env=claude_env)
            self.assertEqual(code, 0, removed)
            self.assertTrue(removed["changed"])
        finally:
            stop_run(process)
            if process.stderr is not None:
                process.stderr.close()

    def test_live_selection_without_a_server_is_null(self):
        selection, code = self.project.cli("live", "selection")
        self.assertEqual(code, 0, selection)
        self.assertEqual(selection, {"golf_selection": None})

    def test_serve_is_not_a_command(self):
        done = subprocess.run(
            [GOLF_LIVE, "--project", str(self.project.root), "serve"],
            capture_output=True,
            text=True,
            timeout=60,
        )
        self.assertEqual(done.returncode, 64)
        self.assertIn("unrecognized subcommand 'serve'", done.stderr)

    def init_project(self, root):
        reply, code = self.project.cli(
            "init", str(root), "--venv", str(self.sdk), env=self.init_env, golf=GOLF_LIVE_BUILT
        )
        self.assertEqual(code, 0, reply)
        self.assertEqual(Path(reply["project"]), root.resolve())
        return reply

    def test_init_creates_project_sources_and_leaves_skill_delivery_to_the_plugin(self):
        root = self.project.root
        self.assertTrue(list((root / "src").glob("*/model.py")))
        self.assertTrue(list((root / "src").glob("*/visibility.py")))
        self.assertTrue(list((root / "tests").glob("test_*.py")))
        self.assertTrue((root / "pages/index.html").is_file())
        self.assertFalse((root / ".agents/skills").exists())
        self.assertFalse((root / ".claude/skills").exists())

    def test_repeated_init_preserves_edited_model_and_page_source(self):
        root = self.project.root
        (model,) = (root / "src").glob("*/model.py")
        model.write_text(model.read_text() + "\n# project edit\n")
        page = root / "pages/index.html"
        page.write_text("<main>Custom project page</main>\n")
        before = {path: path.read_bytes() for path in (model, page, root / "pyproject.toml", root / ".gitignore")}
        self.init_project(root)
        self.assertEqual(before, {path: path.read_bytes() for path in before})

    def test_init_reuses_a_parent_repository(self):
        root = self.project.root
        child = root / "subproject"
        self.init_project(child)
        self.assertFalse((child / ".git").exists())
        top = subprocess.check_output(["git", "-C", child, "rev-parse", "--show-toplevel"], text=True)
        self.assertEqual(Path(top.strip()).resolve(), root.resolve())

    def test_init_preserves_an_existing_gitfile(self):
        root = self.project.root
        checkout = root / "second-checkout"
        subprocess.run(
            ["git", "init", "--quiet", "--separate-git-dir", str(root / "git-data"), str(checkout)], check=True
        )
        pointer = checkout / ".git"
        before = pointer.read_bytes()
        self.init_project(checkout)
        self.assertEqual(pointer.read_bytes(), before)
        top = subprocess.check_output(["git", "-C", checkout, "rev-parse", "--show-toplevel"], text=True)
        self.assertEqual(Path(top.strip()).resolve(), checkout.resolve())

    def test_init_merges_unrelated_pyproject_tables_and_ignore_rules(self):
        root = self.project.root / "custom"
        root.mkdir()
        config = root / "pyproject.toml"
        config.write_text("[tool.example]\nowner='local'\n")
        (root / ".gitignore").write_text("measurements.csv\n")
        self.init_project(root)
        project = tomllib.loads(config.read_text())
        self.assertEqual(project["tool"]["example"], {"owner": "local"})
        self.assertIn(project["tool"]["golf"]["default"], project["tool"]["golf"]["models"])
        for name in ("measurements.csv", "build/model/manifest.json", ".venv/bin/python", ".golf/local"):
            ignored = subprocess.run(["git", "-C", root, "check-ignore", "--quiet", name])
            self.assertEqual(ignored.returncode, 0, name)
        for name in ("pyproject.toml", "pages/index.html"):
            self.assertEqual(subprocess.run(["git", "-C", root, "check-ignore", "--quiet", name]).returncode, 1, name)

    def test_headless_setup_check_does_not_build_a_project_model(self):
        root = self.project.root
        result, code = self.project.cli("setup", "--check", "--no-page", "--harness", "other")
        self.assertEqual(code, 0, result)
        self.assertTrue(result["complete"])
        self.assertFalse(result["page"])
        self.assertFalse((root / "build").exists())

    def test_transfer_is_first_generated_when_exported(self):
        built, code = self.project.cli("build", golf=GOLF_LIVE_BUILT)
        self.assertEqual(code, 0, built)
        self.assertFalse(list(Path(built["model"]).rglob("*.golf-transfer")))
        self.assertFalse(list(Path(built["model"]).rglob("*.golf-index")))
        self.assertFalse((self.project.root / ".golf/page-files").exists())
        page_files, code = self.project.cli("page", "files", built["artifact"], golf=GOLF_LIVE_BUILT)
        self.assertEqual(code, 0, page_files)
        self.assertEqual(page_files["fingerprint"], built["fingerprint"])
        self.assertTrue((self.project.root / ".golf/page-files" / page_files["index"]).is_file())
        self.assertTrue(page_files["parts"])
        for part_sha in page_files["parts"]:
            self.assertTrue((self.project.root / ".golf/page-files" / part_sha).is_file())
        self.assertFalse(list(Path(built["model"]).rglob("*.golf-transfer")))
        self.assertFalse(list(Path(built["model"]).rglob("*.golf-index")))
        transfer, code = self.project.cli("export", "transfer", golf=GOLF_LIVE_BUILT)
        self.assertEqual(code, 0, transfer)
        data = Path(transfer["file"]).read_bytes()
        self.assertEqual(transfer["fingerprint"], built["fingerprint"])
        self.assertEqual(len(data), transfer["bytes"])
        self.assertTrue(data.startswith(b"GOLFTRNS"))

    def test_saved_transfer_bytes_match_across_live_requests_and_cli(self):
        root = self.project.root
        built, code = self.project.cli("build", golf=GOLF_LIVE_BUILT)
        self.assertEqual(code, 0, built)
        (root / "other.py").write_text("from golf_py import Part\n\ndef build():\n    return Part.cuboid(2, 3, 4)\n")
        other, code = self.project.cli("build", "other.py:build", "--out", "build/other", golf=GOLF_LIVE_BUILT)
        self.assertEqual(code, 0, other)
        self.assertNotEqual(built["fingerprint"], other["fingerprint"])

        env = {**os.environ, "GOLF_LIVE_ASSETS": str(DIST / "live")}
        with subprocess.Popen(
            [GOLF_LIVE_BUILT, "--project", str(root), "live", "open"],
            env=env,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            start_new_session=True,
        ) as process:
            try:
                status_path = root / ".golf/live/live-status.json"
                deadline = time.monotonic() + 30
                while not status_path.exists():
                    self.assertIsNone(process.poll(), "live server exited before serving")
                    self.assertLess(time.monotonic(), deadline, "live server did not start")
                    time.sleep(0.05)
                status, code = self.project.cli("live", "status", golf=GOLF_LIVE_BUILT)
                self.assertEqual(code, 0, status)
                stage = status["url"]
                with urllib.request.urlopen(stage + "golf/project.json", timeout=5) as response:
                    catalog = json.load(response)
                paths = {model["fingerprint"]: model["geometry"].lstrip("/") for model in catalog["models"].values()}
                self.assertTrue(paths[built["fingerprint"]].endswith(".golf-index"))

                def fetch(build):
                    with urllib.request.urlopen(stage + paths[build["fingerprint"]], timeout=10) as response:
                        return response.read()

                other_index = fetch(other)
                built_index = fetch(built)
                self.assertNotEqual(other_index, built_index)
                self.assertEqual(fetch(built), built_index)

                # Running `golf page files` after the server created the entry reuses it with no new files.
                page_files_dir = root / ".golf/page-files"
                before_files = {p: p.stat().st_mtime_ns for p in page_files_dir.rglob("*") if p.is_file()}
                cli_files, code = self.project.cli("page", "files", built["artifact"], golf=GOLF_LIVE_BUILT)
                self.assertEqual(code, 0, cli_files)
                after_files = {p: p.stat().st_mtime_ns for p in page_files_dir.rglob("*") if p.is_file()}
                self.assertEqual(before_files, after_files)
                self.assertEqual(hashlib.sha256(built_index).hexdigest(), cli_files["index"])
                for part_sha in cli_files["parts"]:
                    with urllib.request.urlopen(stage + f"files/{part_sha}", timeout=10) as response:
                        self.assertEqual(response.headers.get("Cache-Control"), "private, max-age=31536000, immutable")
                        part_bytes = response.read()
                    self.assertEqual(hashlib.sha256(part_bytes).hexdigest(), part_sha)
                    self.assertEqual(part_bytes, (page_files_dir / part_sha).read_bytes())
            finally:
                stop_run(process)

    def test_export_of_a_missing_part_preserves_an_existing_step_file(self):
        built, code = self.project.cli("build", golf=GOLF_LIVE_BUILT)
        self.assertEqual(code, 0, built)
        destination = self.project.root / "deliverables/base.step"
        exported, code = self.project.cli(
            "export", "step", "--part", "base", "--out", str(destination), golf=GOLF_LIVE_BUILT
        )
        self.assertEqual(code, 0, exported)
        before = destination.read_bytes()
        self.assertIn(b"ISO-10303-21", before)
        failed = subprocess.run(
            [
                GOLF_LIVE_BUILT,
                "--project",
                str(self.project.root),
                "export",
                "step",
                "--part",
                "missing",
                "--out",
                str(destination),
            ],
            capture_output=True,
            text=True,
            timeout=30,
        )
        self.assertNotEqual(failed.returncode, 0)
        self.assertIn("missing", failed.stderr)
        self.assertEqual(destination.read_bytes(), before)

    def test_bundle_refuses_numeric_selector(self):
        done = subprocess.run(
            [GOLF_LIVE, "--project", str(self.project.root), "bundle", "--out", "out", "--version", "1"],
            capture_output=True,
            text=True,
        )
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("--version", done.stderr)
        self.assertFalse((self.project.root / "out").exists())

    def test_installed_example_reviews_step_revisions(self):
        (self.project.root / "step").mkdir()
        (self.project.root / "example_inputs.py").write_text(
            "from golf_py import Part, Location, export_step_file\n"
            "a = Part.cuboid(40, 30, 8)\n"
            "b = Part.cuboid(40, 30, 6)\n"
            'export_step_file(a, "step/rev-a.step")\n'
            'export_step_file(b, "step/rev-b.step")\n'
            "block = Part.cuboid(4, 4, 4, at=Location.translation(20, 15, 0))\n"
            "foam = Part.cuboid(4, 4, 4, at=Location.translation(-20, -15, 0))\n"
            # A part named as the starter names its diff, away from the rest.
            "tag = Part.cuboid(1, 1, 1, at=Location.translation(60, 0, 0))\n"
            'tag.set_name("delta")\n'
            'a.set_name("plate")\n'
            'block.set_name("blok")\n'
            'foam.set_name("foam")\n'
            'export_step_file([a, block, foam, tag], "step/asm-a.step")\n'
            'b.set_name("plate")\n'
            'block.set_name("block")\n'
            'export_step_file([b, block, tag], "step/asm-b.step")\n'
        )
        subprocess.run([sys.executable, "example_inputs.py"], cwd=self.project.root, check=True)

        def analyse(workflow):
            script = """
import json, runpy, sys
from golf_py import Axis
from golf_live_worker.artifact import ModelArtifact, save_model
workflow = sys.argv[1]
entries = runpy.run_path(workflow + ".py")
save_model("build/" + workflow, entries["build"](), {})
model = ModelArtifact("build/" + workflow).load()
result = entries["analyse"](model)
b = model["parts"]["bodyB"]
visual = entries["measured"](b, list(b.faces().parallel_to(b, Axis.Z)), "minimumDistance")
print(json.dumps([result["evidence"], result["page"], visual]))
"""
            result = subprocess.run(
                [sys.executable, "-c", script, workflow], cwd=self.project.root, text=True, capture_output=True
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            return json.loads(result.stdout)

        prepared, code = self.project.cli(
            "page", "prepare", "--out", "example-stage", env={"GOLF_LIVE_ASSETS": str(DIST / "live")}
        )
        self.assertEqual(code, 0, prepared)
        skills = self.project.root / ".golf/pages"
        starter = (skills / "review/review.py").read_text()
        # The starter's helper measures in the run, for a visual the page shows at once.
        (self.project.root / "review.py").write_text(starter)
        review, data, visual = analyse("review")
        self.assertEqual((visual["kind"], visual["unit"]), ("measure", "mm"))
        self.assertAlmostEqual(visual["value"], 6, places=6)
        self.assertEqual(data["parts"], {"before": "bodyA", "after": "bodyB"})
        native = review["diffs"][0]
        self.assertEqual(data["diff"]["name"], native["name"])
        # The revision faces each region face lies on.
        faces = data["diff"]["faces"]
        self.assertEqual(set(faces), set(native["parts"]))
        self.assertTrue(
            all(
                set(on) <= {"bodyA", "bodyB"} and all(isinstance(ids, list) and ids for ids in on.values())
                for region in faces.values()
                for on in region.values()
            )
        )
        self.assertEqual(data["questions"], [])
        self.assertEqual(data["findings"], [])
        # The sweep: each slab the thinner plate lost, and the 6 mm wall left at it.
        sweep = data["sweep"]
        self.assertEqual((sweep["checks"], sweep["bores"]), (["changes", "walls", "holes"], 0))
        self.assertEqual(
            [(e["id"], round(e["wall"][0], 9)) for e in sweep["entries"]],
            [(["region", "delta/removed[0]"], 6.0), (["region", "delta/removed[1]"], 6.0)],
        )
        # An assembly in two revisions: the plate under review, a block renamed between them, a part
        # named "delta" shown as delta_2, and a foam the later revision lacks, carried forward.
        (self.project.root / "spin.py").write_text(
            (skills / "spin/spin.py")
            .read_text()
            .replace("rev-a.step", "asm-a.step")
            .replace("rev-b.step", "asm-b.step")
            .replace(
                'review_part = {"before": None, "after": None}', 'review_part = {"before": "plate", "after": "plate"}'
            )
            .replace("matches = {}", 'matches = {"blok": "block"}')
        )
        spin, data, _ = analyse("spin")
        sweep = data["sweep"]
        carried = "foam (Rev A, carried)"
        self.assertEqual((sweep["parts"], sweep["carried"]), (["bodyB", "block", "delta_2", carried], [carried]))
        contacts = {tuple(e["id"]): e for e in sweep["entries"] if e["check"] == "contacts"}
        self.assertEqual(
            [(e["what"], e["clash"]) for e in contacts.values()],
            [
                ("overlap between bodyB and block, in both revisions", "clash-bodyB-block"),
                (f"overlap between bodyB and {carried}, in both revisions", f"clash-bodyB-{carried}"),
            ],
        )
        self.assertIn("clash-bodyB-block[0]", [part["name"] for part in spin["parts"]])
        self.assertEqual(contacts[("contact", "bodyB", "block")]["after"]["uncertainty"], 0.0)
        self.assertAlmostEqual(contacts[("contact", "bodyB", "block")]["after"]["volume"], 16, places=9)
        # The carried foam is a question on its overlap.
        question = next(item for item in data["pool"] if item["id"] == "carried-1")
        self.assertEqual(
            (question["part"], question["visual"]),
            (carried, {"kind": "clash", "name": f"clash-bodyB-{carried}", "between": ["bodyB", carried]}),
        )
        pool = data["pool"]
        self.assertEqual([item["id"] for item in pool], ["mates", "carried-1"])
        self.assertEqual(data["brief"], {"read": "Both", "said": "", "answers": []})
        self.assertTrue(all(item["sentence"].endswith("?") for item in pool))
        # The later file alone, reviewed as it stands: each part's thinnest wall and every overlap.
        (self.project.root / "review.py").write_text(
            starter.replace('before_file = "step/rev-a.step"', "before_file = None")
            .replace("rev-b.step", "asm-b.step")
            .replace(
                'review_part = {"before": None, "after": None}', 'review_part = {"before": None, "after": "plate"}'
            )
        )
        review, data, _ = analyse("review")
        self.assertEqual((data["parts"], "diff" in data, data["sweep"]["revisions"]), ({"after": "bodyB"}, False, 1))
        self.assertEqual(
            [(e["id"], round(e["wall"][0], 9) if e.get("wall") else e["what"]) for e in data["sweep"]["entries"]],
            [
                (["wall", "bodyB"], 6.0),
                (["wall", "block"], 4.0),
                (["wall", "delta_2"], 1.0),
                (["contact", "bodyB", "block"], "overlap between bodyB and block"),
            ],
        )
        self.assertEqual(data["questions"], [])

    def test_bundle_reports_missing_saved_model(self):
        done = subprocess.run(
            [
                GOLF_LIVE_BUILT,
                "--project",
                str(self.project.root),
                "bundle",
                "--model",
                "build/missing",
                "--out",
                "missing-bundle",
            ],
            capture_output=True,
            text=True,
        )
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("golf build", done.stderr)
        self.assertFalse((self.project.root / "missing-bundle").exists())

    def test_mesh_exports_write_the_requested_formats(self):
        built, code = self.project.cli("build", golf=GOLF_LIVE_BUILT)
        self.assertEqual(code, 0, built)
        for fmt in ("stl", "glb"):
            reply, code = self.project.cli("export", fmt, "--part", "base", golf=GOLF_LIVE_BUILT)
            self.assertEqual(code, 0, reply)
            data = Path(reply["file"]).read_bytes()
            self.assertEqual(reply["bytes"], len(data))
            self.assertEqual(reply["fingerprint"], built["fingerprint"])
            if fmt == "glb":
                self.assertEqual(data[:4], b"glTF")
            else:
                triangles = int.from_bytes(data[80:84], "little")
                self.assertGreater(triangles, 0)
                self.assertEqual(len(data), 84 + 50 * triangles)

    def test_a_size_that_is_not_width_by_height_in_range_is_refused(self):
        for size in ("200", "2000xabc", "8x8", "800x5000"):
            done = subprocess.run(
                [GOLF_LIVE, "--project", str(self.project.root), "render", "--size", size],
                capture_output=True,
                text=True,
                timeout=60,
            )
            self.assertNotEqual(done.returncode, 0, size)
            self.assertIn("is not a width and height", done.stderr, size)

    def test_validate_refuses_a_nonpositive_chord_on_a_saved_part(self):
        built, code = self.project.cli("build", golf=GOLF_LIVE_BUILT)
        self.assertEqual(code, 0, built)
        refused = subprocess.run(
            [GOLF_LIVE_BUILT, "--project", str(self.project.root), "validate", "base", "--chord", "0"],
            text=True,
            capture_output=True,
            timeout=30,
        )
        self.assertNotEqual(refused.returncode, 0)
        self.assertIn("chord", refused.stderr)
        accepted, code = self.project.cli("validate", "base", "--chord", "0.1", golf=GOLF_LIVE_BUILT)
        self.assertEqual(code, 0, accepted)
        self.assertEqual(accepted["model_fingerprint"], built["fingerprint"])

    def test_docs_prints_markdown(self):
        def docs(*args):
            done = subprocess.run([GOLF_LIVE, "docs", *args], capture_output=True, text=True, timeout=60)
            return done.stdout, done.stderr, done.returncode

        listed, _, code = docs()
        self.assertEqual(code, 0)
        self.assertIn("- `workflow`: ", listed)
        self.assertIn("- `live`: ", listed)
        live, _, code = docs("live")
        self.assertEqual(code, 0)
        for command in ("open", "status", "reply", "selection", "stop"):
            self.assertIn(f"golf live {command}", live)
        for removed in ("message", "close"):
            self.assertNotIn(f"golf live {removed}", live)
        api, _, code = docs("api")
        replied, _ = self.project.cli("docs", "api", "--json")
        self.assertEqual((code, api), (0, replied["text"]))
        _, error, code = docs("nothing")
        self.assertEqual(code, 1)
        self.assertIn("there is no section", error)


class SavedProject(InitializedProject):
    def setUp(self):
        super().setUp()
        self.root = self.project.root
        (self.root / "measure.py").write_text(
            "def analyse(model):\n    return {'volume': model['part'].volume(), 'tag': model['tag']}\n"
        )

    def command(self, *args, env=None):
        value, code = self.project.cli(*args, env=env, golf=GOLF_LIVE_BUILT)
        self.assertEqual(code, 0, value)
        return value

    def build(self):
        return self.command("build", "reader.py:build", "--out", "build/imported")

    def check_model(self, built, volume, tag):
        result = self.command("analyse", "measure.py:analyse", "--model", built["model"])
        self.assertEqual(result["inputs"], {"model": built["fingerprint"]})
        self.assertAlmostEqual(result["result"]["volume"], volume, places=5)
        self.assertEqual(result["result"]["tag"], tag)

    def start(self, *args, env=None):
        process = subprocess.Popen(
            [GOLF_LIVE_BUILT, "--project", str(self.root), *args],
            env={**os.environ, "PYTHONPATH": DIST_PYTHON, **(env or {})},
            text=True,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )

        def cleanup():
            if process.poll() is None:
                process.kill()
            process.communicate()

        self.addCleanup(cleanup)
        return process


class SavedComparisons(SavedProject):
    def test_comparison_recipes_in_the_public_skills(self):
        skills = Path(os.environ["GOLF_SKILL_MARKDOWN"])
        config = self.root / "pyproject.toml"
        for document in ["golf-cad/SKILL.md", "golf-review/reference/compare.md"]:
            markdown = (skills / document).read_text()
            for snippet in markdown.split("```")[1::2]:
                language, _, body = snippet.partition("\n")
                code = textwrap.dedent(body).strip() + "\n"
                if language == "python" and code.startswith("# src/"):
                    filename = code.splitlines()[0].removeprefix("# src/")
                    (self.root / "src" / filename).write_text(code)
                if language == "toml" and code.startswith(
                    (
                        "[tool.golf.models.plate]",
                        "[tool.golf.models.small-boss]",
                        "[tool.golf.models.plate-v1]",
                        "[tool.golf.analyses.boss-change]",
                    )
                ):
                    with config.open("a") as stream:
                        stream.write("\n" + code)

        # Count native matcher calls inside the recipes without changing the binding.
        for filename, function in [("check_boss.py", "analyse"), ("compare_plate.py", "build")]:
            with (self.root / "src" / filename).open("a") as stream:
                stream.write(f"""
import functools
import sys

recipe = {function}

@functools.wraps(recipe)
def {function}(*args, **inputs):
    def count(frame, event, arg):
        if event == "c_call" and getattr(arg, "__name__", None) == "compare_entities":
            with open("comparison-calls", "a") as log:
                log.write("x")

    previous = sys.getprofile()
    sys.setprofile(count)
    try:
        return recipe(*args, **inputs)
    finally:
        sys.setprofile(previous)
""")
        calls = self.root / "comparison-calls"
        runtime = {"GOLF_LAUNCHER_PYTHON": str(self.sdk / "bin/python")}
        change = self.command("analyse", "boss-change", env=runtime)["result"]
        self.assertAlmostEqual(change["before_mm2"], 1200)
        self.assertAlmostEqual(change["covered_mm2"], 16 * math.pi)
        self.assertFalse(calls.exists())

        # A shallow slot splits the top into two patches. Both belong to one definition.
        (self.root / "assets").mkdir(exist_ok=True)
        (self.root / "make_inputs.py").write_text("""
import golf_py as g

plate = g.Part.cuboid(40, 30, 5)
g.export_step_file(plate, "assets/before.step")
plate.cut(g.Part.cuboid(4, 40, 3, at=g.Location.translation(0, 0, 2.5)))
g.export_step_file(plate, "assets/after.step")
""")
        subprocess.run([sys.executable, "make_inputs.py"], cwd=self.root, check=True)
        (self.root / "src/unmatched.py").write_text(
            "def analyse(model):\n    return {'added': len(model.matches.unmatched_after().faces())}\n"
        )
        with config.open("a") as stream:
            stream.write("""
[tool.golf.analyses.unmatched]
entry = "unmatched:analyse"
inputs = { model = "plate_comparison" }
""")
        first = self.command("analyse", "matched-area", env=runtime)
        self.assertEqual(first["targets"]["plate_comparison"]["status"], "built")
        area = first["result"]
        self.assertEqual(area["matched_faces"], 2, area)
        self.assertTrue(area["ambiguous"])
        self.assertEqual(self.project.last_stderr.count("UserWarning:"), 1, self.project.last_stderr)
        self.assertEqual(area["source_faces"], 1)
        self.assertAlmostEqual(area["matched_area_mm2"], 1080)
        second = self.command("analyse", "unmatched", env=runtime)
        self.assertEqual(second["targets"]["plate_comparison"]["status"], "hit")
        self.assertEqual(second["result"]["added"], 3)
        self.assertNotIn("UserWarning:", self.project.last_stderr)
        self.assertEqual(calls.read_text(), "x")
        shutil.copyfile(self.root / "assets/before.step", self.root / "assets/after.step")
        changed = self.command("analyse", "matched-area", env=runtime)
        self.assertEqual(changed["targets"]["plate_comparison"]["status"], "built")
        self.assertEqual(changed["result"]["matched_faces"], 1)
        self.assertAlmostEqual(changed["result"]["matched_area_mm2"], 1200)
        self.assertEqual(calls.read_text(), "xx")
        before = self.root / "assets/before.step"
        before.write_bytes(before.read_bytes() + b"\n")
        rebuilt = self.command("analyse", "matched-area", env=runtime)
        self.assertEqual(rebuilt["targets"]["plate_comparison"]["status"], "built")
        self.assertEqual(calls.read_text(), "xxx")

    def test_named_assembly_comparison_uses_both_published_inputs(self):
        # Exercise the public recipe against the actual cached inputs, then replace
        # each source in turn. Neither view may show geometry from a previous run.
        skills = Path(os.environ["GOLF_SKILL_MARKDOWN"])
        recipe = (skills / "golf-review/reference/compare.md").read_text()
        code = recipe.split("```python\n# src/arm_change.py\n", 1)[1].split("```", 1)[0]
        (self.root / "src/arm_change.py").write_text(code)
        # Exercise the helpers as written, including the handles the review will display.
        for filename in ("cut_view.py", "region_faces.py"):
            snippet = recipe.split(f"```python\n# src/{filename}\n", 1)[1].split("```", 1)[0]
            (self.root / "src" / filename).write_text(snippet)
        (self.root / "src/check_explanations.py").write_text("""
import golf_py as g
from cut_view import build
from region_faces import region_faces

def analyse(before, after):
    a, b = before.assembly, after.assembly
    housing = next(a.iter_unique_parts())
    view = build(housing, g.Part.cylinder(0.5, 10))
    assert all(face.colour(view.part) is not None for face in view.features.walls)
    assert all(edge.length(view.part) > 0 for edge in view.features.rim)
    assert abs(housing.volume() - 48) < 1e-8
    (pair,) = a.compare_parts(b).placements()
    rows = list(region_faces(pair, a, b))
    assert all(area > 0 and source_area > 0 for _, area, _, source_area in rows)
    return {"walls": len(view.features.walls), "rim": len(view.features.rim),
            "sides": sorted({source.side for _, _, source, _ in rows})}
""")
        with (self.root / "pyproject.toml").open("a") as config:
            config.write(
                '\n[tool.golf.models.old-arm]\nentry="original:build"\n'
                '[tool.golf.models.new-arm]\nentry="revised:build"\n'
                '[tool.golf.analyses.arm-change]\nentry="arm_change:analyse"\n'
                'inputs={before="old-arm", after="new-arm"}\nparams={selected_part="Housing"}\n'
                '[tool.golf.analyses.explain]\nentry="check_explanations:analyse"\n'
                'inputs={before="old-arm", after="new-arm"}\n'
            )
        runtime = {"GOLF_LAUNCHER_PYTHON": str(self.sdk / "bin/python")}

        def build(name, width):
            filename = "original" if name == "old-arm" else "revised"
            (self.root / "src" / f"{filename}.py").write_text(
                "from types import SimpleNamespace\nimport golf_py as g\n"
                "def build():\n"
                f"    housing = g.Part.cuboid({width}, 4, 6)\n"
                "    housing.set_name('Housing')\n"
                "    arm = g.Assembly('Arm')\n"
                "    arm.place(housing)\n"
                "    return SimpleNamespace(assembly=arm, evidence=g.ImportEvidence())\n"
            )
            self.command("build", name, env=runtime)

        build("old-arm", 2)
        build("new-arm", 2)
        explanation = self.command("analyse", "explain", env=runtime)["result"]
        self.assertGreater(explanation["walls"], 0)
        self.assertGreater(explanation["rim"], 0)
        self.assertEqual(explanation["sides"], ["after", "before"])
        for name, role in (("old-arm", "before"), ("new-arm", "after")):
            self.command("analyse", "arm-change", env=runtime)
            catalog = self.command("context")["catalog"]
            report = catalog["reports"]["arm-change"]
            self.assertEqual(report["status"], "complete", report)
            summary = report["summary"]["assembly_comparison"]
            self.assertEqual(summary[role]["fingerprint"], catalog["models"][name]["fingerprint"])
            self.assertIn("comparison", report["overlays"])
            self.assertEqual(summary["details"][0]["status"], "exact")
            if role == "before":
                self.command("site", "init", str(self.root), "--snapshot")
                site = self.root / "dist"
                packed = json.loads((site / "golf/project.json").read_bytes())
                change = packed["reports"]["arm-change"]
                self.assertEqual(change["summary"]["assembly_comparison"], summary)
                for source in ("before", "after"):
                    identity = summary[source]
                    model = packed["models"][identity["artifact"]]
                    self.assertEqual(model["fingerprint"], identity["fingerprint"])
                    self.assertTrue((site / model["geometry"].lstrip("/")).is_file())
                geometry = change["overlays"]["comparison"]["geometry"]
                self.assertGreater((site / geometry.lstrip("/")).stat().st_size, 0)
                self.assertTrue(list(site.rglob("assembly-comparison.js")))
            build(name, 3)
            stale = self.command("context")["catalog"]["reports"]["arm-change"]
            self.assertIn(role, stale["stale_inputs"])
            self.assertFalse(stale["overlays"])

    def test_named_revision_catalog_keeps_published_source_identities(self):
        (self.root / "revision.py").write_text(
            "import golf_py as g\n"
            "def before(): return g.Part.cuboid(2, 2, 2)\n"
            "def prerequisite(): return g.Part.cuboid(3, 2, 2)\n"
            "def after(prerequisite): return prerequisite.fork()\n"
        )
        with (self.root / "pyproject.toml").open("a") as config:
            config.write(
                '\n[tool.golf.models.before]\nentry="revision.py:before"\n'
                '[tool.golf.models.prerequisite]\nentry="revision.py:prerequisite"\n'
                '[tool.golf.models.after]\nentry="revision.py:after"\n'
                'inputs={prerequisite="prerequisite"}\n'
                '[tool.golf.analyses.history]\nentry="golf_live_worker.revisions:compare"\n'
                'inputs={first="before", saved="snapshot:baseline", middle="prerequisite", last="after"}\n'
                'params={order=["last", "saved", "first", "middle"], labels=["Last", "Saved", "First", "Middle"]}\n'
            )
        # This test asserts cache reuse, so run the CLI worker with the isolated project SDK;
        # the host Python may expose system distributions without RECORD metadata (volatile).
        runtime = {"GOLF_LAUNCHER_PYTHON": str(self.sdk / "bin/python")}
        self.command("build", "before", env=runtime)
        self.command("snapshot", "before", "--as", "baseline", env=runtime)
        for expected in ("built", "hit"):
            result = self.command("analyse", "history", env=runtime)
            self.assertEqual(result["targets"]["history"]["status"], expected, result["targets"]["history"])
            catalog = self.command("context")["catalog"]
            stops = catalog["reports"]["history"]["summary"]["revision_slider"]["stops"]
            self.assertEqual([stop["key"] for stop in stops], ["last", "saved", "first", "middle"])
            self.assertEqual([stop["label"] for stop in stops], ["Last", "Saved", "First", "Middle"])
            self.assertEqual(
                [stop["source"]["artifact"] if stop["source"] else None for stop in stops],
                [None, "snapshot:baseline", "before", None],
            )
            self.assertIn("before", catalog["models"])
            self.assertNotIn("prerequisite", catalog["models"])


class SavedInputs(SavedProject):
    def test_build_and_analysis_reject_outputs_inside_authored_pages(self):
        self.command("build")
        for command, entry in (("build", ["measure.py:analyse"]), ("analyse", ["measure.py:analyse"])):
            result = self.start(command, *entry, "--out", "pages/generated")
            _, error = result.communicate(timeout=30)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("outside the authored pages directory", error)
            self.assertFalse((self.root / "pages/generated").exists())

    def test_shared_part_in_saved_assembly_can_be_queried_and_exported(self):
        (self.root / "reader.py").write_text(
            "import golf_py as g\ndef build():\n"
            "    part = g.Part.cuboid(2, 3, 4)\n"
            "    frame = g.Assembly('nested')\n    frame.place(part, 'base')\n    frame.place(part, 'base', g.Location.translation(10, 0, 0))\n    return {'base': part, 'assembly': frame}\n"
        )
        built = self.build()
        rendered = self.command("render", "--model", built["model"], "--cpu-fallback", "--size", "64x64")
        self.assertEqual(rendered["model_fingerprint"], built["fingerprint"])
        for occurrence in ("base", "base_2"):
            self.command("validate", occurrence, "--model", built["model"])
            result = self.command("export", "step", "--model", built["model"], "--part", occurrence)
            self.assertIn(b"ISO-10303-21", Path(result["file"]).read_bytes())

    def test_picks_on_two_placements_of_one_part_reach_inspect_render_and_contacts(self):
        (self.root / "reader.py").write_text(
            "import golf_py as g\ndef build():\n"
            "    spacer = g.Part.cuboid(10, 10, 2)\n"
            "    pair = g.Assembly('pair')\n"
            "    pair.place(spacer, 'spacer')\n"
            "    pair.place(spacer, 'spacer', g.Location.translation(20, 0, 0))\n"
            "    return {'pair': pair}\n"
        )
        built = self.build()
        model = ("--model", built["model"])
        render = ("render", *model, "--view", "top", "--renderer", "cpu", "--cpu-fallback", "--size", "200x100")
        image = Path(self.command(*render)["paths"]["view_1_top.png"])
        picked = self.command(
            "pick", str(image), "--at", "40,50", "--at", "160,50", env={"GOLF_RENDER_BROWSER": "none"}
        )
        (first,), (second,) = (group["hits"] for group in picked["groups"])
        self.assertEqual({first["part"], second["part"]}, {"spacer", "spacer_2"})
        one, two = first["selection"], second["selection"]
        # One definition and stable id; the placements tell the two apart.
        self.assertEqual((one["definition"], one["id"]), (two["definition"], two["id"]))
        self.assertNotEqual(one["occurrence"], two["occurrence"])
        self.assertNotEqual(one["assembly_occurrence"], two["assembly_occurrence"])
        self.assertEqual(one["fingerprint"], built["fingerprint"])
        encoded = {hit["part"]: json.dumps(hit["selection"]) for hit in (first, second)}
        for part, other in (("spacer", "spacer_2"), ("spacer_2", "spacer")):
            inspected = self.command("inspect", part, *model, "--id", encoded[part])
            face = inspected["entities"]["faces"][0]
            self.assertEqual(face["id"], one["id"])
            self.assertEqual(face["selection"], json.loads(encoded[part]))
            # A bare stable id is enough where the part is named.
            self.assertEqual(
                self.command("inspect", part, *model, "--id", one["id"])["entities"]["faces"][0]["selection"],
                face["selection"],
            )
            wrong = self.start("inspect", other, *model, "--id", encoded[part])
            _, error = wrong.communicate(timeout=30)
            self.assertNotEqual(wrong.returncode, 0)
            self.assertIn(part, error)
        missing = "Face#999999@" + one["id"].split("@")[1]
        failed = self.start("inspect", "spacer", *model, "--id", missing)
        _, error = failed.communicate(timeout=30)
        self.assertNotEqual(failed.returncode, 0)
        detail = json.loads(error.strip().splitlines()[-1])["golf"]
        self.assertEqual(detail["operation"], "entity_by_id")
        for field in ("entities", "debug_record_keys", "operand_indices"):
            self.assertEqual(detail[field], [])
        rejected = self.start(*render, "--highlight", json.dumps(dict(one, id=missing)))
        _, error = rejected.communicate(timeout=30)
        self.assertNotEqual(rejected.returncode, 0)
        self.assertEqual(json.loads(error.strip().splitlines()[-1])["golf"], detail)
        # A bare stable id is in both placements, so render refuses it; a selection names one.
        ambiguous = self.start(*render, "--highlight", one["id"], "--out", "build/highlights")
        _, error = ambiguous.communicate(timeout=60)
        self.assertNotEqual(ambiguous.returncode, 0)
        self.assertIn("selection", error)
        highlighted = self.command(*render, "--highlight", encoded["spacer_2"], "--out", "build/highlights")
        drawn = highlighted["resolved_render"]["highlight"]
        self.assertEqual(drawn["spacer"], [])
        self.assertEqual(drawn["spacer_2"], [one["id"]])
        between = self.command("contacts", *model, "--between", encoded["spacer"], "--between", "spacer_2")
        self.assertEqual(between["parts"], ["spacer", "spacer_2"])
        self.assertEqual(between["distance"], 10.0)
        by_id = self.command("contacts", *model, "--between", f"spacer:{one['id']}", "--between", "spacer_2")
        self.assertEqual(by_id["faces"], between["faces"])
        self.assertEqual(by_id["faces"][0], one["id"])
        self.assertTrue(all(identity.startswith("Face#") for identity in by_id["faces"]))
        for part, identity, record in zip(by_id["parts"], by_id["faces"], by_id["debug_records"], strict=True):
            face = self.command("inspect", part, *model, "--id", identity)["entities"]["faces"][0]
            self.assertEqual(face["debug_record"], record)
        stale = dict(json.loads(encoded["spacer"]), fingerprint="0" * 64)
        refused = self.start("inspect", "spacer", *model, "--id", json.dumps(stale))
        _, error = refused.communicate(timeout=30)
        self.assertNotEqual(refused.returncode, 0)
        self.assertIn("render and pick again", error)
        # Bulk results give one context per placement; with a stable id it is the selection.
        for part in ("spacer", "spacer_2"):
            listing = self.command("inspect", part, *model)
            context = listing["selection_context"]
            self.assertNotIn("id", context)
            self.assertEqual(dict(context, id=one["id"]), json.loads(encoded[part]))
            self.assertEqual(self.command("validate", part, *model)["selection_context"], context)
        # A record key is refused alone, in a list, in a selection, for contacts and for render,
        # each time with the diagnostic route.
        record = self.command("inspect", "spacer", *model, "--id", one["id"])["entities"]["faces"][0]["debug_record"]
        raw_selection = json.dumps(dict(json.loads(encoded["spacer"]), id=record))
        for args in (
            ("inspect", "spacer", *model, "--id", record),
            ("inspect", "spacer", *model, "--id", one["id"], "--id", record),
            ("inspect", "spacer", *model, "--id", raw_selection),
            ("contacts", *model, "--between", f"spacer:{one['id']},{record}", "--between", "spacer_2"),
            (*render, "--highlight", record, "--out", "build/highlights"),
        ):
            with self.subTest(args=args):
                refused = self.start(*args)
                _, error = refused.communicate(timeout=60)
                self.assertNotEqual(refused.returncode, 0)
                self.assertIn("record key", error)
        debug = self.command("inspect", "spacer_2", *model, "--debug-record-key", record)["entities"]["faces"][0]
        self.assertEqual(debug["id"], one["id"])
        self.assertEqual(debug["selection"], json.loads(encoded["spacer_2"]))
        unknown = self.start("inspect", "spacer", *model, "--debug-record-key", "Face(999v1)")
        _, error = unknown.communicate(timeout=30)
        self.assertNotEqual(unknown.returncode, 0)

    def test_saved_feature_faces_are_stable_ids_that_inspect_and_render_find_on_each_placement(self):
        (self.root / "reader.py").write_text(
            "import golf_py as g\ndef build():\n"
            "    block = g.Part.cuboid(10, 10, 10)\n"
            "    cutters = [g.Part.cylinder(r, h, at=g.Location.translation(0, 0, z)) "
            "for r, h, z in [(1, 4, 3), (2, 2, 4)]]\n"
            "    drilled = g.Part.difference(block, cutters)\n"
            "    pair = g.Assembly('pair')\n"
            "    pair.place(drilled, 'drilled')\n"
            "    pair.place(drilled, 'drilled', g.Location.translation(30, 0, 0))\n"
            "    return {'pair': pair}\n"
        )
        built = self.build()
        model = ("--model", built["model"])
        found = {part: self.command("features", part, *model) for part in ("drilled", "drilled_2")}
        first, second = found["drilled"], found["drilled_2"]
        # One definition: the same faces; each placement its own context.
        self.assertEqual([hole["faces"] for hole in first["holes"]], [hole["faces"] for hole in second["holes"]])
        self.assertEqual(first["selection_context"]["definition"], second["selection_context"]["definition"])
        self.assertNotEqual(first["selection_context"]["occurrence"], second["selection_context"]["occurrence"])
        (hole,) = first["holes"]
        self.assertNotIn("stable_faces", hole)
        step_faces = [face for step in hole["steps"] for face in step["faces"]]
        self.assertTrue(step_faces)
        self.assertTrue(set(step_faces) <= set(hole["faces"]), (step_faces, hole["faces"]))
        for part, result in found.items():
            context = result["selection_context"]
            for face in step_faces:
                selection = json.dumps(dict(context, id=face))
                listed = self.command("inspect", part, *model, "--id", selection)["entities"]["faces"][0]
                self.assertEqual(listed["id"], face)
                self.assertEqual(listed["selection"], json.loads(selection))
            # The placement's world measurements: drilled_2 is 30 mm along x.
            centre = self.command("inspect", part, *model, "--id", hole["faces"][0])["entities"]["faces"][0]["centre"]
            self.assertAlmostEqual(centre[0], 0.0 if part == "drilled" else 30.0, places=6)
        selection = json.dumps(dict(second["selection_context"], id=hole["faces"][0]))
        render = ("render", *model, "--view", "top", "--renderer", "cpu", "--cpu-fallback", "--size", "64x32")
        drawn = self.command(*render, "--highlight", selection, "--out", "build/highlights")["resolved_render"][
            "highlight"
        ]
        self.assertEqual((drawn["drilled"], drawn["drilled_2"]), ([], [hole["faces"][0]]))

    def test_inspect_selections_resolve_in_an_analysis_and_ids_in_a_modifier(self):
        (self.root / "reader.py").write_text(
            "import golf_py as g\ndef build():\n"
            "    spacer = g.Part.cuboid(10, 10, 2)\n"
            "    pair = g.Assembly('pair')\n"
            "    pair.place(spacer, 'spacer')\n"
            "    pair.place(spacer, 'spacer', g.Location.translation(20, 0, 0))\n"
            "    return {'pair': pair}\n"
        )
        built = self.build()
        model = ("--model", built["model"])
        face = self.command("inspect", "spacer", *model)["entities"]["faces"][0]
        selections = [
            self.command("inspect", part, *model, "--id", face["id"])["entities"]["faces"][0]["selection"]
            for part in ("spacer", "spacer_2")
        ]
        (self.root / "resolve.py").write_text(
            "import golf_py as g\n"
            "def analyse(model, selections):\n"
            "    pair = model['pair']\n"
            "    rows = []\n"
            "    for selection in selections:\n"
            "        placed, face = pair.resolve_selection(selection)\n"
            "        rows.append([list(placed.occurrence_ref.path), placed.part.revision_id(), face.stable_id(),\n"
            "                     placed.part.face_by_id(face.stable_id()) == face, placed.location.position()])\n"
            "    try:\n"
            "        pair.placements[0].location = g.Location.translation(1, 0, 0)\n"
            "        edited = True\n"
            "    except ValueError as error:\n"
            "        edited = str(error)\n"
            "    return {'rows': rows, 'edited': edited}\n"
            "def modify(model, id):\n"
            "    spacer = model['pair'].placements[0].target\n"
            "    before = spacer.face_by_id(id)\n"
            "    spacer.cut(g.Part.cylinder(1, 8, g.Location.translation(*spacer.centre())))\n"
            "    return {'pair': model['pair'], 'kept': spacer.face_by_id(id) == before.resolve(spacer)[0], 'id': id}\n"
            "def kept(model):\n"
            "    spacer = model['pair'].placements[1].target\n"
            "    return [model['kept'], spacer.face_by_id(model['id']) in spacer.faces()]\n"
        )
        result = self.command(
            "analyse", "resolve.py:analyse", *model, "--param", "selections=" + json.dumps(selections)
        )["result"]
        self.assertEqual(
            result["rows"],
            [
                [selection["assembly_occurrence"]["path"], selection["definition"], face["id"], True, position]
                for selection, position in zip(selections, ([0, 0, 0], [20, 0, 0]))
            ],
        )
        self.assertIn("read-only", result["edited"])
        modified = self.command(
            "build", "resolve.py:modify", *model, "--param", "id=" + json.dumps(face["id"]), "--out", "build/cut"
        )
        kept = self.command("analyse", "resolve.py:kept", "--model", modified["model"])["result"]
        self.assertEqual(kept, [True, True])

    def test_filtered_assembly_exports_keep_only_the_selected_occurrences(self):
        (self.root / "reader.py").write_text(
            "import golf_py as g\ndef build():\n"
            "    t = g.Location.translation\n"
            "    wheel = g.Part.union([g.Part.cuboid(2, 2, 2), g.Part.cuboid(2, 2, 2, t(0, 6, 0))])\n"
            "    module = g.Assembly('module')\n"
            "    module.place(wheel, 'wheel', t(1, 0, 0))\n"
            "    module.place(g.Part.cuboid(1, 1, 1), 'bolt', t(2, 0, 0))\n"
            "    frame = g.Assembly('frame')\n"
            "    for x in (0, 10, 20): frame.place(module, location=t(x, 0, 0))\n"
            "    return frame\n"
        )
        model = self.build()["model"]
        for fmt in ("step", "transfer"):
            self.command(
                "export",
                fmt,
                "--model",
                model,
                "--part",
                "wheel",
                "--part",
                "bolt_2",
                "--part",
                "wheel_3",
                "--out",
                f"selected.{fmt}",
            )
        (self.root / "selection.py").write_text(
            "from pathlib import Path\nimport golf_py as g\n"
            "def analyse(model):\n"
            "    step = g.import_step_file('selected.step').assembly\n"
            "    transfer = g.import_transfer(Path('selected.transfer').read_bytes()).assembly\n"
            "    result = []\n"
            "    for root in (step, transfer):\n"
            "        rows = sorted(root.iter_placed_parts(), key=lambda u: u.location.position()[0])\n"
            "        result.append([len(list(root.iter_unique_parts())), rows[0].part is rows[-1].part,\n"
            "                       [[u.part.num_solids(), u.location.position()[0]] for u in rows]])\n"
            "    return result\n"
        )
        result = self.command("analyse", "selection.py:analyse", "--model", model)
        self.assertEqual(result["result"], [[2, True, [[2, 1], [1, 12], [2, 21]]]] * 2)

    def test_changed_then_removed_step_input_leaves_the_built_model_available(self):
        original = self.command("build")
        self.command("export", "step", "--out", str(self.root / "asset.step"))
        reader = self.root / "reader.py"
        reader.write_text(
            "import golf_py as g\ndef build():\n"
            "    return {'part': next(g.import_step_file('asset.step').assembly.iter_unique_parts()), 'tag': 'steel'}\n"
        )
        first = self.build()
        self.check_model(first, 400, "steel")
        self.set_height(7)
        changed = self.command("build")
        self.assertNotEqual(original["fingerprint"], changed["fingerprint"])
        self.command("export", "step", "--out", str(self.root / "asset.step"))
        self.check_model(first, 400, "steel")
        second = self.build()
        self.assertNotEqual(first["fingerprint"], second["fingerprint"])
        (self.root / "asset.step").unlink()
        reader.unlink()
        self.check_model(second, 700, "steel")

    def test_saved_parasolid_survives_asset_and_builder_deletion(self):
        asset = self.root / "block.X_B"
        shutil.copy(Path(os.environ["GOLF_PARASOLID_FIXTURES"]) / "block.x_b", asset)
        reader = self.root / "reader.py"
        reader.write_text(
            "import golf_py as g\ndef build():\n"
            "    return {'part': next(g.import_cad_file('block.X_B').assembly.iter_unique_parts()), 'tag': 'block'}\n"
        )
        built = self.build()
        asset.unlink()
        reader.unlink()
        self.check_model(built, 120000, "block")

    def test_named_solidworks_assembly_reads_changed_companion(self):
        def container(*sections):
            output = bytearray(b"\0" * 7 + b"\4")
            for name, data in sections:
                key = bytes((byte << 4 | byte >> 4) & 255 for byte in name)
                packed = zlib.compress(data, wbits=-15)
                output.extend(b"\0" * 4)
                header = struct.pack("<5HIIIHH", 20, 6, 8, 0, 0, zlib.crc32(data), len(packed), len(data), len(key), 0)
                output.extend(header)
                output.extend(key)
                output.extend(packed)
            return output

        assembly = self.root / "main.sldasm"
        assembly.write_bytes(
            container(
                (
                    b"swXmlContents/COMPINSTANCETREE",
                    b"""
<swSolidWorks>
  <swHeader><swFile id="pin" swDocType="PART" swPath="pin.sldprt"/></swHeader>
  <swModelList>
    <swModel id="root"><swReference swName="pin" swModelRef="pin"/></swModel>
    <swModel id="pin" swFileRef="pin" swConfigurationName="Default"/>
  </swModelList>
  <swConfigurationList><swConfiguration swModelRef="root"/></swConfigurationList>
</swSolidWorks>""",
                )
            )
        )
        (self.root / "reader.py").write_text(
            "import golf_py as g\n"
            "def build():\n"
            "    assembly = g.import_cad_file('main.sldasm').assembly\n"
            "    return {'part': next(assembly.iter_unique_parts()), 'tag': 'companion'}\n"
        )
        with (self.root / "pyproject.toml").open("a") as config:
            config.write('\n[tool.golf.models.companion]\nentry = "reader.py:build"\n')
        fixtures = Path(os.environ["GOLF_PARASOLID_FIXTURES"])
        configurations = (
            b'<swSolidWorks><swConfiguration swID="0" swName="Default" swMostRecentConfiguration="YES"/></swSolidWorks>'
        )

        def change_companion(fixture):
            (self.root / "pin.sldprt").write_bytes(
                container(
                    (b"swXmlContents/Features", configurations),
                    (b"Config-0-FeatureBodies/LocalBodies", (fixtures / fixture).read_bytes()),
                )
            )

        change_companion("block.x_b")
        first = self.command("build", "companion")
        self.check_model(first, 120000, "companion")
        change_companion("nut.x_t")
        changed = self.command("build", "companion")
        self.assertNotEqual(first["fingerprint"], changed["fingerprint"])
        self.assertIn("companion files", changed["targets"]["companion"]["reason"])
        self.check_model(changed, 38611.109907229315, "companion")

    def test_modifier_and_native_render_read_saved_inputs_when_sources_change(self):
        reader = self.root / "reader.py"
        helper = self.root / "dimensions.py"
        helper.write_text("WIDTH = 11\n")
        reader.write_text(
            "import golf_py as g\nfrom dimensions import WIDTH\ndef build():\n"
            "    return {'part': g.Part.cuboid(WIDTH, 2, 3), 'tag': 'raw'}\n"
        )
        base = self.build()
        helper.unlink()
        reader.write_text("raise RuntimeError('unexpected replay')\n")
        modifier = self.root / "finish.py"
        modifier.write_text("def modify(model):\n    model['tag'] = 'finished'\n    return model\n")
        variant = self.command("build", "finish.py:modify", "--model", base["model"], "--out", "build/finished")
        modifier.unlink()
        for snapshot, tag in [(base, "raw"), (variant, "finished")]:
            self.check_model(snapshot, 66, tag)
            rendered = self.command("render", "--model", snapshot["model"], "--cpu-fallback", "--size", "64x64")
            self.assertEqual(rendered["model_fingerprint"], snapshot["fingerprint"])


class SavedAnalyses(SavedProject):
    _deliver_page = CommandLine._deliver_page
    _written_records = CommandLine._written_records

    def test_report_removal_page_reply_and_failed_send_recovery(self):
        session = {"GOLF_PAGE_SESSION_ID": "remove-report"}
        built = self.command("build", env=session)
        (self.root / "retire.py").write_text("def check(model): return {'ok': True}\n")
        output = "build/reports/retire"
        self.command("analyse", "retire.py:check", "--model", built["model"], "--out", output, env=session)
        config = self.root / "pyproject.toml"
        with config.open("a") as stream:
            stream.write('\n[tool.golf.analyses.retire]\nentry="retire.py:check"\ninputs={model="fixture"}\n')
        declaration = config.read_bytes()
        registration = self.root / ".golf/outputs/analyse" / (hashlib.sha256(output.encode()).hexdigest() + ".json")
        self.assertTrue(registration.is_file())
        recorded = self.command(
            "page",
            "record",
            "--url",
            "https://claude.ai/artifact/retire",
            "--slug",
            "00000000-0000-4000-8000-0000000000aa",
            "--audience",
            "private",
            env=session,
        )
        records = self._written_records(self._deliver_page(recorded["page"], env=session))
        checkpoint = next(record["data"] for record in records if record["type"] == "state_changed")
        self.assertIn("retire", checkpoint["catalog"]["reports"])
        removed = self.command("report", "remove", "retire", env=session)
        records = self._written_records(self._deliver_page(removed["page"], env=session))
        checkpoint = next(record["data"] for record in records if record["type"] == "state_changed")
        self.assertNotIn("retire", checkpoint["catalog"]["reports"])
        self.assertFalse((self.root / output / "manifest.json").exists())
        self.assertFalse(registration.exists())
        self.assertEqual(config.read_bytes(), declaration)

        republished = self.command("analyse", "retire", env=session)
        self._written_records(self._deliver_page(republished["page"], env=session))
        # A directory at the lock-file path makes opening it fail immediately, without timers.
        lock = self.root / ".golf/page/.page.lock"
        lock.unlink()
        lock.mkdir()
        try:
            removed = self.command("report", "remove", "retire", env=session)
        finally:
            lock.rmdir()
        self.assertIn("page_warning", removed)
        self.assertFalse((self.root / output / "manifest.json").exists())
        self.assertEqual(config.read_bytes(), declaration)
        repaired = self.command("page", "send", "--full", env=session)
        records = self._written_records(self._deliver_page(repaired["page"], env=session))
        checkpoint = next(record["data"] for record in records if record["type"] == "state_changed")
        self.assertNotIn("retire", checkpoint["catalog"]["reports"])

    def test_report_list_is_sorted_and_does_not_record_page_activity(self):
        built = self.command("build")
        (self.root / "inventory.py").write_text("def check(model): return {'ok': True}\n")
        for name in ("z-last", "a-first"):
            self.command("analyse", "inventory.py:check", "--model", built["model"], "--out", f"build/reports/{name}")
        result = self.command("report", "list")
        self.assertEqual([report["name"] for report in result["reports"]], ["a-first", "z-last"])
        self.assertNotIn("page", result)
        for report in result["reports"]:
            self.assertEqual(report["status"], "complete")
            self.assertTrue(report["removable"])
            self.assertFalse(report["configured"])
            self.assertEqual(report["path"], str(self.root / "build/reports" / report["name"]))

    def test_named_scratch_uses_saved_inputs_without_page_activity(self):
        built = self.command("build")
        config = self.root / "pyproject.toml"
        with config.open("a") as stream:
            stream.write(
                '\n[tool.golf.analyses.private-check]\nentry="probe.py:check"\n'
                'inputs={model="fixture"}\nparams={label="private"}\n'
            )
        (self.root / "probe.py").write_text("def check(model, label):\n    return {'label': label}\n")
        allocator = self.root / ".golf/part-builds.json"
        before = allocator.read_bytes()
        result = self.command("analyse", "--scratch", "private-check")
        self.assertEqual(result["summary"], {"label": "private"})
        self.assertEqual(result["inputs"], {"model": built["fingerprint"]})
        self.assertNotIn("page", result)
        self.assertEqual(allocator.read_bytes(), before)
        self.assertFalse((self.root / "build/reports/private-check").exists())
        self.assertFalse((self.root / ".golf/outputs/analyse").exists())

    def test_scratch_success_and_failure_leave_part_builds_unchanged(self):
        built = self.command("build")
        allocator = self.root / ".golf/part-builds.json"
        before = allocator.read_bytes()
        (self.root / "probe.py").write_text(
            "def ok(model):\n    return {'ok': True}\ndef fail(model):\n    raise ValueError('scratch failed')\n"
        )
        result = self.command("analyse", "--scratch", "probe.py:ok", "--model", built["model"])
        self.assertEqual(result["summary"], {"ok": True})
        self.assertEqual(allocator.read_bytes(), before)
        failed = self.start("analyse", "--scratch", "probe.py:fail", "--model", built["model"])
        _, error = failed.communicate(timeout=30)
        self.assertNotEqual(failed.returncode, 0)
        self.assertIn("scratch failed", error)
        self.assertEqual(allocator.read_bytes(), before)
        missing = self.start("analyse", "--scratch", "probe.py:ok", "--model", "build/missing")
        missing.communicate(timeout=30)
        self.assertNotEqual(missing.returncode, 0)
        self.assertEqual(allocator.read_bytes(), before)

    def test_same_size_analysis_and_helper_edits_are_visible_on_the_next_call(self):
        built = self.command("build")
        entry = self.root / "probe.py"
        package = self.root / "measurements"
        package.mkdir()
        (package / "__init__.py").write_text("from .sizing import SIZE\n")
        helper = package / "sizing.py"
        env = {"PYTHONDONTWRITEBYTECODE": ""}
        for offset, size in ((1, 2), (4, 8)):
            helper.write_text(f"SIZE = {size}\n")
            entry.write_text(
                f"from measurements import SIZE\ndef analyse(model):\n    return {{'value': SIZE + {offset}}}\n"
            )
            # Reproduce the timestamp granularity used in a standard timestamp-based pyc.
            for path in (entry, helper):
                os.utime(path, (1700000000, 1700000000))
            result = self.command("analyse", "probe.py:analyse", env=env)
            self.assertEqual(result["inputs"], {"model": built["fingerprint"]})
            self.assertEqual(result["result"], {"value": offset + size})

    def test_parallel_analysis_entries_with_the_same_name_have_independent_reports(self):
        built = self.command("build")
        readers = []
        for label in ("before", "after"):
            parent = self.root / label
            parent.mkdir()
            (parent / "probe.py").write_text(f"def analyse(model):\n    return {{'label': {label!r}}}\n")
            readers.append((label, self.start("analyse", f"{label}/probe.py:analyse")))
        for label, process in readers:
            out, err = process.communicate(timeout=30)
            self.assertEqual(process.returncode, 0, err)
            reply = json.loads(out)
            report = self.root / "build/reports" / label / "probe/analyse/report.json"
            self.assertEqual(Path(reply["report"]), report)
            self.assertEqual(json.loads(report.read_bytes()), {"label": label})
            self.assertEqual(reply["inputs"], {"model": built["fingerprint"]})

    def test_analysis_records_import_failures_and_preserves_the_last_success(self):
        built = self.command("build")
        script = self.root / "probe.py"
        manifest = self.root / "build/reports/probe/analyse/manifest.json"
        for previous in [False, True]:
            if previous:
                script.write_text("def analyse(model): return 7\n")
                self.command("analyse", "probe.py:analyse", "--model", built["model"])
            script.write_text("raise ValueError('failed during import')\n")
            process = self.start("analyse", "probe.py:analyse", "--model", built["model"])
            _, error = process.communicate(timeout=30)
            self.assertNotEqual(process.returncode, 0)
            self.assertIn("failed during import", error)
            state = json.loads(manifest.read_bytes())
            self.assertEqual(state["attempt"]["status"], "failed")
            self.assertNotIn(str(self.root), state["attempt"]["provenance"]["command"])
            if previous:
                published = state["published"]
                self.assertFalse(Path(published["provenance"]["input_paths"]["model"]).is_absolute())
                self.assertEqual(json.loads((manifest.parent / "report.json").read_bytes()), 7)
            else:
                self.assertIsNone(state["published"])

    def test_unconfigured_variant_and_report_are_in_the_public_catalog(self):
        variant = self.command("build", "--out", "build/thick")
        (self.root / "measure.py").write_text("def analyse(model):\n    return 42\n")
        self.command("analyse", "measure.py:analyse", "--model", "build/thick", "--out", "build/check")
        catalog = self.command("context")["catalog"]
        self.assertEqual(catalog["models"]["build/thick"]["fingerprint"], variant["fingerprint"])
        self.assertEqual(catalog["reports"]["build/check"]["summary"], 42)

    def test_project_functions_observe_script_timeout(self):
        self.command("build")
        (self.root / "slow.py").write_text(
            "import pathlib, threading\n"
            "def run(model=None):\n"
            "    (pathlib.Path(__file__).parent / 'started').touch()\n"
            "    threading.Event().wait()\n"
        )
        for operation in ("build", "analyse"):
            with self.subTest(operation=operation):
                started = self.root / "started"
                started.unlink(missing_ok=True)
                process = self.start(
                    "--timeout-script",
                    "120",
                    operation,
                    "slow.py:run",
                    "--out",
                    f"build/{operation}",
                    env={"GOLF_LIVE_TEST_SCRIPT_TIMEOUT_FILE": str(started)},
                )
                _, err = process.communicate(timeout=60)
                self.assertTrue(started.exists(), err)
                self.assertNotEqual(process.returncode, 0)
                self.assertIn(f"{operation}: timeout after 120 seconds", err)

    def test_an_analysis_that_exits_before_publishing_leaves_a_failed_report(self):
        self.command("build")
        (self.root / "exits.py").write_text("import os\ndef run(model=None):\n    os._exit(3)\n")
        process = self.start("analyse", "exits.py:run", "--out", "build/exits")
        _, err = process.communicate(timeout=60)
        self.assertNotEqual(process.returncode, 0, err)
        report = self.command("context")["catalog"]["reports"]["build/exits"]
        self.assertEqual(report["status"], "failed")
        self.assertIn("stopped", report["error"])

    def test_project_memory_limit_stops_a_builder(self):
        (self.root / "allocate.py").write_text(
            "import time\ndef build():\n    data = bytearray(64 * 1024 * 1024)\n    time.sleep(20)\n"
        )
        process = self.start("--memory-limit", "32MiB", "build", "allocate.py:build", "--out", "build/allocate")
        _, err = process.communicate(timeout=12)
        self.assertNotEqual(process.returncode, 0)
        self.assertIn("out_of_memory", err)
        self.assertFalse((self.root / "build/allocate/manifest.json").exists())

    def test_project_failure_reports_the_user_frame(self):
        (self.root / "broken.py").write_text("def build():\n    assert False\n")
        process = self.start("build", "broken.py:build", "--out", "build/broken")
        _, err = process.communicate(timeout=10)
        self.assertNotEqual(process.returncode, 0)
        self.assertIn("AssertionError", err)
        self.assertIn('broken.py", line 2', err)

    def test_a_golf_error_prints_its_aligned_entities_as_one_json_line(self):
        (self.root / "foreign.py").write_text(
            "import sys\nfrom golf_py import Part\n"
            "def build():\n"
            "    a, b = Part.cuboid(6, 6, 6), Part.cuboid(6, 6, 6)\n"
            "    top = a.faces()[0]\n"
            "    print('STABLE', top.stable_id(), top.debug_record_key().text(), file=sys.stderr)\n"
            "    top.plane(b)\n"
        )
        process = self.start("build", "foreign.py:build", "--out", "build/foreign")
        _, err = process.communicate(timeout=30)
        self.assertNotEqual(process.returncode, 0)
        self.assertIn("WrongPartError", err)
        (stable, key) = next(line.split()[1:] for line in err.splitlines() if line.startswith("STABLE "))
        (detail,) = [json.loads(line)["golf"] for line in err.splitlines() if line.startswith('{"golf"')]
        self.assertEqual(
            (detail["kind"], detail["entities"], detail["debug_record_keys"], detail["operand_indices"]),
            ("WrongPart", [stable], [key], [0]),
            err,
        )

    def test_builder_subprocess_stdout_does_not_corrupt_the_cli_reply(self):
        (self.root / "noisy.py").write_text(
            "import os, subprocess, sys\nfrom golf_py import Part\n"
            "def build():\n"
            "    os.write(1, b'native output\\n')\n"
            "    subprocess.run([sys.executable, '-c', 'print(123)'], check=True)\n"
            "    return Part.cuboid(1, 2, 3)\n"
        )
        process = self.start("build", "noisy.py:build", "--out", "build/noisy")
        out, err = process.communicate(timeout=30)
        self.assertEqual(process.returncode, 0, err)
        self.assertIn("native output", err)
        self.assertIn("123", err)
        self.assertEqual(json.loads(out)["artifact"], "build/noisy")

    def test_failed_report_serialization_hides_overlays_and_preserves_previous_summary(self):
        self.command("build")
        probe = self.root / "overlay.py"
        probe.write_text(
            "from golf_live_worker.report import Overlay, Report\n"
            "def analyse(model):\n    return Report({'count': 1}, {'marker': Overlay(model.base)})\n"
        )
        first = self.command("analyse", "overlay.py:analyse")
        catalog = self.command("context")["catalog"]
        self.assertIn("marker", catalog["reports"]["overlay/analyse"]["overlays"])
        probe.write_text("def analyse(model):\n    return {'count': object()}\n")
        failed = self.start("analyse", "overlay.py:analyse")
        _, err = failed.communicate(timeout=30)
        self.assertNotEqual(failed.returncode, 0)
        self.assertIn("serializable", err)
        report = Path(first["report"])
        self.assertEqual(json.loads(report.read_bytes()), {"count": 1})
        state = json.loads((report.parent / "manifest.json").read_bytes())
        self.assertEqual(state["attempt"]["status"], "failed")
        self.assertFalse(self.command("context")["catalog"]["reports"]["overlay/analyse"]["overlays"])

    def test_an_in_flight_analysis_finishes_against_its_original_model(self):
        self.set_height(2)
        first = self.command("build")
        gate = self.root / "gate"
        gate.mkdir()
        (self.root / "slow.py").write_text(
            "from pathlib import Path\nimport time\ndef analyse(model):\n"
            "    Path('gate/started').touch()\n    while not Path('gate/release').exists(): time.sleep(0.02)\n"
            "    return {'volume': model.base.volume()}\n"
        )
        process = self.start("analyse", "slow.py:analyse")
        self.project.wait_started(gate, process)
        try:
            self.set_height(8)
            second = self.command("build")
            self.assertNotEqual(first["fingerprint"], second["fingerprint"])
        finally:
            (gate / "release").touch()
        out, err = process.communicate(timeout=30)
        self.assertEqual(process.returncode, 0, err)
        reply = json.loads(out)
        self.assertEqual(reply["inputs"], {"model": first["fingerprint"]})
        self.assertAlmostEqual(reply["result"]["volume"], 200)
        report = self.command("context")["catalog"]["reports"]["slow/analyse"]
        self.assertEqual(report["stale_inputs"], ["model"])

    def test_a_render_no_browser_can_draw_says_why_and_needs_the_cpu_fallback_flag(self):
        built = self.command("build")
        refused = self.start("render", "--size", "64x64")
        _, err = refused.communicate(timeout=30)
        self.assertNotEqual(refused.returncode, 0)
        self.assertIn(
            "no browser could draw this render with Cinema JS: live page: golf live open is not running; "
            "headless browser: GOLF_RENDER_BROWSER is none. Install Google Chrome or Chromium",
            err,
        )
        self.assertIn("pass --cpu-fallback to draw with golf_render on the CPU: its images differ", err)
        self.assertFalse((self.root / "build/renders").exists())
        # With no browser (GOLF_RENDER_BROWSER is none here), golf_render draws it, and says what it lacks.
        drawn = self.command("render", "--cpu-fallback", "--size", "64x64")
        self.assertEqual(drawn["model_fingerprint"], built["fingerprint"])
        self.assertEqual(
            drawn["renderer"],
            {
                "name": "golf_render",
                "skipped": [
                    {"renderer": "live page", "reason": "golf live open is not running"},
                    {"renderer": "headless browser", "reason": "GOLF_RENDER_BROWSER is none"},
                ],
                "note": "golf_render drew these images: unlike Cinema JS, it has no anti-aliasing (jagged "
                "one-pixel edges), flat shading from one light with no material lighting, no perspective "
                "camera, tighter framing",
            },
        )
        image = Path(drawn["paths"][drawn["images"][0]["file"]])
        self.assertTrue(image.read_bytes().startswith(b"\x89PNG"))
        # With golf_render turned off too, nothing draws it, and the error says why.
        off = self.start("render", "--cpu-fallback", "--renderer", "none", "--size", "64x64")
        _, err = off.communicate(timeout=30)
        self.assertNotEqual(off.returncode, 0)
        self.assertIn("the renderer setting is none, so golf_render did not draw it", err)

    def test_a_browser_that_exits_at_once_leaves_the_render_to_golf_render_with_the_flag(self):
        # As where policy or a sandbox stops the browser: the error says why; with the flag,
        # golf_render draws, and says why.
        self.command("build")
        browser = self.root / "blocked-chrome"
        browser.write_text("#!/bin/sh\necho 'WebGL is blocked by policy' >&2\nexit 3\n")
        browser.chmod(0o755)
        said = f"{browser} exited (exit status: 3) before it drew the render; it said: WebGL is blocked by policy"
        refused = self.start("render", "--size", "64x64", env={"GOLF_RENDER_BROWSER": str(browser)})
        _, err = refused.communicate(timeout=60)
        self.assertNotEqual(refused.returncode, 0)
        self.assertIn(f"headless browser: {said}. Install Google Chrome or Chromium", err)
        drawn = self.command("render", "--cpu-fallback", "--size", "64x64", env={"GOLF_RENDER_BROWSER": str(browser)})
        self.assertEqual(
            drawn["renderer"]["skipped"],
            [
                {"renderer": "live page", "reason": "golf live open is not running"},
                {"renderer": "headless browser", "reason": said},
            ],
        )
        self.assertEqual(drawn["renderer"]["name"], "golf_render")
        image = Path(drawn["paths"][drawn["images"][0]["file"]])
        self.assertTrue(image.read_bytes().startswith(b"\x89PNG"))

    def test_pick_uses_original_pixels_and_the_exact_saved_revision_offline(self):
        built = self.command("build")
        model = tomllib.loads((self.root / "pyproject.toml").read_text())["tool"]["golf"]["default"]
        render = ("render", "--view", "top", "--renderer", "cpu", "--cpu-fallback", "--size", "100x100")
        result = self.command(*render)
        image = Path(result["paths"][result["images"][0]["file"]])
        original = image.read_bytes()
        self.assertIn(b"gpIK", original)
        self.assertNotIn(str(self.root).encode(), original)
        point = ("pick", str(image), "--at", "50,50")
        picked = self.command(*point, "--at", "0,0", "--at", "51,51", env={"GOLF_RENDER_BROWSER": "none"})
        self.assertFalse(picked["historical"])
        self.assertEqual(picked["fingerprint"], built["fingerprint"])
        first, miss, last = picked["groups"]
        self.assertEqual(miss["hits"], [])
        (hit,) = first["hits"]
        selection = hit["selection"]
        self.assertEqual(selection["model"], model)
        self.assertTrue(selection["id"].startswith("Face#"))
        self.assertEqual(selection, last["hits"][0]["selection"])
        self.assertEqual(hit["colour"], last["hits"][0]["colour"])
        preview = Path(picked["preview"]).read_bytes()
        self.assertEqual(preview[:24], original[:24])
        self.assertNotIn(b"gpIK", preview)
        self.assertEqual(image.read_bytes(), original)
        for option in [("--radius", "3"), ("--tolerance", "1")]:
            self.assertEqual(self.command(*point, *option)["groups"][0]["hits"][0]["selection"], selection)
        self.assertEqual(
            self.command("pick", str(image), "--box", "20,20,80,80")["groups"][0]["hits"][0]["selection"], selection
        )
        through = self.command(*point, "--all")
        front, back = through["groups"][0]["hits"]
        self.assertEqual(front["selection"], selection)
        self.assertNotEqual(front["colour"], back["colour"])
        self.assertLess(front["depth_mm"], back["depth_mm"])
        self.assertTrue(Path(through["through"]).is_file())
        self.assertEqual(len(through["through_tiles"]), 2)
        for kind in ["edge", "vertex"]:
            found = self.command("pick", str(image), "--box", "0,0,100,100", "--kind", kind)
            self.assertTrue(found["groups"][0]["hits"])
        for bad in [("--all", "--kind", "edge"), ("--radius", "nan"), ("--at", "100,50")]:
            failed = self.start(*point, *bad)
            failed.communicate(timeout=10)
            self.assertNotEqual(failed.returncode, 0)
        encoded = json.dumps(selection, separators=(",", ":"))
        self.command("inspect", hit["part"], "--id", encoded)
        self.command("inspect", hit["part"], "--id", selection["id"])
        self.command(*render, "--highlight", encoded, "--out", "highlights")
        (self.root / "use_pick.py").write_text(
            "def analyse(model):\n"
            f"    face = model.base.face_by_id({selection['id']!r})\n"
            "    return dict(area=face.area(model.base), revision=model.base.revision_id(), id=face.stable_id())\n"
        )
        report = self.command("analyse", "use_pick.py:analyse", "--model", built["model"])["result"]
        self.assertEqual(report["id"], selection["id"])
        self.assertEqual(report["revision"], selection["definition"])
        self.assertAlmostEqual(report["area"], 100)
        self.command("snapshot", model, "--as", "old")
        # Replace the current payload without modifying a hard-linked snapshot.
        payload = Path(built["model"]) / "payloads" / (built["fingerprint"] + ".pickle")
        saved = payload.read_bytes()
        payload.unlink()
        payload.write_bytes(saved[:-1] + bytes([saved[-1] ^ 1]))
        self.assertEqual(self.command(*point)["model"], "snapshot:old")
        payload.write_bytes(saved)
        self.assertEqual(self.command(*point)["model"], model)
        self.set_height(8)
        self.command("build")
        previous = self.command(*point)
        self.assertTrue(previous["historical"])
        self.assertEqual(previous["model"], "snapshot:old")
        self.assertEqual(previous["groups"][0]["hits"][0]["selection"]["id"], selection["id"])
        self.command("snapshot", "remove", "old")
        stale = self.start(*point)
        _, error = stale.communicate(timeout=10)
        self.assertNotEqual(stale.returncode, 0)
        self.assertIn("golf render", error)
        self.command(*render, "--no-pick-metadata")
        self.assertNotIn(b"gpIK", image.read_bytes())
        stripped = self.start(*point)
        _, error = stripped.communicate(timeout=10)
        self.assertNotEqual(stripped.returncode, 0)
        self.assertIn("metadata", error)

    def test_saved_model_render_uses_explicit_renderer_and_stable_output(self):
        built = self.command("build")
        options = ("render", "--view", "top", "--renderer", "cpu", "--cpu-fallback", "--size", "64x64")
        rendered = self.command(*options, env={"GOLF_LIVE_RENDERER": "none"})
        self.assertEqual(rendered["model_fingerprint"], built["fingerprint"])
        self.assertEqual(rendered["renderer"]["name"], "golf_render")
        image = Path(rendered["paths"][rendered["images"][0]["file"]])
        self.assertEqual(image.parent, self.root / "build/renders" / Path(built["model"]).name)
        self.assertTrue(image.read_bytes().startswith(b"\x89PNG"))
        self.set_height(7)
        rebuilt = self.command("build")
        updated = self.command(*options)
        self.assertEqual(updated["model_fingerprint"], rebuilt["fingerprint"])
        self.assertEqual(updated["paths"], rendered["paths"])

    def test_concurrent_renders_read_the_selected_snapshots(self):
        base = self.command("build")
        variant = self.command("build", "--param", "height=7", "--out", "build/taller")
        pending = [
            (
                model,
                view,
                self.start(
                    "render",
                    "--model",
                    model["model"],
                    "--view",
                    view,
                    "--out",
                    "build/images/" + view,
                    "--cpu-fallback",
                    "--size",
                    "64x64",
                ),
            )
            for model, view in ((base, "top"), (variant, "front"))
        ]
        for model, view, process in pending:
            out, err = process.communicate(timeout=30)
            self.assertEqual(process.returncode, 0, err)
            result = json.loads(out)
            self.assertEqual(result["model_fingerprint"], model["fingerprint"])
            image = Path(result["paths"][result["images"][0]["file"]])
            self.assertEqual(image.parent, self.root / "build/images" / view)
            self.assertTrue(image.read_bytes().startswith(b"\x89PNG"))
        self.assertEqual(
            self.command("render", "--cpu-fallback", "--size", "64x64")["model_fingerprint"], base["fingerprint"]
        )

    def test_render_can_frame_a_saved_part_or_box(self):
        self.command("build")
        args = ("render", "--view", "front", "--cpu-fallback", "--size", "64x64")
        part = self.command(*args, "--frame", "base")
        image = Path(part["paths"][part["images"][0]["file"]])
        before = image.read_bytes()
        box = self.command(*args, "--frame-box", "-1,-1,-1,1,1,1")
        self.assertNotEqual(before, Path(box["paths"][box["images"][0]["file"]]).read_bytes())
        for options, message in [
            (("--frame", "missing"), "missing"),
            (("--frame", "base", "--frame-box", "0,0,0,1,1,1"), "cannot be used with"),
        ]:
            process = self.start(*args, *options)
            _, err = process.communicate(timeout=30)
            self.assertNotEqual(process.returncode, 0)
            self.assertIn(message, err)


class SavedPublications(SavedProject):
    def test_named_models_can_be_compared_without_rebuilding_either_input(self):
        self.set_height(2)
        short = self.command("build")
        tall = self.command("build", "--param", "height=9", "--out", "build/tall")
        (self.root / "compare.py").write_text(
            "def analyse(*, before, after):\n    return {'difference': after.base.volume() - before.base.volume()}\n"
        )
        for before, after, expected in ((short, tall, 700), (tall, short, -700)):
            result = self.command(
                "analyse",
                "compare.py:analyse",
                "--model",
                "after=" + after["model"],
                "--model",
                "before=" + before["model"],
            )
            self.assertAlmostEqual(result["result"]["difference"], expected)
            self.assertEqual(result["inputs"], {"before": before["fingerprint"], "after": after["fingerprint"]})

    def test_python_signature_controls_build_parameters(self):
        (self.root / "reader.py").write_text(
            "import golf_py as g\ndef build(*, analyses=2, modifies=3):\n"
            "    return {'part': g.Part.cuboid(analyses, modifies, 1), 'tag': 'parameters'}\n"
        )
        options = ("build", "reader.py:build", "--out", "build/imported")
        built = self.command(*options, "--param", "analyses=4", "--param", "modifies=5")
        self.check_model(built, 20, "parameters")
        failed = self.start(*options, "--param", "unknown=1")
        _, err = failed.communicate(timeout=30)
        self.assertNotEqual(failed.returncode, 0)
        self.assertIn("unexpected keyword argument 'unknown'", err)
        self.check_model(built, 20, "parameters")

    def test_new_optional_input_is_only_read_by_an_explicit_build(self):
        (self.root / "reader.py").write_text(
            "from pathlib import Path\nimport golf_py as g\ndef build():\n"
            "    extra = Path('optional.txt')\n    length = int(extra.read_text()) if extra.exists() else 2\n"
            "    return {'part': g.Part.cuboid(length, 1, 1), 'tag': 'optional'}\n"
        )
        first = self.build()
        (self.root / "optional.txt").write_text("7")
        self.check_model(first, 2, "optional")
        second = self.build()
        self.check_model(second, 7, "optional")

    def test_unpicklable_build_result_leaves_the_previous_model_available(self):
        entry = self.root / "reader.py"
        entry.write_text(
            "import golf_py as g\ndef build():\n    return {'part': g.Part.cuboid(2, 3, 4), 'tag': 'original'}\n"
        )
        first = self.build()
        entry.write_text(
            "import golf_py as g\ndef build():\n    return {'part': g.Part.cuboid(8, 3, 4), 'function': lambda: None}\n"
        )
        failed = self.start("build", "reader.py:build", "--out", "build/imported")
        _, err = failed.communicate(timeout=30)
        self.assertNotEqual(failed.returncode, 0)
        self.assertIn("pickle", err.lower())
        self.check_model(first, 24, "original")

    def test_contacts_reads_the_selected_saved_assembly(self):
        source = self.root / "assembly.py"
        source.write_text(
            "import golf_py as g\ndef build():\n"
            "    base = g.Part.cuboid(30, 30, 4)\n"
            "    post = g.Part.cylinder(4, 20, at=g.Location.translation(0, 0, 12))\n"
            "    return {'base': base, 'post': post}\n"
        )
        model = self.command("build", "assembly.py:build", "--out", "build/assembly")
        source.unlink()
        args = ("contacts", "--model", model["model"])
        touching = self.command(*args)
        self.assertEqual(touching["model_fingerprint"], model["fingerprint"])
        self.assertEqual(touching["counts"], {"overlap": 0, "unclear": 0, "touch": 1, "gap": 0})
        pair = touching["pairs"][0]
        self.assertEqual((pair["parts"], pair["state"]), (["base", "post"], "touch"))
        self.assertEqual([contact["how"] for contact in pair["contacts"]], ["facing"])
        seat = pair["contacts"][0]["faces"][0]
        between = self.command(*args, "--between", f"base:{seat}", "--between", "post")
        self.assertEqual((between["state"], between["distance"], between["faces"][0]), ("touch", 0.0, seat))
        failed = self.start(*args, "--between", "base")
        failed.communicate(timeout=30)
        self.assertNotEqual(failed.returncode, 0)

    def test_inspecting_a_named_snapshot_does_not_repeat_builder_side_effects(self):
        default = self.command("build")
        (self.root / "reader.py").write_text(
            "from pathlib import Path\nimport golf_py as g\ndef build():\n"
            "    with Path('calls').open('a') as stream: stream.write('build\\n')\n"
            "    return {'plate': g.Part.cuboid(3, 4, 5)}\n"
        )
        built = self.build()
        (self.root / "reader.py").write_text("raise AssertionError('builder was imported')\n")
        inspected = self.command("inspect", "plate", "--summary", "--model", built["model"])
        self.assertEqual(inspected["entities"]["solids"], 1)
        self.assertEqual(inspected["model_fingerprint"], built["fingerprint"])
        self.assertEqual(self.command("inspect", "base", "--summary")["model_fingerprint"], default["fingerprint"])
        self.assertEqual((self.root / "calls").read_text(), "build\n")

    def test_parallel_builds_publish_a_consistent_manifest_and_payloads(self):
        self.use_legacy_project()
        processes = [self.start("build", "--param", f"height={height}") for height in (3, 7)]
        fingerprints = {}
        for height, process in zip((3, 7), processes):
            out, err = process.communicate(timeout=30)
            self.assertEqual(process.returncode, 0, err)
            fingerprints[json.loads(out)["fingerprint"]] = height
        self.assertEqual(len(fingerprints), 2)
        (self.root / "verify.py").write_text("def analyse(model):\n    return model.base.volume()\n")
        report = self.command("analyse", "verify.py:analyse")
        self.assertAlmostEqual(report["result"], 100 * fingerprints[report["inputs"]["model"]])

    def test_build_logs_do_not_hide_the_cli_result_or_create_extra_outputs(self):
        (self.root / "reader.py").write_text(
            "import golf_py as g\ndef build(size):\n"
            "    print('making a cube')\n    return {'box': g.Part.cuboid(size, size, size)}\n"
        )
        process = self.start("build", "reader.py:build", "--param", "size=2", "--out", "build/cube")
        out, err = process.communicate(timeout=30)
        self.assertEqual(process.returncode, 0, err)
        self.assertEqual(err.count("making a cube"), 1)
        model = Path(json.loads(out)["model"])
        manifest = json.loads((model / "manifest.json").read_bytes())
        self.assertEqual(manifest["provenance"]["params"], {"size": 2})
        self.assertEqual({p.suffix for p in (model / "payloads").iterdir()}, {".pickle"})
        self.assertFalse(list(model.rglob("*.step")))

    def test_failed_variant_never_replaces_its_input_or_an_unrelated_directory(self):
        built = self.command("build")
        (self.root / "variant.py").write_text("def modify(model):\n    raise AssertionError('called modifier')\n")
        unrelated = self.root / "build/notes"
        unrelated.mkdir()
        marker = unrelated / "notes.txt"
        marker.write_text("keep this")
        for dest in [built["model"], str(Path(built["model"]) / "nested"), "build"]:
            p = self.start("build", "variant.py:modify", "--model", built["model"], "--out", dest)
            _, err = p.communicate(timeout=30)
            self.assertNotEqual(p.returncode, 0)
            self.assertIn("overlap", err)
        p = self.start("build", "--out", str(unrelated))
        _, err = p.communicate(timeout=30)
        self.assertNotEqual(p.returncode, 0)
        self.assertIn("unrelated files", err)
        self.assertEqual(marker.read_text(), "keep this")
        self.assertEqual(self.command("validate", "base")["model_fingerprint"], built["fingerprint"])

    def test_malformed_project_configuration_names_the_error(self):
        path = self.root / "pyproject.toml"
        original = path.read_text()
        for config, message in [
            ("[invalid", "pyproject.toml"),
            (original + '\n[tool.golf.settings]\ntimeout-scirpt = "3"\n', "timeout-scirpt"),
        ]:
            path.write_text(config)
            failed = self.start("context")
            _, err = failed.communicate(timeout=30)
            self.assertNotEqual(failed.returncode, 0)
            self.assertIn(message, err)

    def test_abrupt_builder_exit_preserves_the_published_model(self):
        reader = self.root / "reader.py"
        reader.write_text(
            "import golf_py as g\ndef build():\n    return {'part': g.Part.cuboid(2, 3, 4), 'tag': 'first'}\n"
        )
        first = self.build()
        manifest = Path(first["model"]) / "manifest.json"
        before = manifest.read_bytes()
        reader.write_text("import os\ndef build():\n    os._exit(29)\n")
        process = self.start("build", "reader.py:build", "--out", "build/imported")
        process.communicate(timeout=30)
        self.assertNotEqual(process.returncode, 0)
        self.assertEqual(manifest.read_bytes(), before)
        self.check_model(first, 24, "first")
        reader.write_text(
            "import golf_py as g\ndef build():\n    return {'part': g.Part.cuboid(4, 3, 4), 'tag': 'second'}\n"
        )
        self.check_model(self.build(), 48, "second")

    def test_slow_analysis_cannot_replace_a_newer_report(self):
        self.command("build")
        gate = self.project.gate()
        (self.root / "probe.py").write_text(
            "import time\nfrom pathlib import Path\ndef analyse(model, value):\n"
            "    if value == 1:\n        Path('gate/started').touch()\n"
            "        while not Path('gate/release').exists(): time.sleep(0.02)\n"
            "    return {'value': value}\n"
        )
        slow = self.start("analyse", "probe.py:analyse", "--param", "value=1")
        try:
            self.project.wait_started(gate, slow)
            fast = self.command("analyse", "probe.py:analyse", "--param", "value=2")
        finally:
            (gate / "release").touch()
        _, error = slow.communicate(timeout=30)
        self.assertNotEqual(slow.returncode, 0)
        self.assertIn("superseded", error)
        report = Path(fast["report"])
        self.assertEqual(json.loads(report.read_bytes()), {"value": 2})
        state = json.loads((report.parent / "manifest.json").read_bytes())
        self.assertEqual(state["attempt"]["status"], "complete")
        self.assertEqual(state["attempt"]["id"], state["published"]["id"])

    def test_moved_project_loads_standalone_model_classes_and_chained_variants(self):
        (self.root / "shape.py").write_text(
            "from dataclasses import dataclass\nimport golf_py as g\n"
            "@dataclass\nclass Shape:\n    part: g.Part\n    finishes: list\n"
            "def build():\n    return Shape(g.Part.cuboid(1, 2, 3), [])\n"
        )
        base = self.command("build", "shape.py:build", "--out", "build/plain")
        (self.root / "finish.py").write_text(
            "def modify(model, label):\n    model.finishes.append(label)\n    return model\n"
        )
        first = self.command(
            "build", "finish.py:modify", "--model", "build/plain", "--param", "label=primer", "--out", "build/primer"
        )
        last = self.command(
            "build", "finish.py:modify", "--model", "build/primer", "--param", "label=paint", "--out", "build/paint"
        )
        moved = self.root.with_name(self.root.name + "-moved")
        self.root.rename(moved)
        self.root = self.project.root = moved
        (moved / "finish.py").unlink()
        (moved / "probe.py").write_text(
            "def analyse(model):\n    return {'coats': model.finishes, 'volume': model.part.volume()}\n"
        )
        for name, built, coats in [
            ("plain", base, []),
            ("primer", first, ["primer"]),
            ("paint", last, ["primer", "paint"]),
        ]:
            reply = self.command("analyse", "probe.py:analyse", "--model", "build/" + name)
            self.assertEqual(reply["inputs"], {"model": built["fingerprint"]})
            self.assertEqual(reply["result"]["coats"], coats)
            self.assertAlmostEqual(reply["result"]["volume"], 6)

    def test_missing_corrupt_or_redirected_pickle_never_reaches_analysis(self):
        built = self.command("build")
        model = Path(built["model"])
        manifest = json.loads((model / "manifest.json").read_bytes())
        (self.root / "probe.py").write_text(
            "from pathlib import Path\ndef analyse(model):\n    Path('executed').touch()\n    return {}\n"
        )
        payload = model / "payloads" / (manifest["payloads"]["python"] + ".pickle")
        original = payload.read_bytes()
        outside = self.root / "outside.pickle"
        outside.write_bytes(original)
        payload.unlink()
        for damage in ("missing", "modified", "symlink"):
            with self.subTest(damage=damage):
                if damage == "modified":
                    payload.write_bytes(b"damaged")
                if damage == "symlink":
                    payload.unlink()
                    payload.symlink_to(outside)
                failed = self.start("analyse", "probe.py:analyse")
                _, err = failed.communicate(timeout=30)
                self.assertNotEqual(failed.returncode, 0, err)
                self.assertIn("Rebuild with golf build", err)
                self.assertFalse((self.root / "executed").exists())
        payload.unlink()
        payload.write_bytes(original)
        self.command("analyse", "probe.py:analyse")
        self.assertTrue((self.root / "executed").exists())

    def test_a_hit_keeps_the_saved_revision_and_a_rebuild_takes_a_new_build(self):
        built = self.command("build")

        def payload(build):
            return (Path(build["model"]) / "payloads" / (build["fingerprint"] + ".pickle")).read_bytes()

        saved = payload(built)
        again = self.command("build")
        self.assertEqual((again["fingerprint"], payload(again)), (built["fingerprint"], saved))
        settings = tomllib.loads((self.root / "pyproject.toml").read_text())["tool"]["golf"]
        module = settings["models"][settings["default"]]["entry"].split(":")[0]
        source = self.root / settings["src"] / (module.replace(".", "/") + ".py")
        source.write_text(source.read_text() + "\n# The same shapes, made again.\n")
        rebuilt = self.command("build")
        self.assertNotEqual(rebuilt["fingerprint"], built["fingerprint"])
        self.assertNotEqual(payload(rebuilt), saved)

    def test_a_part_made_at_import_is_one_revision_by_its_target_or_its_entry(self):
        config = self.root / "pyproject.toml"
        settings = tomllib.loads(config.read_text())["tool"]["golf"]
        package = settings["models"][settings["default"]]["entry"].split(":")[0].rpartition(".")[0]
        source = self.root / settings["src"] / package.replace(".", "/") / "plate.py"
        # The plate is made when the module is imported; its key names the build that made it.
        source.write_text(
            "import golf_py\n\nPLATE = golf_py.Part.cuboid(4, 5, 6)\n\n\n"
            "def build():\n    return {'part': PLATE, 'key': PLATE.revision_id()}\n"
        )
        entry = f"{package}.plate:build"
        config.write_text(config.read_text() + f'\n[tool.golf.models.plate]\nentry = "{entry}"\n')
        (self.root / "identity.py").write_text("def analyse(model):\n    return {'key': model['key']}\n")
        builds = self.root / ".golf/part-builds.json"

        def payload(build):
            return (Path(build["model"]) / "payloads" / (build["fingerprint"] + ".pickle")).read_bytes()

        def key(build):
            return self.command("analyse", "identity.py:analyse", "--model", build["model"])["result"]["key"]

        # Listing the targets starts no worker, so it reserves no build for one.
        reserved = builds.read_bytes() if builds.exists() else None
        listed = self.command("targets", "--json")
        self.assertIn(("plate", "new"), [(t["name"], t["state"]) for t in listed["targets"]])
        self.assertEqual(builds.read_bytes() if builds.exists() else None, reserved)

        built = self.command("build", "plate")
        self.assertEqual(built["targets"]["plate"]["status"], "built")
        saved, first = payload(built), key(built)
        # The worker installs the checkout's next build before it imports the project.
        self.assertEqual(first.split(".")[0][:32], json.loads(builds.read_bytes())["epoch"])
        for again in (self.command("build", "plate"), self.command("build", entry)):
            self.assertEqual(again["targets"]["plate"]["status"], "hit")
            self.assertEqual((again["fingerprint"], payload(again)), (built["fingerprint"], saved))
            self.assertEqual(key(again), first)

        # A one-off run of the entry writes its own output, in a build of its own.
        trial = self.command("build", entry, "--out", "build/plate-trial")
        self.assertNotEqual(Path(trial["model"]).resolve(), Path(built["model"]).resolve())
        tried = key(trial)
        self.assertNotEqual(tried.split(".")[0], first.split(".")[0])
        self.assertEqual(payload(self.command("build", "plate")), saved)

        source.write_text(source.read_text() + "\n# The same plate, made again.\n")
        rebuilt = self.command("build", entry)
        self.assertEqual(rebuilt["targets"]["plate"]["status"], "built")
        self.assertNotEqual(rebuilt["fingerprint"], built["fingerprint"])
        self.assertNotIn(key(rebuilt).split(".")[0], {first.split(".")[0], tried.split(".")[0]})

    @unittest.skipUnless(os.name == "posix", "symlinks require POSIX")
    def test_a_rebuild_replaces_linked_files_and_refuses_a_linked_payload_directory(self):
        built = self.command("build")
        folder = Path(built["model"]) / "payloads"
        external = self.root / "saved-original"
        folder.rename(external)
        original = {path.name: path.read_bytes() for path in external.iterdir()}
        folder.symlink_to(external, target_is_directory=True)
        failed = self.start("build")
        _, err = failed.communicate(timeout=30)
        self.assertNotEqual(failed.returncode, 0)
        self.assertIn("linked payload directory", err)
        self.assertEqual({path.name: path.read_bytes() for path in external.iterdir()}, original)
        folder.unlink()
        folder.mkdir()
        for name in original:
            (folder / name).symlink_to(external / name)
        repaired = self.command("build")
        # A linked payload is not reused: the model is built again, in a build of its own.
        self.assertNotEqual(repaired["fingerprint"], built["fingerprint"])
        self.assertEqual([path.is_symlink() for path in folder.iterdir()], [False])
        self.assertTrue((folder / (repaired["fingerprint"] + ".pickle")).is_file())
        self.assertEqual({path.name: path.read_bytes() for path in external.iterdir()}, original)

    def test_an_incompatible_manifest_names_the_rebuild_command(self):
        built = self.command("build")
        manifest = Path(built["model"]) / "manifest.json"
        state = json.loads(manifest.read_bytes())
        state["schema"] = 0
        manifest.write_text(json.dumps(state))
        failed = self.start("analyse", "measure.py:analyse")
        _, err = failed.communicate(timeout=30)
        self.assertNotEqual(failed.returncode, 0, err)
        self.assertIn(state["provenance"]["command"], err)
        self.assertIn("Incompatible model", err)

    def test_standalone_entry_from_outside_the_project_is_refused(self):
        with tempfile.TemporaryDirectory() as external:
            target = Path(external) / "analysis.py"
            executed = Path(external) / "executed"
            target.write_text(
                f"from pathlib import Path\nPath({str(executed)!r}).touch()\ndef analyse(model): return {{}}\n"
            )
            (self.root / "redirect.py").symlink_to(target)
            self.command("build")
            failed = self.start("analyse", "redirect.py:analyse")
            _, err = failed.communicate(timeout=30)
            self.assertNotEqual(failed.returncode, 0, err)
            self.assertFalse(executed.exists())


class ProjectPytest(InitializedProject):
    def test_one_disk_snapshot_serves_independent_pytest_functions(self):
        root = self.project.root
        python = self.sdk / "bin/python"
        env = os.environ.copy()
        env.pop("PYTHONPATH", None)
        wheels = Path(os.environ["GOLF_PYTEST_WHEELS"]).resolve()
        subprocess.run(
            [
                os.environ["GOLF_WHEEL_UV"],
                "--offline",
                "pip",
                "install",
                "--python",
                python,
                "--no-index",
                "--find-links",
                wheels,
                "pytest",
            ],
            env=env,
            check=True,
        )
        (root / "tests/conftest.py").write_text(
            "from pathlib import Path\nfrom golf_live_worker.project import Project\n"
            "load = Project.load_model\ndef count(self, path):\n"
            "    with Path('loads').open('a') as stream: stream.write('load\\n')\n"
            "    return load(self, path)\nProject.load_model = count\n"
        )
        (root / "tests/test_isolation.py").write_text(
            "def test_mutate(model):\n    model.base.set_colour((1, 0, 0))\n    model.base = None\n"
            "def test_read(model):\n    assert abs(model.base.volume() - 400) < 1e-9\n"
        )
        runner = [python, "-m", "pytest", "-q", "tests/test_isolation.py"]
        missing = subprocess.run(runner, cwd=root, env=env, capture_output=True, text=True)
        self.assertNotEqual(missing.returncode, 0)
        self.assertIn("golf build", missing.stdout)
        (root / "loads").unlink()
        built = subprocess.run([self.sdk / "bin/golf", "build"], cwd=root, env=env, capture_output=True, text=True)
        self.assertEqual(built.returncode, 0, built.stderr)
        module = next((root / "src").glob("*/model.py"))
        with module.open("a") as stream:
            stream.write("\ndef build(*args, **kwargs):\n    raise AssertionError('pytest reran the builder')\n")
        result = subprocess.run(runner, cwd=root, env=env, capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("2 passed", result.stdout)
        self.assertEqual((root / "loads").read_text().splitlines(), ["load"])


if __name__ == "__main__":
    unittest.main()
