# Plugin trigger comparison

This is a **first-decision** test, not a test of modelling quality. Each request starts a new
`claude -p` session in an isolated project folder (empty except for fixtures on supplied-file
cases). The runner reads partial `stream-json` events (as in skill-creator's `scripts/run_eval.py`)
and kills the session at its first Skill/Bash call, or at the end of the first assistant turn. By
default, it never waits for tool execution. With `--follow-to-golf`, it allows non-golf calls (which
may execute) and counts them until the first golf-related call, before that call executes; this is a
tool-count proxy, **not** a measured first frame. A first Bash call such as `ls -la` is **not**
counted as golf use, even if the agent might have used golf later. The default `--max-turns 1` cap
(`4` when following calls) and per-request timeout provide additional limits. Do not use the runner
with a Claude version that does not emit partial tool events: it reports late tool events as
invalid.

## Run

From the repository root, copy both plugins into a disk-backed scratch directory. `main` is the
plugin from the unchanged main checkout and `final` is the current workspace plugin. Never modify
the main checkout:

```sh
S="$HOME/.cache/golf-scratch/golf-triggers"
mkdir -p "$S"
cp -a <main checkout>/golf_live/plugins/design-once "$S/main"
cp -a golf_live/plugins/design-once "$S/final"
python3 -m py_compile golf_live/crates/golf_guidance/evals/plugin_triggers.py
python3 golf_live/crates/golf_guidance/evals/plugin_triggers.py \
  --main-plugin "$S/main" --final-plugin "$S/final" --runs 2
```

The runner supplies `--model claude-sonnet-5-5`, `--setting-sources ''`, `--strict-mcp-config`,
`--tools Skill,Bash`, and `--permission-mode dontAsk`. `--ids bracket step-file-open` runs a smaller
subset. For each supplied-file case, the runner creates small point-only STEP fixtures in its
isolated project folder; they test discovery, not import quality. Results are written to
`$S/results.json`; `$S/progress.jsonl` is append-only across invocations and is not the scored
result. Use only throwaway folders beneath `$S`, never `/tmp`. All plugin folders must be distinct
snapshots in `$S`; do not run against a plugin another agent is editing.

## Interpreting results

Compare the first CAD action and near-miss false positives for `main` and `final`. A deliberate
release-channel override can load `design-once` correctly and does not count as a golf false
positive. The first-decision metric does not demonstrate that golf runs successfully or that a model
reaches a renderer. With `--follow-to-golf`, tool count is only a proxy, not elapsed time.
