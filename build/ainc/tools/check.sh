#!/usr/bin/env bash

# Copyright (C) 2023 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

# check 
redecho() {
  echo -e "\033[31m$1\033[0m"
}
yellowecho() {
  echo -e "\033[33m$1\033[0m"
}

# --kind project: from inside a cell such as oss/, plain `buck2 root` prints the cell root.
cd "$(buck2 root --kind project)" || exit 1

# Usage: check.sh [TARGET_SET] [-v] [--clippy] [warn.bxl flags such as --json=true]
#
# By default, the cells in [ainc] ci_cells. In the public repo oss// is the root cell, so it is
# listed twice, which does no harm.
TARGET_SET=$(buck2 audit config --json ainc.ci_cells | jq -r '."ainc.ci_cells" | split(" ") | map(. + "//...") | join(" + ")')
VERBOSE=false
USE_CLIPPY=false
BXL_ARGS=()
while [[ $# -gt 0 ]]; do
  case "$1" in
    -v) VERBOSE=true ;;
    # clippy lints as well as compiler warnings, for every crate including its tests
    --clippy|--use-clippy=true) USE_CLIPPY=true ;;
    --use-clippy=false) USE_CLIPPY=false ;;
    -*) BXL_ARGS+=("$1") ;;
    *) TARGET_SET="$1" ;;
  esac
  shift
done
# In a bxl script, // means the script's own cell (oss in the private repo), not the root cell. Write the root cell's
# name into patterns that start with //.
TARGET_SET=$(sed -E 's#(^|[ (,])//#\1root//#g' <<<"$TARGET_SET")

ANY_BUILDS_FAILED=false
ANY_DIAGNOSTICS=false

# Only the rustdoc exit status matters. Leave generated HTML on the remote workers.
check_docs() {
  local documented docs
  # Exclude test binaries (rustdoc runs doctests for them) and skip incompatible platforms.
  if ! documented=$(buck2 uquery "kind('^(rust_library|rust_binary)\$', $TARGET_SET) - attrfilter(rustc_flags, '--test', $TARGET_SET)"); then
    redecho "buck2 uquery for Rust targets to document failed" >&2
    return 1
  fi
  [[ -n "$documented" ]] || return 0
  mapfile -t docs < <(sed 's/$/[doc]/' <<<"$documented")
  buck2 build --console simple --materializations none --keep-going --skip-incompatible-targets "${docs[@]}" >&2
}

python_types() {
  local typed typechecks
  if ! typed=$(buck2 uquery "attrfilter(typing, True, $TARGET_SET)"); then
    redecho "buck2 uquery for typed Python targets failed" >&2
    return 1
  fi
  [[ -n "$typed" ]] || return 0
  mapfile -t typechecks < <(sed 's/$/[typecheck]/' <<<"$typed")
  buck2 build --console simple "${typechecks[@]}" --show-full-output
}

# Let Buck share dependencies across the four checks. Keep their results separate
# so concurrent commands cannot interleave file names or Bargo's JSON diagnostics.
results=$(mktemp -d) || exit 1
trap 'rm -rf "$results"' EXIT
warn=(buck2 bxl --console simple oss//build/ainc/tools/warn.bxl:warn -- --target "$TARGET_SET" "${BXL_ARGS[@]}")
"${warn[@]}" > "$results/compiler" &
compiler_pid=$!
# Clippy checks one configuration per crate. The compiler also checks configurations
# selected by wrappers such as wasm_bindgen and the Windows cross-builds.
if $USE_CLIPPY; then
  "${warn[@]}" --use-clippy=true > "$results/clippy" &
  clippy_pid=$!
fi
check_docs &
docs_pid=$!
python_types > "$results/python" &
python_pid=$!

FILES=""
if wait "$compiler_pid"; then
  FILES=$(< "$results/compiler")
else
  redecho "Compiler diagnostics BXL failed" >&2
  ANY_BUILDS_FAILED=true
fi
if $USE_CLIPPY; then
  if wait "$clippy_pid"; then
    FILES+=$'\n'"$(< "$results/clippy")"
  else
    redecho "Clippy BXL failed" >&2
    ANY_BUILDS_FAILED=true
  fi
fi

# Loop over each filename the bxl gives us
#
while IFS= read -r file; do
  # if starts with fail:, then ANY_BUILDS_FAILED=true
  if [[ $file == fail:* ]]; then
    if $VERBOSE; then
      echo "failed / missing: ${file#fail:}" >&2
    fi
    ANY_BUILDS_FAILED=true
    continue
  fi

  # Check if the file exists and is not empty
  if [[ -f "$file" && -s "$file" ]]; then
    # Print the contents of the file, checking for error: as this may be a top level build target
    # (which is not failed/missing as above)
    # the sed removes escape sequences.
    COUNT=$(< "$file" sed -r "s/\x1B\[[0-9;]*[JKmsu]//g" | rg -c "^error: ")

    RELATIVE_PATH=$(realpath --relative-to=. "$file")
    TARGET=$(buck2 audit parse "$RELATIVE_PATH" 2>/dev/null | head -n2 | tail -n1)
    if [[ $COUNT -gt 0 ]]; then
      ANY_BUILDS_FAILED=true
      redecho "Action failed: $TARGET" >&2
    else
      yellowecho "Warnings: $TARGET" >&2
    fi
    # if $file is a .json, then prefix some text
    if [[ $file == *.json ]]; then
      jq -Mcn --arg target "$TARGET" '{
          "$message_type": "buck_target",
          message: $target,
          level: null,
          code: null,
          spans: [],
          children: [],
          rendered: ("Diagnostics for " + $target),
      }'
    fi
    cat "$file"

    # Set the flag to true since we found a file with content
    ANY_DIAGNOSTICS=true
  fi
done <<< "$FILES"

if ! wait "$docs_pid"; then
  yellowecho "Rust documentation check failed" >&2
  ANY_BUILDS_FAILED=true
fi
if ! wait "$python_pid"; then
  redecho "Python type check build failed" >&2
  ANY_BUILDS_FAILED=true
fi
# Buck can succeed even when the JSON reports type errors.
while read -r target path; do
  [[ -n "$path" ]] || continue
  if [[ $(jq '.errors | length' "$path") != 0 ]]; then
    yellowecho "Type errors: $target" >&2
    jq -r '.errors[] | tostring' "$path"
    ANY_DIAGNOSTICS=true
  fi
done < "$results/python"

# Exit with code 1 if any file had content, otherwise exit with code 0
if $ANY_BUILDS_FAILED; then
  redecho "SOME BUILDS FAILED" >&2
fi
if $ANY_DIAGNOSTICS; then
  yellowecho "WARNINGS EMITTED" >&2
fi

if $ANY_BUILDS_FAILED || $ANY_DIAGNOSTICS; then
  exit 1
fi
