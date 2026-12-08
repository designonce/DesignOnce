#!/bin/sh

# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

# Usage: wbg_wrapper.sh WASM_BINDGEN_CLI INPUT --out-dir DIR [other CLI arguments].
set -eu
out_dir=""
previous=""
for arg in "$@"; do
    if [ "$previous" = "--out-dir" ]; then
        out_dir="$arg"
        previous=""
        continue
    fi
    case "$arg" in
        --out-dir=*) out_dir="${arg#--out-dir=}" ;;
        --out-dir) previous="--out-dir" ;;
    esac
done
if [ -z "$out_dir" ]; then
    echo 'wbg_wrapper: --out-dir is required' >&2
    exit 2
fi
"$@"
# wasm-bindgen does not create snippets/ when there are no snippets.
if [ ! -d "$out_dir" ]; then
    echo "wbg_wrapper: wasm-bindgen omitted output directory $out_dir" >&2
    exit 1
fi
mkdir -p "$out_dir/snippets"
