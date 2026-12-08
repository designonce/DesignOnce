#!/usr/bin/env bash

# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

# Reads the result of the TypeScript build action: ./typecheck.sh RESULT
set -euo pipefail
cat "$1"
