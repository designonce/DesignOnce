# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import io
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
import sys
from unittest.mock import Mock, patch
import urllib.error

import check_npm
import publish_npm
import stage_npm


class FakeClock:
    """Simulated time for the registry waits."""

    def __init__(self):
        self.time = 0.0
        self.slept = []

    def now(self):
        return self.time

    def sleep(self, seconds):
        self.slept.append(seconds)
        self.time += seconds


class NpmTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.shipping = self.root / "shipping"
        self.shipping.mkdir()
        for name in {*stage_npm.package_files("golf-js"), *stage_npm.package_files("cinema-js")}:
            (self.shipping / name).write_text(name)
        self.out = self.root / "out"
        stage_npm.stage(self.shipping, self.out, "0.2.0.dev20261207000000")

    def test_stage_and_check(self):
        with patch.object(check_npm.shutil, "which", return_value=None):
            self.assertIn("npm not installed", check_npm.check(self.out))
        golf = json.loads((self.out / "golf-js/package.json").read_text())
        cinema = json.loads((self.out / "cinema-js/package.json").read_text())
        self.assertEqual(golf["version"], "0.2.0-dev.20261207000000")
        self.assertEqual(golf["version"], cinema["version"])
        for name, manifest in (("golf-js", golf), ("cinema-js", cinema)):
            self.assertEqual(manifest["repository"], stage_npm.expected_repository(name))
            expected_path = "bindings/wasm/golf_js" if name == "golf-js" else "cinema_js"
            expected_url = "git+https://github.com/designonce/DesignOnce.git"
            self.assertEqual(manifest["repository"]["directory"], expected_path)
            self.assertEqual(manifest["repository"]["url"], expected_url)
            self.assertEqual(manifest["homepage"], "https://www.designonce.ai/golf/")
            readme = (self.out / name / "README.md").read_text(encoding="utf-8")
            self.assertIn(manifest["homepage"], readme)
            self.assertIn(f"{manifest['name']}@{manifest['version']}/", readme)
            self.assertNotIn("{{version}}", readme)
        self.assertNotIn("golf_js_bg.wasm", cinema["files"])
        self.assertIn("LICENSE-three.txt", cinema["files"])
        self.assertIn("THIRD_PARTY_LICENSES.txt", golf["files"])
        for package, entry in ((golf, "golf_js.js"), (cinema, "cinema.js")):
            for field in ("main", "jsdelivr", "unpkg"):
                self.assertEqual(package[field], f"./{entry}")
            self.assertEqual(package["publishConfig"], {"access": "public"})
        readme = (self.out / "cinema-js/README.md").read_text()
        self.assertIn("assets: { kernelBaseUrl:", readme)
        self.assertIn("relative to `cinema.js`", readme)
        self.assertIn("TypeScript types are not shipped yet", readme)
        with self.assertRaisesRegex(ValueError, "not empty"):
            stage_npm.stage(self.shipping, self.out, "0.2.0")
        self.assertEqual(set(p.name for p in self.out.iterdir()), {"golf-js", "cinema-js"})

    def test_types_from_optimized_kernel(self):
        types = self.root / "types"
        types.mkdir()
        (types / "golf_js.d.ts").write_text("export default function init(): Promise<void>;\n")
        fresh = self.root / "with-types"
        stage_npm.stage(self.shipping, fresh, "0.2.0", types)
        check_npm.check(fresh, pack=False)
        manifest = json.loads((fresh / "golf-js/package.json").read_text())
        self.assertEqual(manifest["types"], "./golf_js.d.ts")

    def test_reject_extra_missing_bad_manifest_and_size(self):
        cinema = self.out / "cinema-js"
        (cinema / "golf_js.js").write_text("kernel")
        with self.assertRaisesRegex(ValueError, "extra"):
            check_npm.check(self.out, pack=False)
        (cinema / "golf_js.js").unlink()
        package = cinema / "package.json"
        data = json.loads(package.read_text())
        data["version"] = "1.0.0"
        package.write_text(json.dumps(data))
        with self.assertRaisesRegex(ValueError, "versions disagree"):
            check_npm.check(self.out, pack=False)
        data["version"] = "0.2.0-dev.20261207000000"
        data["files"].append("secret")
        package.write_text(json.dumps(data))
        with self.assertRaisesRegex(ValueError, "files allowlist"):
            check_npm.check(self.out, pack=False)
        data["files"].remove("secret")
        data["repository"]["url"] = "git+https://github.com/designonce/other.git"
        package.write_text(json.dumps(data))
        with self.assertRaisesRegex(ValueError, "invalid repository"):
            check_npm.check(self.out, pack=False)
        data["repository"] = stage_npm.expected_repository("cinema-js")
        data["scripts"] = {"prepublishOnly": "malicious"}
        package.write_text(json.dumps(data))
        with self.assertRaisesRegex(ValueError, "lifecycle scripts"):
            check_npm.check(self.out, pack=False)
        del data["scripts"]
        package.write_text(json.dumps(data))
        with patch.object(check_npm, "MAX_FILE", 5):
            with self.assertRaisesRegex(ValueError, "exceeds"):
                check_npm.check(self.out, pack=False)

    def test_pack_must_match(self):
        with (
            patch.object(check_npm.shutil, "which", return_value="npm"),
            patch.object(check_npm.subprocess, "check_output", return_value='[{"files": [], "size": 1}]'),
        ):
            with self.assertRaisesRegex(ValueError, "npm pack differs"):
                check_npm.check(self.out)

    def test_registry_absent_identical_different_and_errors(self):
        name, version = "@design-once/golf-js", "0.2.0-dev.20261207000000"

        def fetch(value):
            def call(url, timeout):
                self.assertIn("%40design-once%2Fgolf-js/", url)
                self.assertEqual(timeout, 20)
                if isinstance(value, int):
                    raise urllib.error.HTTPError(url, value, "error", {}, None)
                return io.StringIO(json.dumps(value))

            return call

        self.assertIsNone(publish_npm.registry_integrity(name, version, fetch(404)))
        for code in (403, 500):
            with self.assertRaises(urllib.error.HTTPError):
                publish_npm.registry_integrity(name, version, fetch(code))
        with self.assertRaisesRegex(ValueError, "unexpected registry metadata"):
            publish_npm.registry_integrity(name, version, fetch({"name": "other"}))
        data = {"name": name, "version": version, "dist": {"integrity": "sha512-correct"}}
        self.assertEqual(publish_npm.registry_integrity(name, version, fetch(data)), "sha512-correct")
        with patch.object(publish_npm.subprocess, "check_output", return_value='[{"integrity":"sha512-correct"}]'):
            with (
                patch.object(publish_npm, "registry_integrity", return_value="sha512-correct"),
                patch.object(publish_npm.subprocess, "run") as publish,
            ):
                self.assertEqual(publish_npm.publish_one(self.out / "golf-js", "beta"), "skipped")
                publish.assert_not_called()
            with (
                patch.object(publish_npm, "registry_integrity", return_value="sha512-other"),
                patch.object(publish_npm.subprocess, "run") as publish,
            ):
                with self.assertRaisesRegex(ValueError, "different integrity"):
                    publish_npm.publish_one(self.out / "golf-js", "beta")
                publish.assert_not_called()
            done = subprocess.CompletedProcess([], 0, "+ @design-once/golf-js\n", "")
            with (
                patch.object(publish_npm, "registry_integrity", side_effect=[None, "sha512-correct"]),
                patch.object(publish_npm.subprocess, "run", return_value=done) as publish,
            ):
                self.assertEqual(publish_npm.publish_one(self.out / "golf-js", "beta"), "published")
                self.assertEqual(
                    publish.call_args.args[0],
                    [
                        "npm",
                        "publish",
                        "--ignore-scripts",
                        "--access",
                        "public",
                        "--tag",
                        "pending-local",
                        "--registry",
                        "https://registry.npmjs.org/",
                    ],
                )
            with (
                patch.object(publish_npm, "registry_integrity", side_effect=[None, "sha512-other"]),
                patch.object(publish_npm.subprocess, "run", return_value=done),
            ):
                with self.assertRaisesRegex(ValueError, "published integrity differs"):
                    publish_npm.publish_one(self.out / "golf-js", "latest")
            # npm processes a new version before serving it: wait, on simulated time.
            clock = FakeClock()
            with (
                patch.object(publish_npm, "registry_integrity", side_effect=[None, None, None, "sha512-correct"]),
                patch.object(publish_npm.subprocess, "run", return_value=done),
            ):
                self.assertEqual(
                    publish_npm.publish_one(self.out / "golf-js", "beta", sleep=clock.sleep, clock=clock.now),
                    "published",
                )
                self.assertEqual(clock.slept, [30, 30])
            clock = FakeClock()
            with (
                patch.object(publish_npm, "registry_integrity", return_value=None),
                patch.object(publish_npm.subprocess, "run", return_value=done),
            ):
                with self.assertRaisesRegex(ValueError, "did not serve it within 1800s"):
                    publish_npm.publish_one(self.out / "golf-js", "beta", sleep=clock.sleep, clock=clock.now)
                self.assertEqual(sum(clock.slept), 1800)
            # A retry of a version npm accepted but does not serve yet waits for it.
            refused = subprocess.CompletedProcess(
                [], 1, "", "npm error 403 You cannot publish over the previously published versions\n"
            )
            clock = FakeClock()
            with (
                patch.object(publish_npm, "registry_integrity", side_effect=[None, None, "sha512-correct"]),
                patch.object(publish_npm.subprocess, "run", return_value=refused),
            ):
                self.assertEqual(
                    publish_npm.publish_one(self.out / "golf-js", "beta", sleep=clock.sleep, clock=clock.now),
                    "published",
                )
            failed = subprocess.CompletedProcess([], 1, "", "npm error code ENEEDAUTH\n")
            with (
                patch.object(publish_npm, "registry_integrity", return_value=None),
                patch.object(publish_npm.subprocess, "run", return_value=failed),
            ):
                with self.assertRaises(subprocess.CalledProcessError):
                    publish_npm.publish_one(self.out / "golf-js", "beta")
            for found, expected in ((None, "absent"), ("sha512-correct", "skipped")):
                with (
                    patch.object(publish_npm, "registry_integrity", return_value=found),
                    patch.object(publish_npm.subprocess, "run") as run,
                ):
                    self.assertEqual(publish_npm.publish_one(self.out / "golf-js", "latest", dry_run=True), expected)
                    self.assertEqual(run.call_args.args[0][:4], ["npm", "publish", "--dry-run", "--ignore-scripts"])
            with (
                patch.object(publish_npm, "registry_integrity", return_value="sha512-other"),
                patch.object(publish_npm.subprocess, "run") as run,
            ):
                with self.assertRaisesRegex(ValueError, "different integrity"):
                    publish_npm.publish_one(self.out / "golf-js", "latest", dry_run=True)
                self.assertIn("--dry-run", run.call_args.args[0])

    def test_identical_packages_still_repair_both_tags(self):
        with (
            patch.object(sys, "argv", ["publish_npm.py", str(self.out), "--tag", "latest", "--publish"]),
            patch.dict(publish_npm.os.environ, {"GITHUB_ACTIONS": "true", "ACTIONS_ID_TOKEN_REQUEST_URL": "mock"}),
            patch.object(publish_npm, "check"),
            patch.object(publish_npm, "publish_one", return_value="skipped") as publish,
            patch.object(publish_npm, "update_tag") as update,
        ):
            publish_npm.main()
            self.assertEqual(publish.call_count, 2)
            self.assertEqual(
                [call.args[0] for call in update.call_args_list], ["@design-once/golf-js", "@design-once/cinema-js"]
            )

    def test_dist_tags_repair_and_beta_forward_only(self):
        name, version = "@design-once/golf-js", "0.2.0-dev.20261207000000"
        with (
            patch.object(publish_npm, "registry_tag", side_effect=["0.2.0-dev.20261206000000", version]),
            patch.object(publish_npm.subprocess, "run") as run,
        ):
            self.assertEqual(publish_npm.update_tag(name, version, "beta", run=run), "updated")
            self.assertEqual(run.call_args.args[0][:4], ["npm", "dist-tag", "add", f"{name}@{version}"])
        with (
            patch.object(publish_npm, "registry_tag", return_value="0.2.0-dev.20261208000000"),
            patch.object(publish_npm.subprocess, "run") as run,
        ):
            self.assertEqual(publish_npm.update_tag(name, version, "beta", run=run), "newer")
            run.assert_not_called()
        with (
            patch.object(publish_npm, "registry_tag", return_value=version),
            patch.object(publish_npm.subprocess, "run") as run,
        ):
            self.assertEqual(publish_npm.update_tag(name, version, "beta", run=run), "current")
            run.assert_not_called()
        with (
            patch.object(publish_npm, "registry_tag", side_effect=["0.1.0", "0.2.0"]),
            patch.object(publish_npm.subprocess, "run") as run,
        ):
            self.assertEqual(publish_npm.update_tag(name, "0.2.0", "latest", run=run), "updated")
            run.assert_called_once()

    def test_dist_tag_waits_until_the_registry_serves_the_update(self):
        name, version = "@design-once/golf-js", "0.2.0-dev.20261207000000"
        old = "0.2.0-dev.20261206000000"
        now = [0.0]

        def sleep(seconds):
            now[0] += seconds

        with patch.object(publish_npm, "registry_tag", side_effect=[old, old, old, version]) as tags:
            run = Mock()
            result = publish_npm.update_tag(name, version, "beta", run=run, sleep=sleep, clock=lambda: now[0])
        self.assertEqual(result, "updated")
        self.assertEqual(tags.call_count, 4)
        self.assertEqual(now[0], 2 * publish_npm.VISIBLE_INTERVAL_SECONDS)
        run.assert_called_once()

        now[0] = 0.0
        with (
            patch.object(publish_npm, "registry_tag", return_value=old),
            self.assertRaisesRegex(ValueError, "did not point to"),
        ):
            publish_npm.update_tag(name, version, "beta", run=Mock(), sleep=sleep, clock=lambda: now[0])
        self.assertEqual(now[0], publish_npm.VISIBLE_TIMEOUT_SECONDS)


if __name__ == "__main__":
    unittest.main()
