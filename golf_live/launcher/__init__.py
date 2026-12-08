# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

"""Runs golf-live from the platform package that the installer selected.

The worker it starts runs on this Python, and imports golf_py and golf_live_worker from the platform
package's `python` folder.
"""

import os
import sys

from .project_env import enter_project

from ._platform import find, not_installed_message


def main():
    enter_project()
    found = find()
    if found is None:
        sys.exit(not_installed_message())
    package, path = found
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
