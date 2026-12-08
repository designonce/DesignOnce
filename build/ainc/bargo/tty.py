# Copyright (C) 2023 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

import sys
import os


class bcolors:
    HEADER = "\033[95m"
    OKBLUE = "\033[94m"
    OKCYAN = "\033[96m"
    OKGREEN = "\033[92m"
    WARNING = "\033[93m"
    FAIL = "\033[91m"
    ENDC = "\033[0m"
    BOLD = "\033[1m"
    UNDERLINE = "\033[4m"
    RESET = "\033[0m"


isatty = os.isatty(sys.stderr.fileno())


def perror(*args, color=bcolors.FAIL, **kwargs):
    global _isatty
    if isatty:
        print(color, end="", file=sys.stderr)
    print(*args, **kwargs, file=sys.stderr)
    if isatty:
        print(bcolors.RESET, end="", file=sys.stderr)
        sys.stderr.flush()


def pwarn(*args, **kwargs):
    perror(*args, color=bcolors.WARNING, **kwargs)


def ok(*args, **kwargs):
    perror(*args, color=bcolors.OKGREEN, **kwargs)
