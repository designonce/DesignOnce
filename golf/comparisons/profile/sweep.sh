#!/usr/bin/env bash

# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

#
# Records the corpus sweep on some of its files with perf: ./sweep.sh OUT.data admix/multifeature2.step ...
# Extra arguments for `perf record` go in PERF_ARGS, e.g. PERF_ARGS="--call-graph dwarf".
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
# Absolute, as the script changes directory before it writes it.
out="$(realpath -m "$1")"
shift
cd "$here"
binary=$(buck2 build -m release oss//golf/crates/golf_kernel_tests:example-sweep-bin \
  --show-full-output 2>/dev/null | awk '{print $2}' | tail -1)
data=$(buck2 build -m release oss//golf/crates/golf_test_data:data --show-full-output 2>/dev/null \
  | awk '{print $2}' | tail -1)
# A copy, so that a build during or after the run does not replace the binary `perf report` reads.
copy="$out.bin"
cp "$binary" "$copy"
paths=()
for f in "$@"; do
  paths+=("$data/$f")
done
# shellcheck disable=SC2086 # PERF_ARGS is split into words on purpose
GOLF_TEST_DATA_DIR="$data" perf record -o "$out" --call-graph fp ${PERF_ARGS:-} -- "$copy" "${paths[@]}"
