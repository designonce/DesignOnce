# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

from pathlib import Path
import subprocess
import unittest
from unittest.mock import patch

import run_darling


class DarlingRunnerTest(unittest.TestCase):
    def test_container_arguments_exit_status_and_cleanup(self):
        arguments = ["space here", "$(touch should-not-exist)", "quote'and\"quote"]
        with (
            patch("sys.argv", ["runner", "shell", "/bin/darling", "a binary", *arguments]),
            patch.object(
                run_darling.subprocess,
                "run",
                side_effect=[subprocess.CompletedProcess([], 7), subprocess.CompletedProcess([], 0)],
            ) as run,
        ):
            self.assertEqual(run_darling.main(), 7)
        invocation, shutdown = run.call_args_list
        self.assertEqual(
            invocation.args[0],
            ["/bin/darling", "exec", str(Path("a binary").resolve()), *arguments],
        )
        self.assertEqual(shutdown.args[0], ["/bin/darling", "shutdown"])
        self.assertEqual(invocation.kwargs["env"]["DPREFIX"], shutdown.kwargs["env"]["DPREFIX"])
        self.assertFalse(Path(invocation.kwargs["env"]["HOME"]).exists())

    def test_standalone_passes_arguments_without_a_shell(self):
        with (
            patch("sys.argv", ["runner", "standalone", "/bin/darling-run", "binary", "a b", "$(anything)"]),
            patch.object(run_darling.subprocess, "run", return_value=subprocess.CompletedProcess([], 9)) as run,
        ):
            self.assertEqual(run_darling.main(), 9)
        run.assert_called_once()
        self.assertEqual(
            run.call_args.args[0], ["/bin/darling-run", str(Path("binary").resolve()), "a b", "$(anything)"]
        )
        self.assertFalse(Path(run.call_args.kwargs["env"]["TMPDIR"]).exists())


if __name__ == "__main__":
    unittest.main()
