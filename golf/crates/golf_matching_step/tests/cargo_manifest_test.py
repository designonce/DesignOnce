# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import os
from pathlib import Path
import tomllib
import unittest


class CargoManifestTest(unittest.TestCase):
    def test_binary_dependencies_are_available_to_normal_cargo_checks(self):
        manifest = tomllib.loads(Path(os.environ["GENERATED_CARGO_MANIFEST"]).read_text())
        for dependency in ["clap", "serde_json", "tempfile"]:
            with self.subTest(dependency=dependency):
                self.assertIn(dependency, manifest["dependencies"])
