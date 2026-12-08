#!/usr/bin/env bash

# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

# Runs smoke.py against the built extension.
#   ./smoke.sh GOLF_PY_SO
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
module="$(mktemp -d)"
trap 'rm -rf "$module"' EXIT
cp "$1" "$module/golf_py.so"
env -u PYTHONPATH PYTHONPATH="$module" python3 "$here/smoke.py"
