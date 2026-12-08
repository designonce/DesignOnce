# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import json
from pathlib import Path
import tempfile
import unittest

import plugin_version


class PluginVersionTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.oss = Path(self.temp.name)
        self.folder = plugin_version.plugin_folder(self.oss)
        (self.folder / ".claude-plugin").mkdir(parents=True)
        (self.folder / "skills" / "design-once").mkdir(parents=True)
        self.skill = self.folder / "skills" / "design-once" / "SKILL.md"
        self.skill.write_text("first\n")
        self.manifest = self.folder / ".claude-plugin" / "plugin.json"
        self.manifest.write_text(json.dumps({"name": "design-once", "version": "0.1.1"}))

    def tearDown(self):
        self.temp.cleanup()

    def version(self):
        return json.loads(self.manifest.read_text())["version"]

    def test_a_change_raises_the_version_once(self):
        self.assertEqual(plugin_version.run(self.oss, fix=True), 0)
        self.assertEqual(self.version(), "0.1.2")
        self.assertEqual(plugin_version.run(self.oss, fix=False), 0)
        # Running again without a change keeps the version.
        self.assertEqual(plugin_version.run(self.oss, fix=True), 0)
        self.assertEqual(self.version(), "0.1.2")
        self.skill.write_text("second\n")
        self.assertEqual(plugin_version.run(self.oss, fix=False), 1)
        self.assertEqual(plugin_version.run(self.oss, fix=True), 0)
        self.assertEqual(self.version(), "0.1.3")

    def test_the_version_field_alone_does_not_count_as_a_change(self):
        plugin_version.run(self.oss, fix=True)
        before = plugin_version.content_hash(self.folder)
        manifest = json.loads(self.manifest.read_text())
        manifest["version"] = "9.9.9"
        self.manifest.write_text(json.dumps(manifest))
        self.assertEqual(plugin_version.content_hash(self.folder), before)
        # A version edited by hand without a lock update is stale, not raised again.
        self.assertEqual(plugin_version.run(self.oss, fix=False), 1)
        plugin_version.run(self.oss, fix=True)
        self.assertEqual(self.version(), "9.9.9")


if __name__ == "__main__":
    unittest.main()
