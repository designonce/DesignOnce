# golf_spaces

The kernel's points, vectors, rotations and isometries, which every crate takes from here: glam's
`DVec2` and `DVec3` (as `Point2`, `Vector3`, ...) and glamx's rotations and poses (as `Rotation3`,
`Isometry3`, ...). Code generic over the dimension is generic over the vector type, `V: Coords`.
Also the same typed by the coordinate space they are in, in `typed`; curve parameters (`Umm`,
`U01`); and values with their errors (`Error`, `Toleranced`). Spaces exist only in the type system:
the typed values have the layout of the values they wrap.

`golf_spaces` is part of [golf](https://crates.io/crates/golf), a CAD kernel written in Rust. `golf`
re-exports it as `golf::spaces`: depend on `golf`, and start with `golf::modelling_api`. API
documentation: [docs.rs/golf](https://docs.rs/golf) and
[docs.rs/golf_spaces](https://docs.rs/golf_spaces).

[CONTRACT.md](CONTRACT.md) lists what the crate promises; the tests in `tests/` check it.
