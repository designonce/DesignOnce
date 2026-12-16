#!/usr/bin/env bash

# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

# Runs the worker's tests against a built golf_py, with the interpreter given.
#   ./check.sh PYTHON GOLF_PY_SO
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
scratch="$(mktemp -d)"
trap 'rm -rf "$scratch"' EXIT
# golf_py's folder is on the search path, so it is installed code to the worker: the tests' own
# files go in another folder.
module="$scratch/module"
mkdir "$module" "$scratch/tmp"
cp "$2" "$module/golf_py.so"
export TMPDIR="$scratch/tmp"
# The sources are Buck inputs; write no bytecode beside them.
export PYTHONDONTWRITEBYTECODE=1
cd "$here/tests"
env -u PYTHONPATH PYTHONPATH="$module:$here" "$1" -m unittest -v test_worker test_artifact test_dependencies test_build_graph test_revisions test_assembly_comparison
