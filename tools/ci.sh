#!/usr/bin/env bash

# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

# Everything CI checks in the public repo. Run it inside the dev shell, from anywhere in the repo:
# `nix develop --command tools/ci.sh`. It stops at the first failure.
#
# The private repo runs this too, on its export of oss/ (buck2/export_oss.py), so a change that
# breaks the public repo fails before it is exported.

set -euo pipefail
cd "$(git rev-parse --show-toplevel)"

# In the private repo, // is not the open-source code.
if [ "$(buck2 audit config --json ainc.oss_repo | jq -r '."ainc.oss_repo"')" != true ]; then
  echo "tools/ci.sh checks the public repo. In the private repo, run it on an export: see buck2/export_oss.py." >&2
  exit 1
fi

step() {
  echo
  echo "==> $*"
}

step "bargo chores --check: headers, generated files, formatting, warnings, licences"
bargo chores --check

step "Buck: test with release optimization and debug assertions"
# The local browser and GPU tests need a local setup, so CI does not run them.
python3 tools/ci_tests.py //... -m test --exclude cinema_local wine darling wasi

step "Cargo: build and test"
cargo build --locked --workspace --all-targets
cargo test --locked --workspace

step "Cargo: package the crates that are published"
# A dry run of `cargo publish`, without building each package: crates.io's checks of each published
# crate's manifest and dependencies. --allow-dirty, as an export need not be a clean Git checkout.
cargo publish --locked --workspace --dry-run --no-verify --allow-dirty
