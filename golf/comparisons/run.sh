#!/usr/bin/env bash

# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

# Runs a Python script in the comparison environment: ./run.sh reference.py
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
gcc_lib=$(dirname "$(gcc -print-file-name=libstdc++.so.6)")
exec env -u PYTHONPATH LD_LIBRARY_PATH="$gcc_lib:$here/.libs" PYTHONPATH="$here:$here/../../bindings/python" \
  "$here/.venv/bin/python" "$@"
