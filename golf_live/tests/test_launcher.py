# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import importlib.util
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
from types import ModuleType
import unittest
from unittest.mock import patch


def launcher(package):
    module = ModuleType("design_once")
    module.__package__ = "design_once"
    module.__file__ = str(package / "__init__.py")
    source = Path(os.environ["GOLF_BUNDLED_LAUNCHER"]).read_text()
    exec(compile(source, module.__file__, "exec"), module.__dict__)
    return module


class BundledLauncherTest(unittest.TestCase):
    def test_bundled_launcher_uses_its_own_package(self):
        with tempfile.TemporaryDirectory(prefix="launcher with spaces ") as temp:
            package = Path(temp) / "site packages/design_once"
            module = launcher(package)
            python = str(Path(temp) / "python install/bin/python3")
            environment = {"PYTHONPATH": "existing python path", "PATH": "existing path", "OTHER": "keep"}
            with (
                patch.dict(os.environ, environment, clear=True),
                patch.object(sys, "executable", python),
                patch.object(sys, "argv", ["golf", "run", "part with spaces.py"]),
                patch.object(sys, "platform", "linux"),
                patch.object(importlib.util, "find_spec", side_effect=AssertionError("must not search packages")),
                patch.object(os, "execve", side_effect=RuntimeError("exec called")) as execute,
                patch.object(subprocess, "call") as child,
                self.assertRaisesRegex(RuntimeError, "exec called"),
            ):
                module.main()
            executable = str(package / "bin/golf")
            execute.assert_called_once_with(
                executable,
                [executable, "run", "part with spaces.py"],
                {
                    **environment,
                    "GOLF_LAUNCHER_PYTHON": python,
                },
            )
            child.assert_not_called()

    def test_bundled_launcher_preserves_worker_env_and_windows_exit(self):
        with tempfile.TemporaryDirectory(prefix="windows launcher ") as temp:
            package = Path(temp) / "site packages/design_once"
            module = launcher(package)
            python = str(Path(temp) / "python install/python.exe")
            environment = {
                "PYTHONPATH": "existing python path",
                "PATH": "existing path",
                "GOLF_LIVE_WORKER": "custom-worker --flag",
                "OTHER": "keep",
            }
            for status in [0, 37, 130]:
                with (
                    self.subTest(status=status),
                    patch.dict(os.environ, environment, clear=True),
                    patch.object(sys, "executable", python),
                    patch.object(sys, "argv", ["golf", "run", "part with spaces.py"]),
                    patch.object(sys, "platform", "win32"),
                    patch.object(os, "pathsep", ";"),
                    patch.object(importlib.util, "find_spec", side_effect=AssertionError("must not search packages")),
                    patch.object(os, "execve") as execute,
                    patch.object(signal, "signal") as signals,
                    patch.object(subprocess, "call", return_value=status) as child,
                    self.assertRaises(SystemExit) as stopped,
                ):
                    module.main()
                self.assertEqual(stopped.exception.code, status)
                executable = str(package / "bin/golf.exe")
                child.assert_called_once_with(
                    [executable, "run", "part with spaces.py"],
                    env={
                        **environment,
                        "GOLF_LAUNCHER_PYTHON": python,
                    },
                )
                signals.assert_called_once_with(signal.SIGINT, signal.SIG_IGN)
                execute.assert_not_called()
