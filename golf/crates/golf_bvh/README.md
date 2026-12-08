# golf_bvh

A bounding volume hierarchy over axis-aligned boxes in one to three dimensions. Untyped: it takes
and gives golf_spaces points.

`golf_bvh` is part of [golf](https://crates.io/crates/golf), a CAD kernel written in Rust. `golf`
re-exports it as `golf::bvh`: depend on `golf`, and start with `golf::modelling_api`. API
documentation: [docs.rs/golf](https://docs.rs/golf) and
[docs.rs/golf_bvh](https://docs.rs/golf_bvh).

## Example

```rust
use golf_bvh::{Aabb, Bvh};
use golf_spaces::Point2;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let boxes = [
        Aabb { min: Point2::new(0., 0.), max: Point2::new(1., 1.) },
        Aabb { min: Point2::new(5., 0.), max: Point2::new(6., 1.) },
    ];
    let bvh = Bvh::new(&boxes);
    let mut found = Vec::new();
    let query = Aabb { min: Point2::new(4., 0.5), max: Point2::new(7., 0.5) };
    bvh.overlapping(&query, |item| found.push(item));
    assert_eq!(found, [1]);
    assert_eq!(bvh.nearest(&Point2::new(2., 0.)), Some(0));
    Ok(())
}
```

[CONTRACT.md](CONTRACT.md) lists what the crate promises; the tests in `tests/` check it.
