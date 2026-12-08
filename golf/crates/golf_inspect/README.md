# golf_inspect

Properties and measurements of finished geometry, for a person to read. A selection can be in one of
several placed copies (occurrences) of the same part. Queries on curves and surfaces do not mesh
them.

`golf_inspect` is part of [golf](https://crates.io/crates/golf), a CAD kernel written in Rust.
`golf` re-exports it as `golf::inspect`: depend on `golf`, and start with `golf::modelling_api`. API
documentation: [docs.rs/golf](https://docs.rs/golf) and
[docs.rs/golf_inspect](https://docs.rs/golf_inspect).

## Example

```rust
use golf_inspect::{Field, Options, Selection, Target, inspect};
use golf_spaces::Point3;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let selections = [
        Selection { id: 1, occurrence: None, target: Target::Point(Point3::new(0., 0., 0.)) },
        Selection { id: 2, occurrence: None, target: Target::Point(Point3::new(3., 4., 0.)) },
    ];
    let report = inspect(&[], &selections, &Options::default())?;
    let distance = report.pairs[0]
        .measurements
        .iter()
        .find(|m| m.field == Field::MinimumDistance)
        .and_then(|m| m.value);
    assert_eq!(distance, Some(5.));
    Ok(())
}
```

[CONTRACT.md](CONTRACT.md) lists what the crate promises; the tests in `tests/` check it.
