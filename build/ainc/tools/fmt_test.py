# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import os
import subprocess
import tempfile
import unittest
from pathlib import Path


class FmtSh(unittest.TestCase):
    def test_formatter_failures_report_file_paths_and_continue(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            scripts = {
                "buck2": """case "$1 $2" in
  'root --kind') echo "$FAKE" ;;
  'audit config') echo '{"ainc.ci_cells": "oss"}' ;;
  'audit cell')
    case "$4" in
      prelude|shim) printf '{"%s":"%s/%s"}\\n' "$4" "$FAKE" "$4" ;;
      *) printf '{"oss":"%s"}\\n' "$FAKE" ;;
    esac ;;
  bxl*) ;;
  *) exit 2 ;;
esac
""",
                "fd": """case "$*" in
  *'-e toml'*)
    echo 'ERROR taplo: the file is not properly formatted: config/broken.toml' >&2
    exit 1 ;;
  *'-e nix'*)
    case "$*" in
      *--quiet*) ;;
      *) echo 'Requires formatting: nix/broken.nix' >&2 ;;
    esac
    exit 2 ;;
  *'-e md'*) touch "$FAKE/continued" ;;
  '-t f'*) echo BUCK ;;
esac
""",
                "buildifier": "exit 0\n",
                "biome": "exit 0\n",
            }
            for name, script in scripts.items():
                path = root / name
                path.write_text("#!/bin/sh\n" + script)
                path.chmod(0o755)
            env = dict(os.environ, FAKE=directory, PATH=f"{root}:{os.environ['PATH']}")
            result = subprocess.run(
                ["bash", os.path.abspath(os.environ["FMT_SH"]), "--check"],
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 1, result.stderr)
            self.assertIn("config/broken.toml", result.stderr)
            self.assertIn("TOML files need formatting", result.stderr)
            self.assertIn("nix/broken.nix", result.stderr)
            self.assertIn("Nix files need formatting", result.stderr)
            self.assertTrue((root / "continued").exists())


if __name__ == "__main__":
    unittest.main()
