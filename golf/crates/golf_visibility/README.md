# golf_visibility

Which regions of a part's faces can be seen from a direction, found on a mesh of the part. The part
is meshed once, and each direction projects the mesh's triangles onto the plane square to it: where
two overlap, the one in front hides the other.

`golf_visibility` is part of [golf](https://crates.io/crates/golf), a CAD kernel written in Rust.
`golf` re-exports it as `golf::visibility`: depend on `golf`, and start with `golf::modelling_api`.
API documentation: [docs.rs/golf](https://docs.rs/golf) and
[docs.rs/golf_visibility](https://docs.rs/golf_visibility).

[CONTRACT.md](CONTRACT.md) lists what the crate promises; the tests in `tests/` check it.
