#!/usr/bin/env bash

# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

# Everything CI checks in the public repo. Run it inside the dev shell, from anywhere in the repo:
# `nix develop --command tools/ci.sh`. It stops at the first failure.
#
# Name a part to run only that part: `chores`, `test` or `cargo`. CI runs each part as its own job
# (.github/workflows/ci.yml). The private repo runs the same jobs on its export of oss/
# (buck2/export_oss.py), for each pull request before it is merged, so a change that breaks the
# public repo is not exported.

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

parts=("$@")
[ ${#parts[@]} -gt 0 ] || parts=(chores test cargo)
for part in "${parts[@]}"; do
  case "$part" in
    chores | test | cargo) ;;
    *)
      echo "tools/ci.sh: unknown part $part (chores, test, cargo)" >&2
      exit 1
      ;;
  esac
done

for part in "${parts[@]}"; do
  case "$part" in
    chores)
      step "bargo chores --check: headers, generated files, formatting, warnings, licences"
      bargo chores --check
      ;;
    test)
      step "Buck: test with release optimization and debug assertions"
      # The local browser and GPU tests need a local setup, so CI does not run them.
      python3 tools/ci_tests.py //... -m test --exclude cinema_local wine darling wasi
      ;;
    cargo)
      step "Cargo: check and document with no warning, and package the published crates"
      # For users without Buck: cargo check of every target and cargo doc with no warning, then a
      # dry run of `cargo publish` (crates.io's checks of each manifest and its dependencies). The
      # tests run under Buck; building them with Cargo as well needs more memory than CI's 8 GiB
      # pods have.
      tools/cargo_check.sh
      ;;
  esac
done
