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

# Run the bxl first, so a failure to run it is not mistaken for "no diagnostics".
if ! FILES=$(buck2 bxl oss//build/ainc/tools/warn.bxl:warn -- --target "$TARGET_SET" "${BXL_ARGS[@]}"); then
  redecho "buck2 bxl oss//build/ainc/tools/warn.bxl:warn failed" >&2
  exit 1
fi

# Clippy checks one configuration per crate. Compiler diagnostics also cover the configurations
# selected by wrappers such as wasm_bindgen and the Windows cross-builds.
if $USE_CLIPPY; then
  if ! CLIPPY_FILES=$(buck2 bxl oss//build/ainc/tools/warn.bxl:warn -- --target "$TARGET_SET" "${BXL_ARGS[@]}" --use-clippy=true); then
    redecho "buck2 bxl oss//build/ainc/tools/warn.bxl:warn failed" >&2
    exit 1
  fi
  FILES+=$'\n'"$CLIPPY_FILES"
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

# rustdoc: the [doc] sub-target of every Rust library and binary, but test binaries (built with
# --test), for which rustdoc runs doctests and writes no docs. The toolchain gives rustdoc
# -Dwarnings, so a warning fails the build and buck2 prints it; a cached build had no warnings.
# The query also lists targets that need what this machine lacks, such as Apple's SDK; they are
# skipped, as `//...` skips them.
if ! DOCUMENTED=$(buck2 uquery "kind('^(rust_library|rust_binary)\$', $TARGET_SET) - attrfilter(rustc_flags, '--test', $TARGET_SET)"); then
  redecho "buck2 uquery for Rust targets to document failed" >&2
  ANY_BUILDS_FAILED=true
elif [[ -n "$DOCUMENTED" ]]; then
  mapfile -t DOCS < <(sed 's/$/[doc]/' <<<"$DOCUMENTED")
  if ! buck2 build --keep-going --skip-incompatible-targets "${DOCS[@]}" >&2; then
    yellowecho "rustdoc warnings or errors above" >&2
    ANY_BUILDS_FAILED=true
  fi
fi

# Python type checks: the [typecheck] sub-target of every Python target with `typing = True`. Its
# build succeeds even when there are type errors; the errors are in the JSON it writes.
if ! TYPED=$(buck2 uquery "attrfilter(typing, True, $TARGET_SET)"); then
  redecho "buck2 uquery for typed Python targets failed" >&2
  ANY_BUILDS_FAILED=true
elif [[ -n "$TYPED" ]]; then
  mapfile -t TYPECHECKS < <(sed 's/$/[typecheck]/' <<<"$TYPED")
  if ! RESULTS=$(buck2 build "${TYPECHECKS[@]}" --show-full-output); then
    ANY_BUILDS_FAILED=true
  fi
  while read -r target path; do
    [[ -n "$path" ]] || continue
    if [[ $(jq '.errors | length' "$path") != 0 ]]; then
      yellowecho "Type errors: $target" >&2
      jq -r '.errors[] | tostring' "$path"
      ANY_DIAGNOSTICS=true
    fi
  done <<< "$RESULTS"
fi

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
