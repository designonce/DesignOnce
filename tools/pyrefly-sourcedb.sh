#!/usr/bin/env bash

# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

# Pyrefly's source database query (the `custom` build system in pyrefly.toml). Pyrefly calls this
# with `@<argfile>` and reads the database from stdout; prelude//python/sourcedb/pyrefly.bxl writes
# the database to a file and prints its path.

set -euo pipefail

# The project root: oss/tools/.. is not the root in the private repo.
cd "$(dirname "$0")"
cd "$(buck2 root --kind project)"
db=$(buck2 bxl --reuse-current-config prelude//python/sourcedb/pyrefly.bxl:main "$@")
cat "$db"
