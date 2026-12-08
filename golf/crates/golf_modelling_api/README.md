# golf_modelling_api

The modelling API: parts built from sketches and primitives, their faces and edges, and the
operations on them. Lengths are in millimetres and angles in degrees, except feature section fields
named in radians. The Python and JavaScript bindings of golf wrap this crate.

`golf_modelling_api` is part of [golf](https://crates.io/crates/golf), a CAD kernel written in Rust,
which re-exports it as `golf::modelling_api`: depend on `golf`. API documentation:
[docs.rs/golf](https://docs.rs/golf) and
[docs.rs/golf_modelling_api](https://docs.rs/golf_modelling_api).

## Example

```rust
use golf_modelling_api::{Location, Part, Sketch, export_step};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut part = Sketch::rounded_rectangle(40., 20., 3.)?.extrude(5.)?;
    let hole = Part::cylinder(4., 20., Some(&Location::translation(10., 0., 0.)?))?;
    part.cut(&hole)?;
    assert!(part.is_valid());
    std::fs::write("plate.step", export_step(&[&part])?)?;
    Ok(())
}
```

[CONTRACT.md](CONTRACT.md) lists what the crate promises; the tests in `tests/` check it.
