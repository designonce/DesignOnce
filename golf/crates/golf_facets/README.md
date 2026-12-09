# golf_facets

Mesh bodies: triangles over shared points, with measurement, closest points and distance, read from
STL and OBJ, Booleans, and convex hulls. Depends only on `golf_bvh`, `golf_boolmesh` (boolmesh) and
`robust`, so it can be used without the rest of the kernel.

`golf_facets` is part of [golf](https://crates.io/crates/golf), a CAD kernel written in Rust. `golf`
re-exports it as `golf::facets`: depend on `golf`, and start with `golf::modelling_api`. API
documentation: [docs.rs/golf](https://docs.rs/golf) and
[docs.rs/golf_facets](https://docs.rs/golf_facets).

## Example

```rust
use golf_facets::FacetBody;
use golf_spaces::Point3;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // A tetrahedron, each triangle anticlockwise about its outward side.
    let points = vec![
        Point3::new(0., 0., 0.),
        Point3::new(1., 0., 0.),
        Point3::new(0., 1., 0.),
        Point3::new(0., 0., 1.),
    ];
    let triangles = vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]];
    let body = FacetBody::new(points, triangles)?;
    assert!(body.is_closed());
    assert!((body.volume()? - 1. / 6.).abs() <= body.volume_rounding());
    assert!(body.contains(&Point3::new(0.1, 0.1, 0.1)));
    Ok(())
}
```

[CONTRACT.md](CONTRACT.md) lists what the crate promises; the tests in `tests/` check it.

## Limits, and a way past them

`boolmesh` follows Manifold: each operand must be a closed body whose triangles do not cross or
touch each other. A body in which two solids touch along a line or at a point, such as a rod lying
on a plate, breaks that rule once it is meshed: triangles of the two solids meet or cross along the
contact. `golf_modelling_api`'s `Part::diff` tries to make such a mesh a valid operand first (in
`diff.rs`: `inner_walls`, `repaired`, `apart`). That step decides inside and outside by probing
single points, so it can drop a triangle that is part of the boundary and leave the body open, and
the diff then fails with "open edges after repair". Probing more points stopped the failure but gave
wrong regions, so it was not kept.

Methods that take such bodies as they are:

- Mesh arrangements: Q. Zhou, E. Grinspun, D. Zorin, A. Jacobson, "Mesh Arrangements for Solid
  Geometry", SIGGRAPH 2016 (in libigl). Every intersection of the triangles, a body's crossings of
  itself included, is computed exactly; the pieces are then kept or left out by their winding
  number. Bodies that touch or cross themselves are its normal case.
- G. Cherchi, F. Pellacini, M. Attene, M. Livesu, "Interactive and Robust Mesh Booleans", SIGGRAPH
  Asia 2022: the same approach, fast, with exact tests on points made by intersections (M. Attene,
  "Indirect Predicates for Geometric Constructions", Computer-Aided Design, 2020).

Their code, <https://github.com/gcherchi/InteractiveAndRobustMeshBooleans>: the Booleans and the
arrangement code are MIT; Cinolib is MIT; Shewchuk's predicates are public domain; abseil, oneTBB
and parallel-hashmap are Apache-2.0; yocto is MIT. Indirect_Predicates, on which the exact tests
rest, is LGPL (version 3 or later in its file headers). The LGPL asks that users can link the
program again with a changed copy of the library, which a static Rust build and the WASM build of
`golf_js` do not allow easily, and this repository is MIT OR Apache-2.0. A way that keeps the
licence: port the MIT code to Rust and write the indirect predicates from Attene's paper, on top of
a permissive crate of Shewchuk's predicates such as `robust`, which this crate already uses. Run as
a union of a body with itself before `boolmesh`, it would turn a body that touches or crosses itself
into a valid operand. This reading of the licences is not legal advice.
