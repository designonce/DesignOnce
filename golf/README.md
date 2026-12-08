# golf

A CAD kernel written in Rust. It makes and changes solid models as boundary representations
(B-reps): exact curves and surfaces, joined into faces, edges and bodies. It reads and writes STEP
files, reads Parasolid XT files and the Parasolid data inside SolidWorks, Solid Edge and NX files,
and measures, checks and compares parts. golf is early software: its API changes often.

Start with `golf::modelling_api`. API documentation: [docs.rs/golf](https://docs.rs/golf). The
[repository](https://github.com/designonce/DesignOnce) also has golf's Python and JavaScript
bindings.

## Example

A plate with a hole, written as STEP:

```rust
use golf::modelling_api::{Location, Part, export_step};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut plate = Part::cuboid(100., 60., 5., None)?;
    let hole = Part::cylinder(3., 10., Some(&Location::translation(40., 20., 0.)?))?;
    plate.cut(&hole)?;
    println!("volume: {:.1} mm³", plate.volume()?);
    std::fs::write("plate.step", export_step(&[&plate])?)?;
    Ok(())
}
```

## Modules

`golf` re-exports `golf_internal`, the same way the `bevy` crate re-exports `bevy_internal`, and
`golf_internal` re-exports each crate below, or each module of `golf_core`, as a module. Depend on
`golf`, not on the crates below it.

| Module                | Crate or module        | What                                                                    |
| --------------------- | ---------------------- | ----------------------------------------------------------------------- |
| `golf::spaces`        | `golf_spaces`          | points and vectors typed by their space; values with their errors       |
| `golf::bvh`           | `golf_bvh`             | a bounding volume hierarchy over boxes                                  |
| `golf::nurbs`         | `golf_core::nurbs`     | NURBS curves and surfaces, with projection                              |
| `golf::facets`        | `golf_facets`          | mesh bodies, their measures and Booleans                                |
| `golf::mesh`          | `golf_core::mesh`      | meshes of any boundary representation, read through traits              |
| `golf::geometry`      | `golf_core::geometry`  | curves, surfaces, pcurves and face domains                              |
| `golf::part`          | `golf_core::part`      | the boundary representation store, edits and assemblies                 |
| `golf::body_mesh`     | `golf_core::body_mesh` | meshes of `golf::part` parts                                            |
| `golf::sketch`        | `golf_sketch`          | sketches: curves joined into wires and regions, and their constraints   |
| `golf::surfacing`     | `golf_surfacing`       | lofts, the frames of sweeps and the geometry of blends                  |
| `golf::intersect`     | `golf_core::intersect` | intersections of curves, surfaces and faces                             |
| `golf::ops`           | `golf_ops`             | modelling operations: primitives, extrusions, Booleans, blends          |
| `golf::features`      | `golf_features`        | features found from faces and edges: machined, moulded, sheet metal     |
| `golf::clearance`     | `golf_clearance`       | distances and contacts between parts, on meshes and then faces          |
| `golf::inspect`       | `golf_inspect`         | measurements and properties of finished geometry, for a person to read  |
| `golf::step`          | `golf_step`            | STEP physical files as generic entities                                 |
| `golf::step_io`       | `golf_step_io`         | STEP files to assemblies and back                                       |
| `golf::xt_io`         | `golf_xt_io`           | Parasolid XT, SolidWorks, Solid Edge and NX files to assemblies         |
| `golf::transfer`      | `golf_transfer`        | golf's transfer files: exact geometry, ids and a mesh of each face      |
| `golf::modelling_api` | `golf_modelling_api`   | the modelling API the bindings and agents use                           |
| `golf::visibility`    | `golf_visibility`      | which regions of a part's faces can be seen from a direction, on a mesh |

Each crate in the table, and each `golf_core` module, has a `CONTRACT.md` beside its README, which
the crate's `tests/` check. `golf_test_data` holds the test corpus and `golf_kernel_tests` the
end-to-end tests and the corpus sweeps. `golf_fuzz` fuzzes the STEP, XT and SolidWorks readers.
`comparisons/` compares the kernel's results with OCCT's through the Python bindings in
`bindings/python/`.
