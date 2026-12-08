# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Check the architecture and minimum OS of actual cross-linked executables."""

import os
from pathlib import Path
import struct
import unittest


def version(name):
    parts = tuple(map(int, os.environ[name].split(".")))
    return (parts + (0, 0))[:3]


class CrossCompileTest(unittest.TestCase):
    def test_executables(self):
        default = version("MACOS_DEPLOYMENT_TARGET")
        newer = version("MACOS_NEWER_DEPLOYMENT_TARGET")
        self.assertNotEqual(default, newer)
        sdk = version("MACOS_SDK_VERSION")
        x86_64, arm64 = 0x01000007, 0x0100000C
        for kind in ["HELLO", "HEADERS"]:
            for suffix, cpu, minimum in [
                ("X86_64", x86_64, default),
                ("ARM64", arm64, default),
                ("ARM64_NEWER", arm64, newer),
            ]:
                with self.subTest(kind=kind, variant=suffix):
                    data = Path(os.environ[f"{kind}_{suffix}"]).read_bytes()
                    magic, actual_cpu, _, filetype, ncmds = struct.unpack_from("<5I", data)
                    self.assertEqual(magic, 0xFEEDFACF)
                    self.assertEqual(actual_cpu, cpu)
                    self.assertEqual(filetype, 2)  # MH_EXECUTE
                    offset = 32
                    versions = []
                    for _ in range(ncmds):
                        command, size = struct.unpack_from("<2I", data, offset)
                        if command == 0x32:  # LC_BUILD_VERSION
                            platform, min_os, sdk_version = struct.unpack_from("<3I", data, offset + 8)
                            self.assertEqual(platform, 1)  # PLATFORM_MACOS
                            self.assertEqual((sdk_version >> 16, sdk_version >> 8 & 255, sdk_version & 255), sdk)
                            versions.append((min_os >> 16, min_os >> 8 & 255, min_os & 255))
                        if command in [0xC, 0x80000018, 0x8000001F]:
                            name_offset = struct.unpack_from("<I", data, offset + 8)[0]
                            name = data[offset + name_offset : offset + size].split(b"\0", 1)[0]
                            self.assertNotIn(b"/nix/store/", name)
                        offset += size
                    self.assertEqual(versions, [minimum])


if __name__ == "__main__":
    unittest.main()
