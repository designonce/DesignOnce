# golf_features

What a part's faces and edges are, found from their shapes and how they meet: hints about single
edges and faces, groups of faces and edges, and what a machine would cut or a mould would form,
found with what can be seen from the directions the part is approached from, and which faces and
edges lie on the part's convex hull; how a part is folded from sheet; and what is found between the
placed parts of an assembly. Results name faces and edges by their keys in the part they were found
in.

`golf_features` is part of [golf](https://crates.io/crates/golf), a CAD kernel written in Rust.
`golf` re-exports it as `golf::features`: depend on `golf`, and start with `golf::modelling_api`.
API documentation: [docs.rs/golf](https://docs.rs/golf) and
[docs.rs/golf_features](https://docs.rs/golf_features).

[CONTRACT.md](CONTRACT.md) lists what the crate promises; the tests in `tests/` check it.
