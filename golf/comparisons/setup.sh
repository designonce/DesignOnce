#!/usr/bin/env bash

# Copyright (C) 2026 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

# Creates comparisons/.venv with the pinned packages, and comparisons/.libs with the system
# libraries OCCT's wheel needs that the Nix shell does not provide.
set -euo pipefail
cd "$(dirname "$0")"
uv venv -q .venv --python 3.13 --allow-existing
env -u PYTHONPATH uv pip install -q --python .venv/bin/python -r requirements.txt
mkdir -p .libs
gcc_lib=$(dirname "$(gcc -print-file-name=libstdc++.so.6)")
case "$(uname -m)" in
  x86_64) arch="x86-64" ;;
  aarch64) arch="AArch64" ;;
  *) arch="" ;;
esac
# The system's copy of a library, from the loader's cache, or else /usr/lib. The dev shell's own
# ldconfig has no cache, so the system's is tried first.
system_lib() {
  local ldconfig=/sbin/ldconfig found
  [ -x "$ldconfig" ] || ldconfig=ldconfig
  found=$("$ldconfig" -p 2>/dev/null | awk -v l="$1" -v a="$arch" '$1 == l && index($0, a) { print $NF; exit }' || true)
  echo "${found:-/usr/lib/$1}"
}
for _ in $(seq 1 30); do
  out=$(env -u PYTHONPATH LD_LIBRARY_PATH="$gcc_lib:$PWD/.libs" .venv/bin/python -c "import build123d" 2>&1 || true)
  lib=$(echo "$out" | sed -n 's/.*ImportError: \([^:]*\): cannot open.*/\1/p' | tail -1)
  [ -z "$lib" ] && break
  ln -sf "$(system_lib "$lib")" ".libs/$lib"
done
env -u PYTHONPATH LD_LIBRARY_PATH="$gcc_lib:$PWD/.libs" .venv/bin/python -c "import build123d; print('build123d', build123d.__version__)"
