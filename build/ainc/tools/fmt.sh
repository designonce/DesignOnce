#!/usr/bin/env bash

# Copyright (C) 2023 Admix Pty. Ltd.
# SPDX-License-Identifier: MIT OR Apache-2.0

redecho() {
  echo -e "\033[31m$1\033[0m" >&2
}

set -euo pipefail

# --kind project: from inside a cell such as oss/, plain `buck2 root` prints the cell root.
cd "$(buck2 root --kind project)" || exit 1

# Usage: fmt.sh [--check | --unsafe-fixes]
#
# --check reports what needs formatting and changes nothing. --unsafe-fixes also applies ruff's
# unsafe fixes, which can change what the code does.
CHECK=()
BUILDIFIER_CHECK=()
# Python lints. --check reports them; without it, ruff applies its safe fixes.
RUFF_FIX=(--fix)
case "${1:-}" in
  "") ;;
  --check)
    CHECK=(--check)
    BUILDIFIER_CHECK=(-mode check)
    RUFF_FIX=(--no-fix)
    ;;
  --unsafe-fixes) RUFF_FIX=(--fix --unsafe-fixes) ;;
  *)
    redecho "Unknown argument $1. Usage: fmt.sh [--check | --unsafe-fixes]"
    exit 1
    ;;
esac

# The cells with our Rust code and BUCK files, [ainc] ci_cells. A cell that is another name for one
# already listed (oss in the public repo) is left out, so no file is formatted twice.
read -ra CELLS <<<"$(buck2 audit config --json ainc.ci_cells | jq -r '."ainc.ci_cells"')"
mapfile -t PATTERNS < <(buck2 audit cell --json "${CELLS[@]}" | jq -r 'to_entries | unique_by(.value)[] | .key + "//..."')

# The prelude is upstream code. Never format it, so the local patches to it stay small. The same goes
# for the shim cell, copied from buck2.
PRELUDE=$(realpath --relative-to=. "$(buck2 audit cell --json prelude | jq -r .prelude)")
SHIM=$(realpath --relative-to=. "$(buck2 audit cell --json shim | jq -r .shim)")

# Prints the files a fmt.bxl function lists, for every cell in PATTERNS.
list() {
  local out=""
  for pattern in "${PATTERNS[@]}"; do
    # a failed listing must fail the format, not look like "no files"
    out+=$(buck2 bxl "oss//build/ainc/tools/fmt.bxl:$1" -- --target "$pattern")$'\n' || return 1
  done
  sort -u <<<"$out" | sed '/^$/d'
}

STATUS=0

# buck2's target graph can name a package whose files are no longer on disk (a deleted directory,
# or a daemon that has not noticed the deletion). rustfmt and buildifier both exit non-zero on a
# missing file, so drop those paths before formatting.
existing_files() {
  while IFS= read -r f; do
    if [[ -f "$f" ]]; then echo "$f"; fi
  done
}

# run rustfmt on all the crate roots
if ! list list_crate_roots \
     | existing_files \
     | xargs -r rustfmt --edition 2024 "${CHECK[@]}"
then
  redecho "Rust files need formatting; \`buck2 run fmt\` to fix"
  STATUS=1
fi


# format all the Starlark files: BUCK and PACKAGE files, .bzl and .bxl. The reindeer BUCK files are
# generated, so they are left as reindeer writes them.
if ! fd -t f '^(BUCK|PACKAGE)$|\.(bzl|bxl)$' --exclude "$PRELUDE" --exclude "$SHIM" --exclude buck-out --exclude tmp \
     | rg -v 'third_party/rust/BUCK$' \
     | xargs -r buildifier "${BUILDIFIER_CHECK[@]}"
then
  redecho "BUCK and .bzl files need formatting; \`buck2 run fmt\` to fix"
  STATUS=1
fi

# Where possible, use -X instead of -x to run on --batch-size (or all) files at once

BATCH_SIZE=(--batch-size 100)

# Python lints, before formatting, so the code ruff's fixes write gets formatted.
if ! fd -e py --exclude "$PRELUDE" --exclude buck-out --exclude tmp -a "${BATCH_SIZE[@]}" -X ruff check --quiet "${RUFF_FIX[@]}" {}
then
  redecho "Python lint errors; \`buck2 run fmt\` fixes some, the rest need fixing by hand"
  STATUS=1
fi

# Run ruff in this shell, not in a pipeline, so STATUS is set here; then filter its output.
if ! RUFF_OUTPUT=$(fd -e py --exclude "$PRELUDE" --exclude buck-out --exclude tmp -a "${BATCH_SIZE[@]}" -X ruff format {} "${CHECK[@]}" 2>&1)
then
  redecho "Python files need formatting; \`buck2 run fmt\` to fix"
  STATUS=1
fi
rg -v "left unchanged|already formatted" <<<"$RUFF_OUTPUT" || true

if ! TOML_OUTPUT=$(fd -e toml --exclude "$PRELUDE" --exclude buck-out --exclude tmp -a "${BATCH_SIZE[@]}" -X taplo fmt {} "${CHECK[@]}" 2>&1)
then 
  printf '%s\n' "$TOML_OUTPUT" >&2
  redecho "TOML files need formatting; \`buck2 run fmt\` to fix"
  STATUS=1
fi

if ! NIX_OUTPUT=$(fd -e nix --exclude "$PRELUDE" --exclude buck-out --exclude tmp -a "${BATCH_SIZE[@]}" -X alejandra {} "${CHECK[@]}" 2>&1)
then 
  printf '%s\n' "$NIX_OUTPUT" >&2
  redecho "Nix files need formatting; \`buck2 run fmt\` to fix"
  STATUS=1
fi

if ! fd -e md --exclude "$PRELUDE" --exclude buck-out --exclude tmp -a "${BATCH_SIZE[@]}" -X mdformat {} "${CHECK[@]}"
then 
  redecho "Markdown files need formatting; \`buck2 run fmt\` to fix"
  STATUS=1
fi

# TypeScript and JavaScript, formatted and linted by Biome in each folder with a biome.json
# (oss/cinema_js). Biome is in the dev shell; an older shell without it is told to reload.
if command -v biome > /dev/null
then
  BIOME_WRITE=(--write)
  [[ ${#CHECK[@]} -gt 0 ]] && BIOME_WRITE=()
  while read -r dir
  do
    if ! (cd "$dir" && biome check --error-on-warnings "${BIOME_WRITE[@]}" .)
    then
      redecho "$dir needs formatting or has lint errors or warnings; \`buck2 run fmt\` to fix what can be fixed"
      STATUS=1
    fi
  done < <(fd -g biome.json --exclude "$PRELUDE" --exclude buck-out --exclude tmp --exclude experiments -x dirname)
else
  redecho "biome is not on PATH; reload the dev shell to format TypeScript"
  STATUS=1
fi

exit $STATUS
