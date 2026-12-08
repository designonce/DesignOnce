# golf_surfacing

Surfaces through curves: lofts through sections, the places along a path a swept profile is carried
to, and the geometry of blends between planes.

`golf_surfacing` is part of [golf](https://crates.io/crates/golf), a CAD kernel written in Rust.
`golf` re-exports it as `golf::surfacing`: depend on `golf`, and start with `golf::modelling_api`.
API documentation: [docs.rs/golf](https://docs.rs/golf) and
[docs.rs/golf_surfacing](https://docs.rs/golf_surfacing).

[CONTRACT.md](CONTRACT.md) lists what the crate promises; the tests in `tests/` check it.
