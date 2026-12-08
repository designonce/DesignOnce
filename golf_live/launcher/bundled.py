# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Runs golf and its Python worker from this package, without platform-package discovery."""

import os
import sys

from .project_env import enter_project


def main() -> None:
    enter_project()
    package = os.path.dirname(os.path.abspath(__file__))
    path = os.path.join(package, "bin", "golf.exe" if sys.platform == "win32" else "golf")
    env = os.environ.copy()
    env["GOLF_LAUNCHER_PYTHON"] = sys.executable
    argv = [path, *sys.argv[1:]]
    if sys.platform != "win32":
        os.execve(path, argv, env)

    # Windows has no exec. Leave Ctrl-C to the child, which receives it from the console.
    import signal
    import subprocess

    signal.signal(signal.SIGINT, signal.SIG_IGN)
    sys.exit(subprocess.call(argv, env=env))
