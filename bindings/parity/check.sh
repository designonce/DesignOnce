#!/usr/bin/env bash

# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

# Builds the same parts through golf_py and golf_js and fails where what they print differs, does
# the same for a session (check, commit, inspect, validate, contacts, export, restore). Python's
# images are checked in session.py; golf_js draws none.
#   ./check.sh GOLF_PY_SO GOLF_JS_PACKAGE_DIR
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
module="$(mktemp -d)"
trap 'rm -rf "$module"' EXIT
cp "$1" "$module/golf_py.so"
env -u PYTHONPATH PYTHONPATH="$module" python3 "$here/parts.py" > "$module/python.jsonl"
node "$here/parts.mjs" "$2" > "$module/javascript.jsonl"
python3 "$here/compare.py" "$module/python.jsonl" "$module/javascript.jsonl"
env -u PYTHONPATH PYTHONPATH="$module" python3 "$here/session.py" > "$module/session-python.jsonl"
node "$here/session.mjs" "$2" > "$module/session-javascript.jsonl"
python3 "$here/compare.py" "$module/session-python.jsonl" "$module/session-javascript.jsonl"
