# golf_step

Reading and writing STEP physical files (ISO 10303-21) as generic entities, with no schema built in.

`golf_step` is part of [golf](https://crates.io/crates/golf), a CAD kernel written in Rust. `golf`
re-exports it as `golf::step`: depend on `golf`, and start with `golf::modelling_api`. API
documentation: [docs.rs/golf](https://docs.rs/golf) and
[docs.rs/golf_step](https://docs.rs/golf_step).

## Example

```rust
use golf_step::{Id, StepData};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let text = b"ISO-10303-21;
    HEADER;
    FILE_SCHEMA(('CONFIG_CONTROL_DESIGN'));
    ENDSEC;
    DATA;
    #1=CARTESIAN_POINT('origin',(0.,0.,1.5));
    ENDSEC;
    END-ISO-10303-21;
    ";
    let data = StepData::parse(text)?;
    assert_eq!(data.schemas(), ["CONFIG_CONTROL_DESIGN"]);
    let point = data.record(Id(1), "CARTESIAN_POINT")?;
    assert_eq!(point.string(0)?, "origin");
    assert_eq!(point.reals(1)?, [0., 0., 1.5]);
    Ok(())
}
```

[CONTRACT.md](CONTRACT.md) lists what the crate promises; the tests in `tests/` check it.

## Fuzzing

[golf_fuzz](../golf_fuzz/README.md)'s `step-parse` target reads changed corpus files with this crate
and fails on a panic or a read that does not finish:

```sh
buck2 run -m test oss//golf/crates/golf_fuzz:fuzz -- step-parse --seconds 120 --jobs 8
```
