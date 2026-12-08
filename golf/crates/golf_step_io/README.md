# golf_step_io

STEP files to `golf_core::part` assemblies and back. The writer writes AP214.

`golf_step_io` is part of [golf](https://crates.io/crates/golf), a CAD kernel written in Rust.
`golf` re-exports it as `golf::step_io`: depend on `golf`, and start with `golf::modelling_api`. API
documentation: [docs.rs/golf](https://docs.rs/golf) and
[docs.rs/golf_step_io](https://docs.rs/golf_step_io).

## Example

```rust
use golf_step_io::{ReadOptions, WriteOptions, read, write};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let bytes = std::fs::read("bracket.step")?;
    let file = read(&bytes, &ReadOptions::default())?;
    for warning in &file.warnings {
        eprintln!("{warning:?}");
    }
    for (_, part) in file.assembly.parts() {
        println!("a part with {} faces", part.faces().count());
    }
    std::fs::write("copy.step", write(&file.assembly, &WriteOptions::default())?)?;
    Ok(())
}
```

[CONTRACT.md](CONTRACT.md) lists what the crate promises; the tests in `tests/` check it.
