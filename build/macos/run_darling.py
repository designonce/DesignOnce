# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import os
from pathlib import Path
import subprocess
import sys
import tempfile


def main():
    mode, darling, binary, *args = sys.argv[1:]
    with tempfile.TemporaryDirectory(prefix="buck-darling-") as directory:
        env = os.environ | {"DPREFIX": directory + "/prefix", "HOME": directory}
        if mode == "standalone":
            env["TMPDIR"] = directory
            return subprocess.run([darling, str(Path(binary).resolve()), *args], env=env, check=False).returncode
        try:
            return subprocess.run(
                [darling, "exec", str(Path(binary).resolve()), *args],
                env=env,
                check=False,
            ).returncode
        finally:
            subprocess.run([darling, "shutdown"], env=env, check=False)


if __name__ == "__main__":
    sys.exit(main())
