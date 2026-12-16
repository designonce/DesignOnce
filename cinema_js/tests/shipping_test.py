# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import base64
import os
from pathlib import Path
import re
import unittest

from wasm_sections import stripped_wasm


class ShippingTest(unittest.TestCase):
    def test_live_page_ships_the_installed_system_component(self):
        live = Path(os.environ["LIVE_ASSETS"])
        components = Path(os.environ["EXAMPLE_COMPONENTS"])
        self.assertEqual(
            (live / "system-playback.js").read_bytes(),
            (components / "system-playback.js").read_bytes(),
        )

    def test_stage_ships_with_the_live_runtime_and_viewer(self):
        live = Path(os.environ["LIVE_ASSETS"])
        components = Path(os.environ["EXAMPLE_COMPONENTS"])
        for name in ("stage.html", "stage.js", "golf-feed.js", "cinema.js", "worker.js"):
            self.assertTrue((live / name).is_file(), name)
        for name in ("viewer.js", "selection.js"):
            self.assertEqual(
                (live / "components" / name).read_bytes(),
                (components / name).read_bytes(),
                name,
            )

    def test_wasm_and_inline_fallback_are_the_same_module(self):
        runtime = Path(os.environ["LIVE_ASSETS"])
        wasm = (runtime / "golf_js_bg.wasm").read_bytes()
        original = Path(os.environ["UNOPT_WASM"])
        optimized = os.environ["EXPECT_OPTIMIZED"] == "1"
        stripped_wasm(wasm, forbid_debug=optimized)
        if optimized:
            self.assertLess(len(wasm), original.stat().st_size)
        else:
            self.assertEqual(wasm, original.read_bytes())
        inline = (runtime / "golf_js_wasm.js").read_text()
        match = re.fullmatch(r'export default "([A-Za-z0-9+/=]+)";\s*', inline)
        self.assertIsNotNone(match)
        self.assertEqual(base64.b64decode(match[1], validate=True), wasm)
