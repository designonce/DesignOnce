# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Check that the macOS wheel's native files load on the macOS version and CPU its tag names."""

import os
from pathlib import Path
import struct
import unittest
from unittest.mock import patch
import zipfile

import wheel_cache

ARM64 = 0x0100000C
LC_BUILD_VERSION = 0x32
LC_CODE_SIGNATURE = 0x1D
LC_SYMTAB = 0x2
# LC_LOAD_DYLIB, LC_LOAD_WEAK_DYLIB and LC_REEXPORT_DYLIB
LOAD_DYLIB = {0xC, 0x80000018, 0x8000001F}


def mach_o(data):
    """The CPU, file type, minimum macOS version, libraries and whether a Mach-O file is signed."""
    magic, cpu, _, filetype, count = struct.unpack_from("<5I", data)
    assert magic == 0xFEEDFACF, hex(magic)
    offset, minimum, libraries, signed = 32, None, [], False
    for _ in range(count):
        command, size = struct.unpack_from("<2I", data, offset)
        if command == LC_BUILD_VERSION:
            version = struct.unpack_from("<I", data, offset + 12)[0]
            minimum = (version >> 16, version >> 8 & 255)
        elif command == LC_CODE_SIGNATURE:
            signed = True
        elif command in LOAD_DYLIB:
            start = offset + struct.unpack_from("<I", data, offset + 8)[0]
            libraries.append(data[start : offset + size].split(b"\0", 1)[0].decode())
        offset += size
    return cpu, filetype, minimum, libraries, signed


def looked_up_at_load(data):
    """The symbols a Mach-O file expects from any file loaded before it, which the linker does not check."""
    names, offset = [], 32
    for _ in range(struct.unpack_from("<I", data, 16)[0]):
        command, size = struct.unpack_from("<2I", data, offset)
        if command == LC_SYMTAB:
            symbols, count, strings = struct.unpack_from("<3I", data, offset + 8)
            for entry in struct.iter_unpack("<IBBHQ", data[symbols : symbols + 16 * count]):
                name, kind, _, description, _ = entry
                # No N_STAB bits, N_UNDF, N_EXT, and the library ordinal DYNAMIC_LOOKUP_ORDINAL.
                if kind & 0xEF == 1 and description >> 8 == 0xFE:
                    start = strings + name
                    names.append(data[start : data.index(b"\0", start)].decode())
        offset += size
    return names


class MacosWheelTest(unittest.TestCase):
    def setUp(self):
        (self.wheel,) = Path(os.environ["GOLF_MACOS_WHEEL"]).iterdir()

    def test_native_files_match_the_wheel_tag(self):
        with zipfile.ZipFile(self.wheel) as archive:
            for name, filetype in [("bin/golf", 2), ("python/golf_py.so", 6)]:  # MH_EXECUTE, MH_DYLIB
                with self.subTest(name=name):
                    cpu, actual, minimum, libraries, signed = mach_o(archive.read("design_once/" + name))
                    self.assertEqual((cpu, actual, minimum), (ARM64, filetype, (11, 0)))
                    # arm64 macOS refuses to run unsigned code.
                    self.assertTrue(signed)
                    self.assertTrue(libraries)
                    for library in libraries:
                        self.assertTrue(library.startswith(("/usr/lib/", "/System/Library/")), library)

    def test_the_extension_needs_only_python_symbols_at_load(self):
        with zipfile.ZipFile(self.wheel) as archive:
            names = looked_up_at_load(archive.read("design_once/python/golf_py.so"))
        self.assertTrue(names)
        self.assertEqual([name for name in names if not name.startswith(("_Py", "__Py"))], [])

    def test_the_plugin_asks_for_this_wheel_on_an_arm64_mac(self):
        version = self.wheel.name.split("-")[1]
        with (
            patch.object(wheel_cache.sys, "platform", "darwin"),
            patch.object(wheel_cache.platform, "machine", return_value="arm64"),
        ):
            self.assertEqual(wheel_cache.wheel_name(version), self.wheel.name)


if __name__ == "__main__":
    unittest.main()
