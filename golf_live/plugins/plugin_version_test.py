# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import plugin_version


class PluginVersionTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.root = Path(self.temp.name)
        self.oss = self.root / "oss"
        self.folder = plugin_version.plugin_folder(self.oss)
        (self.folder / ".claude-plugin").mkdir(parents=True)
        (self.folder / ".codex-plugin").mkdir()
        (self.folder / "skills" / "design-once").mkdir(parents=True)
        self.skill = self.folder / "skills" / "design-once" / "SKILL.md"
        self.skill.write_text("first\n")
        self.manifest = self.folder / ".claude-plugin" / "plugin.json"
        self.codex = self.folder / ".codex-plugin" / "plugin.json"
        for path in (self.manifest, self.codex):
            path.write_text(json.dumps({"name": "design-once", "version": "0.1.1"}))
        self.git("init", "--quiet", "--initial-branch", "main")
        self.commit("main")
        self.git("update-ref", "refs/remotes/origin/main", "HEAD")
        self.git("checkout", "--quiet", "-b", "change")
        # Only the base given to run counts, not the one CI sets for the real repository.
        environment = patch.dict(os.environ, {"PLUGIN_VERSION_BASE": ""})
        environment.start()
        self.addCleanup(environment.stop)

    def tearDown(self):
        self.temp.cleanup()

    def git(self, *args):
        return subprocess.run(
            ["git", "-c", "user.name=test", "-c", "user.email=test@example.com", *args],
            cwd=self.root,
            check=True,
            capture_output=True,
            text=True,
        ).stdout.strip()

    def commit(self, message):
        self.git("add", "--all")
        self.git("commit", "--quiet", "-m", message)

    def versions(self):
        return [json.loads(path.read_text())["version"] for path in (self.manifest, self.codex)]

    def test_a_change_raises_the_version_once_above_main(self):
        self.assertEqual(plugin_version.run(self.oss, fix=False), 0)
        self.skill.write_text("second\n")
        self.assertEqual(plugin_version.run(self.oss, fix=False), 1)
        self.assertEqual(plugin_version.run(self.oss, fix=True), 0)
        self.assertEqual(self.versions(), ["0.1.2", "0.1.2"])
        self.commit("change")
        # Further changes on the same branch keep main's version plus one.
        self.skill.write_text("third\n")
        self.assertEqual(plugin_version.run(self.oss, fix=True), 0)
        self.assertEqual(self.versions(), ["0.1.2", "0.1.2"])
        self.assertEqual(plugin_version.run(self.oss, fix=False), 0)

    def test_two_changes_from_the_same_main_write_the_same_version(self):
        self.skill.write_text("second\n")
        plugin_version.run(self.oss, fix=True)
        self.commit("one change")
        self.git("checkout", "--quiet", "-b", "other", "main")
        (self.folder / "skills" / "design-once" / "other.md").write_text("other\n")
        plugin_version.run(self.oss, fix=True)
        self.commit("another change")
        self.git("merge", "--quiet", "--no-edit", "change")
        self.assertEqual(self.versions(), ["0.1.2", "0.1.2"])
        # Checked against main after the first merged, the second needs a new version.
        self.assertEqual(plugin_version.run(self.oss, fix=False, base="change"), 1)
        self.assertEqual(plugin_version.run(self.oss, fix=True, base="change"), 0)
        self.assertEqual(self.versions(), ["0.1.3", "0.1.3"])

    def test_the_version_field_alone_does_not_count_as_a_change(self):
        manifest = json.loads(self.manifest.read_text())
        manifest["version"] = "9.9.9"
        self.manifest.write_text(json.dumps(manifest))
        # The manifests must agree, so the fix copies the raised version to Codex's.
        self.assertEqual(plugin_version.run(self.oss, fix=False), 1)
        self.assertEqual(plugin_version.run(self.oss, fix=True), 0)
        self.assertEqual(self.versions(), ["9.9.9", "9.9.9"])

    def test_a_raised_version_above_main_is_kept(self):
        self.skill.write_text("second\n")
        for path in (self.manifest, self.codex):
            path.write_text(json.dumps({"name": "design-once", "version": "0.2.0"}))
        self.assertEqual(plugin_version.run(self.oss, fix=False), 0)

    def test_without_main_nothing_is_checked(self):
        self.git("update-ref", "-d", "refs/remotes/origin/main")
        self.skill.write_text("second\n")
        self.assertEqual(plugin_version.run(self.oss, fix=False), 0)
        self.assertEqual(self.versions(), ["0.1.1", "0.1.1"])


if __name__ == "__main__":
    unittest.main()
