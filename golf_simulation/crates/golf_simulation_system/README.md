# golf_simulation_system

A compiled, unit-checked system model: signals, states, clocks, events and a lumped physical network
in the translational, rotational, electrical, hydraulic and thermal domains. A host describes the
system as a `ModelSpec`, usually JSON. `Model::compile` checks it, its units and its dimensions, and
a `Run` simulates the model, gives monitor results and a recording, and saves checkpoints. Every
variable has a declared unit, such as `"mm"` or `"N·m/s"`; time is in seconds.

`golf_simulation_system` is part of [golf_simulation](https://crates.io/crates/golf_simulation),
which re-exports it as `golf_simulation::system`: depend on `golf_simulation`. API documentation:
[docs.rs/golf_simulation](https://docs.rs/golf_simulation) and
[docs.rs/golf_simulation_system](https://docs.rs/golf_simulation_system).

## Example

```rust
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use golf_simulation_system::{Model, Run};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let model = Model::from_json(
        r#"{
            "schema": 1,
            "name": "decay",
            "settings": {"timestep": 0.001, "method": "rk4"},
            "parameters": [{"id": "rate", "unit": "1/s", "value": 0.5}],
            "states": [{
                "id": "x", "unit": "mm",
                "initial": {"c": 100, "u": "mm"},
                "derivative": {"op": "neg", "args": [
                    {"op": "mul", "args": [{"ref": "rate"}, {"ref": "x"}]}
                ]}
            }]
        }"#,
    )?;
    let mut run = Run::new(Arc::new(model))?;
    run.advance(2., &AtomicBool::new(false))?;
    println!("x after 2 s: {} mm", run.value("x")?);
    Ok(())
}
```

The [golf_simulation README](../../README.md#system-recordings) describes the recordings a run
exports.
