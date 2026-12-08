---
name: performance
description: Measuring and improving speed and memory use with hyperfine, perf and heaptrack on Buck release builds, including the golf corpus sweep. Load before timing, profiling or optimising code, or before adding timing or tracing code.
---

# performance

How to measure where time and memory go, and whether a change made things faster. The dev shell
provides `hyperfine`, `perf` and `heaptrack` (`nix/shell.nix`).

______________________________________________________________________

## Rules

- Measure with a profiler, not with code. Do not add `tracing` spans, `Instant::now()` logging or
  counters to find where time goes. If sampling cannot answer the question (for example, the order
  of operations across threads), ask before adding instrumentation.
- Measure release builds only: `buck2 build -m release`. Debug builds do not optimise our crates, so
  their profiles mislead. Release mode builds every crate with frame pointers and our crates with
  line tables (`build/ainc/config.bzl`).
- Copy a binary out of `buck-out` before measuring it. The next build replaces it in place, which
  breaks `perf report` and loses the "before" side of a comparison.
- Record numbers before the change and after it, on the same inputs, with the same command. For
  golf, [`golf/AGENTS.md`](../../../golf/AGENTS.md) says which changes are kept.

| Question                                 | Tool                                             |
| ---------------------------------------- | ------------------------------------------------ |
| Is build B faster than build A?          | `hyperfine`                                      |
| Which functions take the time?           | `perf record` then `perf report`                 |
| Why is a function slow (cache, branches) | `perf stat`, `perf annotate`                     |
| How much memory, which allocations?      | `heaptrack --record-only` then `heaptrack_print` |
| Which stage of the golf workflow?        | the sweep's results file, which times each stage |

## Iterating on a change

- Measure the old code on the inputs that matter before writing a replacement. If a benchmark of the
  new approach costs several times the old, narrow where it is used or stop; do not tune it for
  hours.
- Benchmark in the smallest binary that calls the code: an `#[ignore]`d test or an example in the
  crate that owns it. A consumer crate's test binary (`golf_modelling_api:test-part`, about 75 MB)
  takes minutes to link. Run consumer tests once, to confirm the result, not inside the loop.
- When a consumer test is slow, capture once what it asks of the code under test (the faces, curves
  and arguments) as a fixture in a scratch folder outside the repo, and benchmark that in the owning
  crate.
- Build and copy the "before" binary once; rebuild only the "after" side on each change.
- While other builds share the machine, compare `perf stat -e instructions:u`, not wall time, and
  alternate before and after runs.
- When a corpus sweep is wanted ([`AGENTS.md`](../../../AGENTS.md) runs them only on request), it
  takes about ten seconds in release: a final check of the whole workflow, not the inner loop.
- Wait for a background run by the PID `$!` gives when it starts: `wait PID` from the shell that
  started it, `tail --pid=PID -f /dev/null` from any other. Never find the PID with
  `pgrep -f PATTERN`: it also matches the shell running the search, whose command line contains
  `PATTERN`, so the wait never ends.

## Builds and binaries

```bash
bin=$(buck2 build -m release TARGET --show-full-output | awk '{print $2}')
cp "$bin" /tmp/before
```

- Time and profile the binary directly, not through `buck2 run`, which first checks the build.
- `command_alias` targets such as `golf_kernel_tests:example-sweep` set environment variables. Build
  the `-bin` target they wrap and set the variables yourself (`GOLF_TEST_DATA_DIR`).
- `golf/comparisons/run.sh` and the dev shell's `python3` are wrappers that start the real
  interpreter. `perf` follows the process they start; `heaptrack` does not.

## Timing: hyperfine

```bash
hyperfine -N -w 1 -r 10 '/tmp/before ARGS' '/tmp/after ARGS'
```

- Report the mean and σ of both. A difference smaller than about 2σ is not a result: run more, or
  compare instruction counts with `perf stat`.
- `--export-markdown FILE` gives a table for a PR.
- The golf sweeps write each stage's time to their results file
  (`golf/crates/golf_kernel_tests/corpus.tsv`); a diff of the `_s` columns shows which stage
  changed.

## CPU: perf

`perf` works without root: at `kernel.perf_event_paranoid` 2 it records user space only, which is
all our code. The golf corpus sweep has a script; see
[`golf/comparisons/profile/README.md`](../../../golf/comparisons/profile/README.md).

```bash
perf record --call-graph fp -o /tmp/run.data -- /tmp/after ARGS
# by time in the function itself
perf report -i /tmp/run.data --stdio --no-children --no-inline -g none -F overhead,sym --percent-limit 1
# only stacks through FUNCTION, as shares of those stacks
perf report -i /tmp/run.data --stdio --no-children --no-inline -g none -F overhead,sym \
  --parent=FUNCTION -x --percentage relative --percent-limit 1
# who calls the hot functions: drop `-g none`
# the instructions of one function
perf annotate -i /tmp/run.data --stdio -s 'FULL::NAME' | head -80
# counters: instruction counts change less between runs than time does
perf stat -e instructions:u,cycles:u,cache-misses:u,branch-misses:u -- /tmp/after ARGS
```

- Where `perf record` cannot open its default event, record user time with
  `-e task-clock:u --user-callchains -g`, and add `-m 16` when it reports the mlock limit.
- `--call-graph fp` is enough for our crates and third-party crates. Use `--call-graph dwarf` when
  stacks pass through code without frame pointers: libpython, and functions of the prebuilt Rust
  standard library that were not inlined. Its files are much larger.
- With rayon, the shares including callees are mostly rayon frames. Read the list by time in itself
  first, then use `--parent` on a stage.
- Rust names with generic arguments run to hundreds of characters; pipe through `cut -c1-160`.
- `--no-inline` keeps `perf report` fast. Inlined callees count as their caller's own time.
- For a person to browse: `perf script -i /tmp/run.data > run.perf` and open it in the Firefox
  Profiler (profiler.firefox.com).

## Memory: heaptrack

```bash
heaptrack --record-only -o /tmp/run /tmp/after ARGS   # writes /tmp/run.zst
heaptrack_print -f /tmp/run.zst -n 10
```

- Always pass `--record-only`: without it `heaptrack` opens its GUI when the program ends.
- `heaptrack` records only the process it starts. Give it the real binary, never a wrapper script or
  `run.sh`: through a wrapper it reports 0 allocations.
- `heaptrack_print` lists peak memory, the most allocation calls and the most temporary allocations,
  each with its stack. The totals are at the end.
