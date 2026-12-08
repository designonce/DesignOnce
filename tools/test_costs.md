<!-- Copyright (C) 2026 Admix Pty. Ltd. -->

<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->

# Test and build costs

`ci_tests.py` writes cost reports alongside `buck.log` and `events.json.gz` in `CI_TEST_LOG_DIR`
(default `ci-test-logs`). CI uploads that directory. The console shows the five slowest tests, the
largest build costs, and the Rust targets compiled in the most configurations.

To inspect an existing JSON event log without running tests again:

```sh
python3 tools/test_costs.py ci-test-logs/events.json.gz --output-dir test-costs
```

For a Buck binary event log, first convert it with `buck2 log show PATH > events.jsonl`. In the
public checkout the script is `tools/test_costs.py`.

| Artifact                   | Contents                                                                              |
| -------------------------- | ------------------------------------------------------------------------------------- |
| `test-costs.csv`           | Each reported test result, status, configuration and duration                         |
| `build-costs.csv`          | Each command action, execution time, queue time, input materialization and cache hits |
| `build-configurations.csv` | Totals per target and configuration, with constraints when Buck recorded them         |
| `costs-summary.txt`        | The console summary, including whether the test results stream ended                  |

Execution times exclude remote cache hits: their metadata can describe a previous build. Retries and
separate compilation outputs count as work. Blank durations mean Buck supplied no measurement;
aggregates sum only supplied measurements. An unknown configuration's constraints are `null`; a
daemon can reuse a configuration without emitting its definition in this log.

Actions overlap, so their durations cannot be added to predict elapsed time or potential savings.
Queue time is separate from execution. These reports describe work observed in one invocation:
targets already built by the daemon may have no actions, and warm and cold runs are not comparable.

For platform tests, use `rust_test_binary` as the input to the wasm or combined native/wasm runner.
Only the wrapper registers a test. It requires `RunInfo`, so a standalone `rust_test` cannot
accidentally register the same input for native discovery as well.
