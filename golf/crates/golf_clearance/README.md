# golf_clearance

Distances and contacts between two parts, or some of their faces, placed in one frame: found on
their meshes, then measured on the faces themselves. Results name faces by their keys in their own
parts.

`golf_clearance` is part of [golf](https://crates.io/crates/golf), a CAD kernel written in Rust.
`golf` re-exports it as `golf::clearance`: depend on `golf`, and start with `golf::modelling_api`.
API documentation: [docs.rs/golf](https://docs.rs/golf) and
[docs.rs/golf_clearance](https://docs.rs/golf_clearance).

[CONTRACT.md](CONTRACT.md) lists what the crate promises; the tests in `tests/` check it.
