# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import contextlib
import io
from pathlib import Path
import tempfile
import unittest
from unittest import mock

from splat import flatten_winsysroot, main


class LicenseTest(unittest.TestCase):
    def test_refuses_to_download_without_accepted_license(self):
        arguments = ["splat.py"]
        for name in [
            "xwin",
            "channel-manifest",
            "package-manifest",
            "package-manifest-listed-sha256",
            "crt-version",
            "sdk-version",
            "ca-bundle",
            "out",
        ]:
            arguments += [f"--{name}", "unused"]
        stderr = io.StringIO()
        with (
            mock.patch("sys.argv", arguments),
            mock.patch("subprocess.call") as call,
            contextlib.redirect_stderr(stderr),
        ):
            self.assertEqual(main(), 1)
        call.assert_not_called()
        self.assertIn("accept_msvc_license = true", stderr.getvalue())


class SdkLayoutTest(unittest.TestCase):
    def test_versioned_paths_preserve_content_without_directory_cycles(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            crt = root / "VC/Tools/MSVC/14.44.35207/include"
            crt.mkdir(parents=True)
            (crt / "stddef.h").write_text("CRT header")
            for kind in ("Include", "Lib"):
                directory = root / "Windows Kits/10" / kind / "10.0.26100"
                (directory / "ucrt").mkdir(parents=True)
                (directory / "ucrt/Windows.h").write_text("SDK content")
                (directory / "ucrt/windows.h").symlink_to("Windows.h")
            gl = root / "Windows Kits/10/Include/10.0.26100/um/gl"
            gl.mkdir(parents=True)
            (gl / "gl.h").write_text("GL header")
            flatten_winsysroot(root, "10.0.26100")
            for kind in ("include", "lib"):
                directory = root / "sdk" / kind
                versioned = directory / "10.0.26100"
                self.assertFalse(versioned.is_symlink())
                self.assertEqual(
                    sorted(p.name for p in versioned.iterdir()), ["ucrt", "um"] if kind == "include" else ["ucrt"]
                )
                self.assertEqual((versioned / "ucrt/windows.h").read_text(), "SDK content")
                self.assertEqual((directory / "ucrt/windows.h").readlink(), Path("Windows.h"))
            self.assertEqual((root / "crt/include/stddef.h").read_text(), "CRT header")
            self.assertEqual((root / "sdk/Include/10.0.26100/um/GL/gl.h").read_text(), "GL header")
            self.assertFalse((root / "VC").exists())
            self.assertFalse((root / "Windows Kits").exists())

    def test_missing_or_ambiguous_crt_layout_is_rejected_before_moving_files(self):
        for versions in ([], ["14.44.35207", "14.45.00000"]):
            with self.subTest(versions=versions), tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary)
                msvc = root / "VC/Tools/MSVC"
                msvc.mkdir(parents=True)
                for version in versions:
                    (msvc / version).mkdir()
                with self.assertRaisesRegex(ValueError, f"Expected one MSVC version.*found {len(versions)}"):
                    flatten_winsysroot(root, "10.0.26100")
                self.assertEqual(sorted(path.name for path in msvc.iterdir()), versions)
                self.assertFalse((root / "crt").exists())


if __name__ == "__main__":
    unittest.main()
