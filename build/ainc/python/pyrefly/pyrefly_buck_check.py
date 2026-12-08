# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import os
import sys

from ainc_python.wheel_scripts import wheel_script


def main() -> None:
    pyrefly = str(wheel_script("pyrefly", "pyrefly"))
    # pyrefly adds PYTHONPATH to its search path.
    env = {k: v for k, v in os.environ.items() if k != "PYTHONPATH"}
    os.execve(pyrefly, [pyrefly, "buck-check", "--color=never", *sys.argv[1:]], env)


if __name__ == "__main__":
    main()
