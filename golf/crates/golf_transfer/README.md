# golf_transfer

Writes and reads transfer files: golf parts and assemblies with their exact geometry, the ids
scripts use, and a mesh of each face, so that a viewer can draw a model without the kernel and
rebuild it exactly when it needs to.

`golf_transfer` is part of [golf](https://crates.io/crates/golf), a CAD kernel written in Rust.
`golf` re-exports it as `golf::transfer`: depend on `golf`, and start with `golf::modelling_api`.
API documentation: [docs.rs/golf](https://docs.rs/golf) and
[docs.rs/golf_transfer](https://docs.rs/golf_transfer).

[CONTRACT.md](CONTRACT.md) lists what the crate promises; the tests in `tests/` check it.
