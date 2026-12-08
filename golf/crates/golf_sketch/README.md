# golf_sketch

2D sketches before any part exists: curves on a plane or a surface, joined into wires and regions,
and lines and circles constrained to touch curves and pass through points.

`golf_sketch` is part of [golf](https://crates.io/crates/golf), a CAD kernel written in Rust. `golf`
re-exports it as `golf::sketch`: depend on `golf`, and start with `golf::modelling_api`. API
documentation: [docs.rs/golf](https://docs.rs/golf) and
[docs.rs/golf_sketch](https://docs.rs/golf_sketch).

[CONTRACT.md](CONTRACT.md) lists what the crate promises; the tests in `tests/` check it.
