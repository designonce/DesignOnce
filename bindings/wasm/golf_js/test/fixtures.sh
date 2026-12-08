#!/usr/bin/env bash

# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

# Runs fixtures.mjs with Node: ./fixtures.sh PACKAGE_DIR REFERENCE_JSON BORROW_FIXTURE PANIC_FIXTURE
set -euo pipefail
exec node "$(dirname "$0")/fixtures.mjs" "$@"
