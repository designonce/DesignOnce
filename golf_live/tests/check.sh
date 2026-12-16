#!/usr/bin/env bash

# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

# Runs golf-live end to end with a real worker.
# GOLF_PARASOLID_FIXTURES names the directory with the Parasolid fixtures.
#   ./check.sh --wheel TEST ...
#   ./check.sh GOLF_LIVE GOLF_PY_SO WORKER_DIR [TEST ...]
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
scratch="$(mktemp -d)"
trap 'rm -rf "$scratch"' EXIT
if [[ "$1" == --wheel ]]; then
    # Keep the executable, Python extension, worker and build ID from the same wheel.
    python3 -m zipfile -e "$GOLF_WHEEL_LINUX" "$scratch/wheel"
    export GOLF_DIST="$scratch/wheel/design_once"
    chmod +x "$GOLF_DIST/bin/golf"
    export GOLF_LIVE="$GOLF_DIST/bin/golf"
    export PYTHONPATH="$GOLF_DIST/python:$scratch/wheel"
    export GOLF_LIVE_BUILT="$GOLF_LIVE"
    export GOLF_DIST_PYTHON="$PYTHONPATH"
    shift
else
    mkdir "$scratch/module"
    cp "$2" "$scratch/module/golf_py.so"
    export GOLF_LIVE="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
    export PYTHONPATH="$scratch/module:$(cd "$3" && pwd)"
    export GOLF_LIVE_BUILT="$GOLF_DIST/bin/golf-live"
    export GOLF_DIST_PYTHON="$GOLF_DIST/python"
    shift 3
fi
export GOLF_LIVE_RENDERER=cpu
export GOLF_RENDERER=cpu
# `golf render --cpu-fallback` draws with golf_render, whatever browser the host has.
export GOLF_RENDER_BROWSER=none
if [[ -n "${GOLF_PARASOLID_FIXTURES:-}" ]]; then
    export GOLF_PARASOLID_FIXTURES="$(cd "$GOLF_PARASOLID_FIXTURES" && pwd)"
fi
# When running from Buck outputs, bytecode would change what later builds see.
export PYTHONDONTWRITEBYTECODE=1
export TMPDIR="$scratch"
# Each temporary project starts outside any ambient repository on the test host.
export GIT_CEILING_DIRECTORIES="$scratch"
cd "$here"
if [ "$#" -eq 0 ]; then set -- test_server; fi
python3 -m unittest -v "$@"
