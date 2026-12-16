#!/usr/bin/env bash

# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

# Runs golf-live end to end with a real worker.
# GOLF_PARASOLID_FIXTURES names the directory with the Parasolid fixtures.
#   ./check.sh GOLF_LIVE GOLF_PY_SO WORKER_DIR [TEST ...]
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
scratch="$(mktemp -d)"
trap 'rm -rf "$scratch"' EXIT
mkdir "$scratch/module"
cp "$2" "$scratch/module/golf_py.so"
export GOLF_LIVE="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
export GOLF_LIVE_RENDERER=cpu
export GOLF_RENDERER=cpu
# `golf render --cpu-fallback` draws with golf_render, whatever browser the host has.
export GOLF_RENDER_BROWSER=none
if [[ -n "${GOLF_PARASOLID_FIXTURES:-}" ]]; then
    export GOLF_PARASOLID_FIXTURES="$(cd "$GOLF_PARASOLID_FIXTURES" && pwd)"
fi
export PYTHONPATH="$scratch/module:$(cd "$3" && pwd)"
# The worker sources are a Buck output; bytecode written there would change what later builds see.
export PYTHONDONTWRITEBYTECODE=1
export TMPDIR="$scratch"
# Each temporary project starts outside any ambient repository on the test host.
export GIT_CEILING_DIRECTORIES="$scratch"
cd "$here"
shift 3
if [ "$#" -eq 0 ]; then set -- test_server; fi
python3 -m unittest -v "$@"
