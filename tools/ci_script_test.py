# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


class CargoSelectionTest(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        self.bin = self.root / "bin"
        self.bin.mkdir()
        (self.root / "tools").mkdir()
        (self.root / "tools/ci_tests.py").write_text(
            "import json, os, sys\n"
            "with open(os.environ['TEST_CALLS'], 'a') as output:\n"
            "    output.write(json.dumps(sys.argv[1:]) + '\\n')\n"
        )
        # ci.sh runs tools/cargo_check.sh from the repo root, which here is this folder.
        (self.root / "tools/cargo_check.sh").write_text(Path(os.environ["CARGO_CHECK_SCRIPT"]).read_text())
        (self.root / "tools/cargo_check.sh").chmod(0o755)
        self.executable("bin/git", '#!/bin/sh\nprintf "%s\\n" "$FAKE_ROOT"\n')
        self.executable("bin/bargo", "#!/bin/sh\nexit 0\n")
        self.executable("bin/buck2", "#!/bin/sh\necho '{\"ainc.oss_repo\": true}'\n")
        self.executable(
            "bin/cargo",
            f"#!{sys.executable}\n"
            "import json, os, sys\n"
            "with open(os.environ['CARGO_CALLS'], 'a') as output:\n"
            "    output.write(json.dumps(sys.argv[1:]) + '\\n')\n"
            "if '--timings' in sys.argv and sys.argv[1] != os.getenv('NO_REPORT'):\n"
            "    from pathlib import Path\n"
            "    directory = Path(os.environ['CARGO_TARGET_DIR']) / 'cargo-timings'\n"
            "    directory.mkdir(parents=True, exist_ok=True)\n"
            "    (directory / 'cargo-timing.html').write_text(sys.argv[1])\n"
            "if sys.argv[1] == 'doc':\n"
            "    print('doc flags', os.environ.get('RUSTDOCFLAGS', ''), file=sys.stderr)\n"
            "if sys.argv[1] == os.getenv('FAIL_COMMAND'):\n"
            "    sys.exit(42)\n",
        )

    def executable(self, name, contents):
        path = self.root / name
        path.write_text(contents)
        path.chmod(0o755)

    def run_ci(self, *parts, extra_env=None):
        calls = self.root / "calls.jsonl"
        test_calls = self.root / "test-calls.jsonl"
        github_output = self.root / "github-output.txt"
        calls.unlink(missing_ok=True)
        test_calls.unlink(missing_ok=True)
        github_output.unlink(missing_ok=True)
        env = {
            **os.environ,
            "PATH": str(self.bin) + os.pathsep + os.environ["PATH"],
            "FAKE_ROOT": str(self.root),
            "CARGO_CALLS": str(calls),
            "TEST_CALLS": str(test_calls),
            "GITHUB_OUTPUT": str(github_output),
        }
        env.pop("CI_TEST_TARGETS", None)
        env.pop("CI_CARGO_TIMINGS_DIR", None)
        env.pop("CI_CARGO_SOURCE_ONLY", None)
        env.pop("GITHUB_EVENT_NAME", None)
        env.pop("RUSTDOCFLAGS", None)
        env["CARGO_TARGET_DIR"] = str(self.root / "target")
        if extra_env:
            env.update(extra_env)
        result = subprocess.run(["bash", os.environ["CI_SCRIPT"], *parts], env=env, capture_output=True, text=True)
        cargo_log = [json.loads(line) for line in calls.read_text().splitlines()] if calls.exists() else []
        self.test_calls = (
            [json.loads(line) for line in test_calls.read_text().splitlines()] if test_calls.exists() else []
        )
        self.github_output = github_output.read_text() if github_output.exists() else ""
        return result, cargo_log

    def test_every_target_is_checked_and_documented(self):
        result, calls = self.run_ci()
        self.assertEqual(result.returncode, 0, result.stderr)
        check = next(call for call in calls if call[0] == "check")
        doc = next(call for call in calls if call[0] == "doc")
        self.assertIn("--all-targets", check)
        self.assertNotIn("--emit=dep-info", result.stderr)
        for call in (check, doc):
            self.assertIn("--workspace", call)
            self.assertIn("--locked", call)
            self.assertFalse(any(arg.startswith("--exclude") for arg in call))
            self.assertNotIn("--timings", call)

    def test_all_pull_requests_check_doc_warnings_without_html(self):
        for source_only in ("true", "false"):
            with self.subTest(source_only=source_only):
                env = {
                    "GITHUB_EVENT_NAME": "pull_request",
                    "CI_CARGO_SOURCE_ONLY": source_only,
                    "RUSTDOCFLAGS": "-Dwarnings",
                }
                result, calls = self.run_ci("cargo", extra_env=env)
                self.assertEqual(result.returncode, 0, result.stderr)
                check, doc, publish = calls
                self.assertEqual("--all-targets" in check, source_only == "false")
                self.assertIn("--workspace", check)
                self.assertIn("--no-deps", doc)
                self.assertIn("--workspace", doc)
                self.assertIn("doc flags -Dwarnings --emit=dep-info", result.stderr)
                self.assertIn("--dry-run", publish)

    def test_push_and_manual_runs_render_html(self):
        for event in ("push", "workflow_dispatch"):
            with self.subTest(event=event):
                result, calls = self.run_ci("cargo", extra_env={"GITHUB_EVENT_NAME": event})
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(calls[1][0], "doc")
                self.assertNotIn("--emit=dep-info", result.stderr)

    def test_each_cargo_report_survives_a_doc_failure(self):
        logs = self.root / "logs"
        result, calls = self.run_ci("cargo", extra_env={"CI_CARGO_TIMINGS_DIR": str(logs), "FAIL_COMMAND": "doc"})
        self.assertEqual(result.returncode, 42, result.stderr)
        self.assertEqual([call[0] for call in calls], ["check", "doc"])
        self.assertEqual((logs / "cargo-check.html").read_text(), "check")
        self.assertEqual((logs / "cargo-doc.html").read_text(), "doc")

    def test_missing_doc_report_does_not_reuse_check_timings(self):
        logs = self.root / "logs"
        result, calls = self.run_ci("cargo", extra_env={"CI_CARGO_TIMINGS_DIR": str(logs), "NO_REPORT": "doc"})
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertFalse((logs / "cargo-doc.html").exists())
        self.assertNotIn("--timings", calls[-1])

    def test_published_crates_are_packaged_without_uploading(self):
        result, calls = self.run_ci()
        self.assertEqual(result.returncode, 0, result.stderr)
        publish = next(call for call in calls if call[0] == "publish")
        for flag in ("--dry-run", "--workspace", "--locked"):
            self.assertIn(flag, publish)

    def test_unset_ci_test_targets_runs_all_tests(self):
        result, _ = self.run_ci("test")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(
            self.test_calls,
            [["//...", "-m", "test", "--exclude", "cinema_local", "wine", "darling", "wasi"]],
        )
        self.assertIn("ran_buck_tests=true\n", self.github_output)

    def test_ci_test_targets_file_runs_listed_targets(self):
        targets = self.root / "targets.txt"
        targets.write_text("//golf_live/tests:a\n//golf_live/tests:b\n")
        result, _ = self.run_ci("test", extra_env={"CI_TEST_TARGETS": str(targets)})
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(
            self.test_calls,
            [
                [
                    "--skip-incompatible-targets",
                    f"@{targets}",
                    "-m",
                    "test",
                    "--exclude",
                    "cinema_local",
                    "wine",
                    "darling",
                    "wasi",
                ]
            ],
        )
        self.assertIn("ran_buck_tests=true\n", self.github_output)

    def test_empty_ci_test_targets_skips_only_test_part(self):
        targets = self.root / "empty-targets.txt"
        targets.write_text("")
        result, cargo_calls = self.run_ci("test", "cargo", extra_env={"CI_TEST_TARGETS": str(targets)})
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("no tests selected", result.stdout)
        self.assertEqual(self.test_calls, [])
        self.assertIn("ran_buck_tests=false\n", self.github_output)
        self.assertTrue(any(call[0] == "check" for call in cargo_calls))

    def test_missing_ci_test_targets_file_fails(self):
        missing = self.root / "does-not-exist.txt"
        result, _ = self.run_ci("test", extra_env={"CI_TEST_TARGETS": str(missing)})
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(self.test_calls, [])


if __name__ == "__main__":
    unittest.main()
