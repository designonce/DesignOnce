# golf_internal

Re-exports each of the kernel's crates as a module, such as `golf_ops` as `ops`, and each module of
`golf_core` under its own name, such as `golf_core::part` as `part`.

`golf_internal` is part of [golf](https://crates.io/crates/golf), a CAD kernel written in Rust,
which re-exports all of it. Depend on `golf`, not on this crate. API documentation:
[docs.rs/golf](https://docs.rs/golf).
