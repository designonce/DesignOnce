#!/usr/bin/env bash

# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

# Runs the Node unit tests in a staged tree (src/, tests/, golf_js/, node_modules/):
#   ./run-unit.sh NODE TREE
set -euo pipefail
cd "$2"
exec "$1" --test --disable-warning=ExperimentalWarning 'tests/unit/**/*.test.ts'
