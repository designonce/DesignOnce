---
name: golf-live
description: Running golf-live's command line on this checkout's source through tools/golf-live, which rebuilds it first, to try golf scripts and test changes to the kernel, golf_py or golf_live end to end. Load before running golf-live or checking a change through it.
---

# golf-live

How to run `golf-live` on the source in this checkout. What it does, and the contract it keeps, are
in [`golf_live/README.md`](../../../golf_live/README.md).

______________________________________________________________________

## Maintaining Golf CLI skills

- When changing the project workflow, update the agent-facing Golf CLI skills in the same change.
  Check every supported environment, including plugin entry skills.
- When introducing or changing project scaffolding, make every Golf CLI skill direct agents to run
  `golf init` when starting a project, including projects with a standalone Python file. Keep
  `golf setup` instructions focused on checking session capabilities.

## Running it

`tools/golf-live` builds `oss//golf_live:dist` in release mode, puts its `python/` on `PYTHONPATH`
and runs its `golf-live` with the given arguments. Each call builds first, so a change to the kernel,
`golf_py`, the worker or `golf_live` is in the next call. A call with nothing to build adds well
under a second.

Use a scratch project on disk. Before source-mode init, build the matching development wheel with
`buck2 build oss//golf_live/tests:pypi-wheels --show-full-output` from the checkout.
Set `GOLF_DEV_WHEEL` to the absolute path of the host wheel in that output.
Set `GOLF_DEV_WHEEL_SHA256` to its SHA-256.

```sh
golf=/abs/path/to/checkout/tools/golf-live
mkdir -p ~/.cache/golf-try/stand
cd ~/.cache/golf-try/stand
"$golf" init
"$golf" build
"$golf" analyse stand.visibility:analyse
"$golf" inspect base --summary
"$golf" render --view iso
```

- Run the worktree's own wrapper. Its native CLI checks the source worker build and protocol.
- Use `golf init model.step` for a supplied STEP file. Use `--directory` to select a destination.
- Read the CLI JSON on stdout. Diagnostics go to stderr. `golf context` lists built models and reports.
- Build outputs go under `build/`. Edit Python under `src/` and the homepage under `pages/`.
- Run `golf pick <original.png> --at X,Y` after closing the browser. Use native pixels from the
  top left. Check the preview and pass the complete hit selection to `inspect --id` or
  `render --highlight`. Check an exact snapshot and a stale image after rebuilding.
- Inspect, render, export and analyse open a saved build. Use `--model <directory>` for a variant.
- Use `golf live open` for the stage, the only live page.
- Edit plugin guidance under `golf_live/plugins/design-once/skills/` and page components under
  `golf_live/crates/golf_guidance/templates/`.

## Tests

`golf-live` runs are a check by hand, not a test. After changing `golf_live`, run the targets for the
parts you changed from the Tests table in [`golf_live/README.md`](../../../golf_live/README.md).
