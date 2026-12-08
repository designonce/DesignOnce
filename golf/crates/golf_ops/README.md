# golf_ops

Modelling operations on `golf_core::part` parts, with their `OperationRecord`s, and geometric
comparisons.

`golf_ops` is part of [golf](https://crates.io/crates/golf), a CAD kernel written in Rust. `golf`
re-exports it as `golf::ops`: depend on `golf`, and start with `golf::modelling_api`. API
documentation: [docs.rs/golf](https://docs.rs/golf) and
[docs.rs/golf_ops](https://docs.rs/golf_ops).

[CONTRACT.md](CONTRACT.md) lists what the crate promises; the tests in `tests/` check it.
