#!/usr/bin/env bash
# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

# Checks Python stub freshness and Python/JavaScript declaration parity.
# Usage: lint.sh STUB_GENERATOR GOLF_PY_PYI GOLF_JS_PACKAGE_DIR
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
status=0
generated="$(mktemp)"
trap 'rm -f "$generated"' EXIT
if "$1" > "$generated"; then
    if ! diff -u "$2" "$generated"; then
        echo "$2:1: stale Python declarations; regenerate with buck2 run oss//bindings/golf_bind:stub" >&2
        status=1
    fi
else
    echo "$2:1: Python declaration generation failed" >&2
    status=1
fi
python3 "$here/declarations.py" "$2" "$3/golf_js.d.ts" || status=1
exit "$status"
