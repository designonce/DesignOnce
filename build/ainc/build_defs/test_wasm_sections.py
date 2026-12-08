# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import unittest

from wasm_sections import stripped_wasm

HEADER = b"\0asm\x01\0\0\0"


class WasmSectionsTest(unittest.TestCase):
    def test_header_only_is_accepted(self):
        self.assertEqual(stripped_wasm(HEADER, True), HEADER)

    def test_debug_sections_are_refused(self):
        for name in (b"name", b".debug_info"):
            wasm = HEADER + b"\0" + bytes([len(name) + 1, len(name)]) + name
            with self.assertRaises(ValueError, msg=f"accepted forbidden section {name!r}"):
                stripped_wasm(wasm, True)

    def test_invalid_lengths_are_refused(self):
        for invalid in (
            HEADER + b"\0\x80\x80\x80\x80\x10",
            HEADER + b"\0\x80\x80\x80\x80\x80\x00",
            HEADER + b"\0\x07\x80\x80\x80\x80\x10\0",
        ):
            with self.assertRaises(ValueError, msg="accepted invalid u32 section or name length"):
                stripped_wasm(invalid, True)


if __name__ == "__main__":
    unittest.main()
