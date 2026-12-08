# golf_simulation

Engineering tests for golf designs: assembly access checks and simulations of jointed mechanisms
(`golf_simulation::physics`, with Rapier), and unit-checked system models of signals, states, events
and lumped physical networks (`golf_simulation::system`). Callers use named CAD parts, golf
locations and axes, and reports with assertion methods. No Rapier type appears in the public API.

`golf_simulation` is part of [golf](https://crates.io/crates/golf), a CAD kernel written in Rust. It
re-exports `golf_simulation_internal`, which re-exports `golf_simulation_physics` as `physics` and
`golf_simulation_system` as `system`: depend on `golf_simulation`. API documentation:
[docs.rs/golf_simulation](https://docs.rs/golf_simulation).

## Example

```rust
use golf::modelling_api::{Location, Part};
use golf_simulation::physics::{Body, Insertion, Simulation};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let peg = Part::cuboid(2., 2., 10., None)?;
    let wall = Part::cuboid(1., 20., 20., None)?;
    let mut simulation = Simulation::default();
    simulation.add_part("peg", &peg, Body::Fixed, Location::translation(-20., 0., 0.)?)?;
    simulation.add_part("wall", &wall, Body::Fixed, Location::IDENTITY)?;
    let report = simulation.check_assembly(&[Insertion {
        part: "peg".into(),
        displacement_mm: [40., 0., 0.],
        clearance_mm: 0.1,
    }])?;
    // The wall is in the way, so the check names it.
    assert!(report.check_clear().is_err());
    Ok(())
}
```

[CONTRACT.md](CONTRACT.md) lists what the physics module promises; the tests in `tests/` check it.

[GUIDE.md](GUIDE.md) covers assembly procedures, joints and motion, playback in Cinema JS, the
Python API and system recordings.
