#!/usr/bin/env bash

# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
module="$(mktemp -d)"
trap 'rm -rf "$module"' EXIT
cp "$1" "$module/golf_py.so"
env -u PYTHONPATH GOLF_RENDERER=cpu PYTHONPATH="$module" python3 "$here/simulation_test.py"
