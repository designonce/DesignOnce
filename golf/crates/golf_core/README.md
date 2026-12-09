# golf_core

The kernel's core: NURBS, curves and surfaces, the boundary representation store, intersections and
meshes. They are one crate so that each module can use the others' types directly.

`golf_core` is part of [golf](https://crates.io/crates/golf), a CAD kernel written in Rust, which
re-exports each module of this crate under the same name, such as `golf::part`. Depend on `golf`,
and start with `golf::modelling_api`. API documentation: [docs.rs/golf](https://docs.rs/golf) and
[docs.rs/golf_core](https://docs.rs/golf_core).

| Module                                 | What                                                               |
| -------------------------------------- | ------------------------------------------------------------------ |
| [`nurbs`](src/nurbs/README.md)         | NURBS curves and surfaces, with projection                         |
| [`geometry`](src/geometry/README.md)   | curves, surfaces, pcurves, face domains, a part's records, queries |
| [`part`](src/part/README.md)           | the boundary representation store, its views, edits and assemblies |
| [`intersect`](src/intersect/README.md) | intersections of curves, surfaces and faces                        |
| [`mesh`](src/mesh/README.md)           | meshes of a part's bodies, sheets and wireframes                   |

Each module has a `CONTRACT.md` beside its README, which lists what the module promises. The tests
in `tests/` whose names start with the module's name and `_` check it: `tests/geometry_*` check the
`geometry` module, `tests/part_*` the `part` module, and so on.

## Code layout

`geometry` and `part` refer to each other: `part` keeps `geometry`'s records, and `geometry`'s
queries read a part through `part::PartView`. `part` and `mesh` refer to each other too: the part's
cache keeps `mesh::EdgePlan` and `mesh::KeptFaceMesh`, and the mesher reads parts.

An item for one module's own use is `pub(in crate::<module>)`. `pub(crate)` means every module may
use it, so make an item `pub(crate)` only when another module needs it.
