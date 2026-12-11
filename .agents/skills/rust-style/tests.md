# Rust tests

What to test, how to assert it, and the test review before a PR. Code snippets are illustrative, not
references to existing fixtures or functions.

- [Running tests](#running-tests)
- [The rule behind every permanent test](#the-rule-behind-every-permanent-test)
- [Tiers](#tiers)
- [Writing a test](#writing-a-test)
- [Development tests](#development-tests)
- [Test review before a PR](#test-review-before-a-pr)

______________________________________________________________________

## Running tests

```bash
buck2 test <cell>//path/to/crate:                                   # every test of the crate
buck2 test <cell>//path/to/crate:crate-unittest                     # unit tests in src/
buck2 test <cell>//path/to/crate:test-contract                      # tests/contract.rs
buck2 test <cell>//path/to/crate:crate-unittest -- --test-arg=name  # one test by name
buck2 run -m release <cell>//path/to/crate:example-sweep -- ARGS    # examples/sweep.rs
```

- Replace `<cell>` with the target's Buck cell, such as `oss`.
- A `tests/<file>.rs` needs an entry in the BUCK rule's `tests` list. The naming rules are in
  `build/ainc/build_defs/rust_library.bzl`.
- A crate that only `tests/` or `examples/` use goes in `bin_deps`, not `test_deps`: the `-unittest`
  target warns on every `test_deps` entry the unit tests do not use. A crate only some tests use
  goes in `test_deps_per_test`, by test name, so the other tests do not link it; a file one test
  includes from another's folder goes in `test_data_per_test`.
- A test that reads `golf_test_data` is its own `rust_test` target with
  `run_env = {"GOLF_TEST_DATA_DIR": "$(location oss//golf/crates/golf_test_data:data)"}`, as
  `rust_library` passes no run environment. An example is a `rust_binary` named `example-<file>-bin`
  with a `command_alias` named `example-<file>` that sets the same variable in `env`.
- `#[ignore]`'d tests are skipped. If the user names one, warn and offer to remove `#[ignore]`.

______________________________________________________________________

## The rule behind every permanent test

A permanent test names the realistic change that would make it fail, and that change is one we want
to hear about. If none can be named, the test does not stay.

______________________________________________________________________

## Tiers

| Tier              | Where                               | For                                                                                         | Not for                                                                                            |
| ----------------- | ----------------------------------- | ------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------- |
| Unit              | `#[cfg(test)]` beside the code      | Known edge cases, regressions likely to return, calculations with exact closed-form answers | Getters, forwarding, derived traits, anything the type system guarantees, a dependency's behaviour |
| Crate contract    | `crate/tests/*.rs`, public API only | The `CONTRACT.md` of the crate or `golf_core` module, through small sources                 | Implementation details the contract does not promise; bugs, failures, or current limitations       |
| Kernel end to end | `golf_kernel_tests`, Python scripts | Whole workflows: import, validate, mesh, export, import again on `golf_test_data`           | What one crate's contract tests already cover                                                      |
| Corpus sweep      | an `examples/` program, opt-in      | Every corpus file, written to a committed results file, so a change shows as a diff         | Assertions: timings go in the file, never in a test                                                |

- Edge cases worth a unit test in geometry: poles and apexes, seams, wrapping across a period,
  degenerate shapes, tolerance boundaries, empty input.
- Each kernel crate and each `golf_core` module has a `CONTRACT.md` beside its README. Name it at
  the top of each `tests/*.rs` file, and test that contract, not the code behind it.
- A bug found on a corpus file gets a test in the crate where it was fixed, on a small synthetic
  input, checked to fail without the fix. The corpus file is not the test.

______________________________________________________________________

## Writing a test

### Test this crate's behaviour only

If the types or methods under test come from a dependency, the test belongs in that dependency.

### Never assert what the compiler guarantees

`Default::default()` returning a value, enum variants existing, derived traits working. Merely
constructing a value is not a behavioural test.

### Assert something meaningful

A test that calls functions and prints results tests nothing. If the behaviour does not matter
enough to assert, the test should not exist.

### Contracts promise good behaviour, not bugs or limitations

Bad behaviour does not belong in a crate's contract and does not need to be maintained. Never write
a contract test asserting that a valid operation fails, falls back, or returns a weaker guarantee
(such as asserting an error is estimated rather than proven). If an existing contract test asserts a
bug or limitation that your change fixes, update the contract and the test to assert the improved
behaviour — never weaken or contort the fix to match old bad behaviour.

### Results with one correct value are asserted exactly

Never a range, bound or inequality on such a result: no `assert!(x <= 1)`, `assert!(n >= 2)`,
`x.len() < k`, `(0..=1).contains(&n)`. A range passes for a family of wrong answers and hides
non-determinism. This is absolute for counts of bodies, faces, edges and triangles, windings and
intersection results.

```rust
// WRONG — passes for 0 or 1 and hides a non-deterministic bug
assert!(results.len() <= 1, "Result count is 0 or 1");

// CORRECT
assert_eq!(results.len(), EXPECTED_COUNT);
```

- A result that is not yet deterministic, because of a known deferred bug, keeps its exact
  `assert_eq!` and is either left failing or `#[ignore]`d with a reason naming the bug.
- Determinism is tested by exact equality of two runs: `assert_eq!(run_a, run_b)`.
- Inequalities are allowed on inputs and setup (`assert!(input.len() >= 2)` guarding a fixture),
  never on the outcome under test.

### A contract that is a bound is asserted as that bound

Where a crate's documented contract is itself a bound, assert the bound: mesh deviation within the
chord tolerance, a fit within its tolerance, a stored tolerance covering a measured gap. Also assert
the exact value where a change to it should be reviewed.

```rust
// CORRECT — the contract is "within the tolerance"
assert!(mesh.max_deviation() <= TOLERANCE.chord);
```

### A float compared with a closed form is within a named rounding bound

A computed float compared with its closed form (a volume, an area, a centre) is asserted within a
named constant that says what it allows for, such as `CENTRE_ROUNDING` or `INTEGRATED_VOLUME`, never
a bare `1e-9`. The bound is the rounding of the computation, not a guess at how wrong it may be. A
value with no closed form is asserted exactly.

```rust
/// How far a face's centre, integrated over its domain, may be from its closed form by rounding.
const CENTRE_ROUNDING: f64 = 1e-12;

assert!((centre - expected).norm() <= CENTRE_ROUNDING, "{centre:?}");
```

### Simple values inline, others as named consts

- A simple expected value, such as a small count or an obvious literal, may be written inline:
  `assert_eq!(products.len(), 3)`.
- A value that is not obvious from the test, such as a computed coordinate, an area or a tolerance,
  or one shared by several tests, is a named const: at module scope if shared, at the top of the
  test body if not. Name it in the message: `"Expected {EXPECTED_AREA} mm² for the cap"`.

```rust
// WRONG — a computed value with no name says nothing when it fails
assert_eq!(cap.area(), 84.06598114302083);

// CORRECT
const EXPECTED_AREA: f64 = 84.06598114302083;
assert_eq!(cap.area(), EXPECTED_AREA, "Expected {EXPECTED_AREA} mm² for the cap");
```

### A faster or cached path gives the same answer

A change that makes something faster, or keeps a value to reuse, is tested by comparing the new path
with the old one, or with a closed form. CI checks the full suite; comparisons and sweeps run only
when requested. A change in a results file beyond its time columns is explained in the PR.

### Tests never wait for real time

Applies to every test: Rust, and the Python and shell tests of `golf_live` and the bindings. A real
wait makes the suite slow, and CI load stretches it until it flakes: one `time.sleep(90)` was a
third of `test-live-call`.

- A timing rule is a function of the time: it takes `now` (or the elapsed time), and its unit test
  passes values on each side of the limit.
- An end-to-end test checks only that the program acts on the rule, with what the test controls:

| Instead of                                          | Use                                                                                      |
| --------------------------------------------------- | ---------------------------------------------------------------------------------------- |
| sleeping until a slow step is under way             | a gate file the step waits on, released by the test                                      |
| outlasting a product limit (idle, silence, timeout) | a test-only override of the limit, set short, plus the rule's unit test                  |
| sleeping, then checking a state                     | polling for the state, with a deadline only a broken change reaches                      |
| sleeping to show something does not happen          | waiting for the loop that would act to run past that point (a pass count), then checking |

- A deadline on waiting for an event is fine: it costs nothing when the code works.
- A test-only override reads a `*_TEST_*` environment variable and is not documented for users.

______________________________________________________________________

## Development tests

- Write as many tests as are useful while developing. Name each `dev_*`.
- When the work is done, delete or promote each one:
  - **Promote** it if it passes the rule above: rename it after the behaviour, hold it to every rule
    on this page, and check no other test already covers it.
  - **Delete** it if it only helped while debugging, mirrors the implementation step by step, or
    repeats another test.
- `rg -n 'fn dev_' --type rust` must find nothing before a PR.

______________________________________________________________________

## Test review before a PR

Review the tests in the diff (`git diff <base>...HEAD`) and report each finding with `file:line`:

| Look for          | Examples                                                                                                                                                                               |
| ----------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Gaps              | Behaviour the diff changed with no test; an edge case from [Tiers](#tiers) nobody covered; a line of a `CONTRACT.md` with no test                                                      |
| Pointless tests   | Guaranteed by types; duplicates another test; tests a dependency; asserts implementation details rather than behaviour; asserts nothing                                                |
| Wrong assertions  | A range on a result with one correct value; a bare float bound with no name; an inline value that is not obvious from the test; asserting a bug, failure, or limitation on valid input |
| Development tests | Any `dev_*` still present                                                                                                                                                              |
| Wrong tier        | A unit test that needs the whole kernel; an end-to-end test that one crate's contract test would cover                                                                                 |
| Real waits        | a sleep to let something happen; a test that outlasts a product timer, timeout or idle limit; a fixed wait where a gate or a poll would do                                             |

Fix what can be fixed, and list the rest for the author with the change each test should get.
