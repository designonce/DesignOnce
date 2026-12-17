#!/usr/bin/env bash

# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

# Checks that Cargo builds and documents the workspace, for users without Buck, with no warning
# from rustc or rustdoc, and that the crates that are published can be packaged for crates.io. Run
# it inside the dev shell. Vendored crates allow their warnings in their own Cargo.toml, so they do
# not fail it.

set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

# Runs a Cargo command and fails if it fails or reports any rustc or rustdoc diagnostic.
check() {
  local json status=0 phase=$2
  local timings_dir=${CI_CARGO_TIMINGS_DIR:-}
  local report="${CARGO_TARGET_DIR:-target}/cargo-timings/cargo-timing.html"
  if [[ -n "$timings_dir" ]]; then
    # Cargo overwrites this link for each command. Discard any restored copy first.
    if rm -f "$report"; then
      set -- "$@" --timings
    else
      timings_dir=
    fi
  fi
  json=$("$@" --locked --workspace --message-format=json) || status=$?
  if [[ -n "$timings_dir" && -f "$report" ]]; then
    # Move the latest link within the checkout. Cargo retains its timestamped copy.
    echo "cargo $phase exited, collecting timings"
    mkdir -p "$timings_dir" && mv "$report" "$timings_dir/cargo-$phase.html" ||
      echo "Could not save cargo $phase timings" >&2
    echo "cargo $phase timing collection finished, reading diagnostics"
  fi
  local diagnostics
  diagnostics=$(jq -r 'select(.reason == "compiler-message") | .message.rendered' <<<"$json")
  if [ -n "$diagnostics" ]; then
    printf '%s\n' "$diagnostics"
    echo "$*: warnings or errors above" >&2
    return 1
  fi
  return "$status"
}

# Source-only PRs already run affected tests under Buck.
targets=(--all-targets)
if [[ ${CI_CARGO_SOURCE_ONLY:-} == true ]]; then
  echo "Source-only PR: checking default targets"
  targets=()
fi
echo "==> cargo check"
check cargo check "${targets[@]}"
echo "==> cargo doc"
# Every PR checks rustdoc diagnostics. Pushes, manual and local runs also render HTML.
if [[ ${GITHUB_EVENT_NAME:-} == pull_request ]]; then
  echo "Checking documentation without rendering HTML"
  RUSTDOCFLAGS="${RUSTDOCFLAGS:+$RUSTDOCFLAGS }--emit=dep-info" check cargo doc --no-deps
else
  check cargo doc --no-deps
fi

# A dry run of `cargo publish`, without building each package: crates.io's checks of each published
# crate's manifest and dependencies.
echo "==> cargo publish"
cargo publish --locked --workspace --dry-run --no-verify --allow-dirty
echo "==> cargo complete"
