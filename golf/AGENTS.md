# golf

Hard rules and the build are in [`../AGENTS.md`](../AGENTS.md). Load `/rust-style` before writing
Rust here, and `/rust-code-review` before finishing a change.

## Checks

Run from `golf/`. Use the wide checks below only when the task requests them; for ordinary changes
follow the validation scope in `../AGENTS.md`.

| What                                 | Command                                                                                                                               |
| ------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------- |
| All golf/bindings tests (on request) | `buck2 test oss//golf/... oss//bindings/...`                                                                                          |
| Warnings and clippy                  | `buck2 run check -- 'oss//golf/... + oss//bindings/...' --clippy`                                                                     |
| The comparisons with OCCT            | `comparisons/setup.sh` once; `comparisons/build_golf_py.sh`; `comparisons/run.sh comparisons/compare.py`                              |
| The Python API                       | `comparisons/run.sh comparisons/python_api.py`                                                                                        |
| Corpus sweep (on request)            | `buck2 run -m release oss//golf/crates/golf_kernel_tests:example-sweep -- --out crates/golf_kernel_tests/corpus.tsv`                  |
| Mesh Boolean sweep (on request)      | `buck2 run -m release oss//golf/crates/golf_kernel_tests:example-facet_booleans -- --out crates/golf_kernel_tests/facet_booleans.tsv` |
| A benchmark                          | `comparisons/run.sh comparisons/performance.py`                                                                                       |
| Where time goes                      | `comparisons/profile/sweep.sh OUT.data FILE...`, then `perf report -i OUT.data`; see `comparisons/profile/README.md`                  |

- `compare.py` exits with 1 when a fixture differs from OCCT, apart from those in its `KNOWN` list,
  and when a `KNOWN` fixture matches.
- The sweeps' results files and `comparison.json` are committed with only counts, failures and
  errors, so they change only when a result does. Any change in them is explained in the PR. To
  compare timings and measurements between branches, run the sweeps with `--full --out PATH` and
  `compare.py` with `--full PATH`, with PATH outside the repo.

## Rules

- Geometry organization and naming follow
  [Where code goes](crates/golf_core/src/geometry/README.md#where-code-goes).

- Each crate or `golf_core` module that `golf` re-exports has a `CONTRACT.md` beside its README,
  which the crate's `tests/` check. A change to what it promises changes that file in the same
  commit. A published crate's README is its crates.io page: what it is, how to start, an example.

- A faster path, or a value kept to reuse, gives the same answer: its tests compare it with the old
  path or a closed form. CI checks the full suite; comparisons and sweeps are on request.

- A change that does not gain what it was for is not kept.

- Do not integrate (`measure`, `area`, `centre`, `mass_properties`, `geometry::measure`) unless the
  measurement is what is asked for, as in mass properties, the sweep's measurements or a test of
  measuring. It is slow and only near the true value. Use what the records or a closed form give:

  - a shell's kind: `Shell::kind`;
  - which way a shell faces: a ray, as `golf_ops`' check does;
  - a point on a face: `Face::point_inside`;
  - a face in a test: its place in the key order `golf_ops`' contract gives, the operation's record
    of where it came from, or its surface. Keys follow the order records were made in only until one
    is removed: the next record made takes the removed record's slot.

- A bug found on a corpus file gets a small synthetic test in the crate where it is fixed, checked
  to fail without the fix.

- Comments and READMEs say what the code does. They do not cite plans, issue lists, step numbers or
  where code came from.

- `golf_test_data` holds only files that may be published. A crate here never depends on code
  outside this repository.
