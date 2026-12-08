# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import hashlib
import json
from pathlib import Path
import tempfile
import unittest

from runtime_dist import NPM_FILES, stage


class RuntimeDistributionTest(unittest.TestCase):
    def test_release_assets_have_exact_hashes_and_local_channels_keep_runtime(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "source"
            source.mkdir()
            for name in (*NPM_FILES, "stage.js", "golf-feed.js", "live.html"):
                (source / name).write_bytes(name.encode())
            for channel, version, npm in [
                ("full", "1.2.3", "1.2.3"),
                ("nightly", "1.2.3.dev123", "1.2.3-dev.123"),
                ("dev", "1.2.3", None),
                ("branch-feature", "1.2.3.dev123", None),
            ]:
                out = root / channel
                stage(source, out, version, channel)
                for name in ["stage.js", "golf-feed.js", "live.html"]:
                    self.assertEqual((out / name).read_bytes(), name.encode())
                self.assertEqual((out / "runtime.json").exists(), npm is not None)
                if npm:
                    manifest = json.loads((out / "runtime.json").read_text())
                    self.assertEqual(
                        manifest,
                        {
                            "version": npm,
                            "sha256": {name: hashlib.sha256(name.encode()).hexdigest() for name in NPM_FILES},
                        },
                    )
                for name in NPM_FILES:
                    self.assertEqual((out / name).exists(), npm is None)

    def test_mismatched_channel_version_is_refused(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for channel, version in [("full", "1.2.3.dev1"), ("nightly", "1.2.3")]:
                source = root / "source"
                source.mkdir(exist_ok=True)
                with self.assertRaises(ValueError):
                    stage(source, root / channel, version, channel)
