#!/bin/sh
# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0
set -eu
scratch="$(mktemp -d "${HOME:?}/.cache/cinema-lock-test.XXXXXX")"
trap 'rm -rf "$scratch"' EXIT HUP INT TERM
mkdir -p "$HOME/.cache/cinema" "$scratch/one" "$scratch/two"
contend() (
    export TMPDIR="$scratch/$1" BUCK2_ISOLATION_DIR="$1"
    exec 8>>"$HOME/.cache/cinema/local-gpu.lock"
    flock 8
    if ! mkdir "$scratch/active" 2>/dev/null; then
        printf 'overlap: %s\n' "$1" >>"$scratch/overlap"
    fi
    printf '%s started\n' "$1" >>"$scratch/events"
    sleep 0.3
    rmdir "$scratch/active"
    printf '%s stopped\n' "$1" >>"$scratch/events"
)
contend one &
first=$!
contend two &
second=$!
wait "$first"
wait "$second"
test ! -e "$scratch/overlap"
test "$(wc -l <"$scratch/events")" -eq 4
printf 'Different TMPDIR and isolation values held one GPU lock without overlap.\n'
