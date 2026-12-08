# golf_fuzz

Fuzzing for the readers of files golf takes from users: STEP, Parasolid XT (text and binary) and
SolidWorks parts. It changes copies of the corpus files at random and reads each one. A panic, or a
read that takes longer than the time limit, fails the run. It uses no third-party fuzzing library
and runs on stable Rust, under Buck and Cargo. It is not guided by coverage: it changes the seed
files in ways that matter to these formats (numbers in text replaced with extreme values, integers
in binary data, cut, copied and joined ranges).

## Targets

| Target        | Reads                                                                        |
| ------------- | ---------------------------------------------------------------------------- |
| `step-parse`  | `golf_step::StepData::parse`                                                 |
| `step-read`   | `golf_step_io::read`: STEP into parts                                        |
| `xt-parse`    | `golf_xt::XtFile::parse` and `golf_xt::model::Model::build`, text and binary |
| `xt-read`     | `golf_xt_io::read`: XT into parts                                            |
| `sldprt`      | `golf_xt_extract::extract` and `golf_sw_features::from_extracted`            |
| `sldprt-read` | `golf_xt_io::read`: SolidWorks parts into parts                              |

The seeds are the matching files in `golf_test_data`'s corpus; the XT targets also take the XT
streams inside its SolidWorks files. Targets that build parts use seeds up to 64 KiB by default, as
larger files read slowly.

## Running

Use `-m test`: it is optimized and keeps overflow checks and debug assertions, so they fail the run
too.

```sh
buck2 run -m test oss//golf/crates/golf_fuzz:fuzz -- step-parse --seconds 120 --jobs 8
cargo run --release -p golf_fuzz -- xt-parse --seconds 120
```

Options: `--seconds` (how long), `--jobs` (threads), `--timeout` (seconds one read may take),
`--seed` (the same seed and corpus give the same inputs), `--corpus DIR` (other seed folders),
`--max-seed-bytes`, and `--out DIR` (where failing inputs go; a `golf-fuzz` folder in the system's
temporary folder by default).

At a failure it prints the panic and saves the input as `<job>-panic` or `<job>-hang`, and exits
with 1. Each job also keeps the input it is reading as `<job>-last`, so an input that aborts the
process (such as by running out of memory) is kept too. Read saved inputs again with
`--replay FILE...`. A fix adds a small regression test with the input to the reader's own crate.
