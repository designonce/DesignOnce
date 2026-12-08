#!/usr/bin/env bash

# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

# Builds golf_py, with golf_py.compat, in release and puts it on the comparisons' Python path.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
bindings="$(cd "$here/../../bindings/python" && pwd)"
cd "$here"
built=$(buck2 build -m release oss//bindings/python/golf_py:golf_py-linux --show-full-output | awk '{print $2}' | tail -1)
cp "$built" "$bindings/golf_py.so"
echo "golf_py -> $bindings/golf_py.so"
