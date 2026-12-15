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

## Manual first-frame order evaluation

`first_frame_order.py` measures **order**, not whether the 3D stage drew a frame. It runs remote
Claude Code with `CLAUDE_CODE_REMOTE=true` and the Claude artifacts MCP server. It copies the real
`FeatDiff-Base.step` and `FeatDiff-Mod.step` files into separate disk-backed projects as
`rev_a.step` and `rev_b.step`, and asks exactly “Show me the diff between these models”. It requires
successful builds of both models, a successful `golf page prepare`, artifact publication, page data
delivery, `golf page record`, and a read of `golf_context/runtime` before comparison, analysis or
features. A read may report no document: no browser opens the artifact in this evaluation. Missing
steps fail; a time limit or the $2 cost cap makes a run invalid. Multiple golf actions inside one
Bash call are ambiguous, except an early comparison still fails. Boolean operations inside scripts
are not scored.

The harness runs `golf setup --harness claude-remote` **before** each session; a real first session
may have to answer setup questions. The pilot checks whether artifact publish and database tools are
available in headless Claude; if not, it stops as invalid. Give it a copy of the plugin and your own
artifacts MCP configuration. It uses your Claude login, spends money, and publishes one private
artifact per session. Run it by hand only, never in CI; it does not delete artifacts. Copy the links
from `runs.jsonl` and delete the artifacts yourself. The default is five sessions per plugin
version, so run five before and five after a guidance change and compare pass counts (ten sessions
at up to $2 each). Keep plugin snapshots separate and run once per snapshot:

```sh
python3 golf_live/crates/golf_guidance/evals/first_frame_order.py \
  --plugin "$HOME/.cache/golf-scratch/before/design-once" \
  --mcp-config "$HOME/.config/claude/artifacts-mcp.json"
# Repeat with --plugin pointing to the after snapshot; never reuse an active plugin folder.
```

Results, complete stream-json transcripts, setup output and artifact links remain under
`~/.cache/golf-scratch/first-frame-order/`. Only the deterministic saved-transcript scorer runs in
CI: `buck2 test oss//golf_live/crates/golf_guidance/evals:test-first-frame-score`. Its three
fixtures cover a pass, the incident's build → compare/analyse/features → publish failure, and an
invalid cost-cap stop. No live Claude request is made by this test.

## Interpreting results

Compare the first CAD action and near-miss false positives for `main` and `final`. A deliberate
release-channel override can load `design-once` correctly and does not count as a golf false
positive. The first-decision metric does not demonstrate that golf runs successfully or that a model
reaches a renderer. With `--follow-to-golf`, tool count is only a proxy, not elapsed time.
