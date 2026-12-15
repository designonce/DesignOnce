# golf_threads

Standard screw threads as numbers: the sizes, pitches and classes the standards list, read from
their designations, and the diameters, limits and tapers the standards' formulas give. No geometry.

| Series        | Standards                                    | Examples                       |
| ------------- | -------------------------------------------- | ------------------------------ |
| ISO metric    | ISO 68-1, ISO 261, ISO 724, ISO 965-1        | `M6`, `M8x1-6g`, `M16xPh3P1.5` |
| Unified       | ASME B1.1: UNC, UNF, UNEF, constant-pitch UN | `1/4-20 UNC`, `#10-32 UNF-2B`  |
| Parallel pipe | ISO 228-1                                    | `G1/2`, `G1/2A`                |
| Taper pipe    | ISO 7-1                                      | `R1/2`, `Rc1/2`, `Rp1/2`       |
| NPT           | ASME B1.20.1                                 | `1/2-14 NPT`                   |
| Trapezoidal   | ISO 2902 to ISO 2904                         | `Tr20x4`, `Tr20x8P4-LH`        |

`golf_threads` is part of [golf](https://crates.io/crates/golf), a CAD kernel written in Rust.
`golf` re-exports it as `golf::threads`: depend on `golf`, and start with `golf::modelling_api`. API
documentation: [docs.rs/golf](https://docs.rs/golf) and
[docs.rs/golf_threads](https://docs.rs/golf_threads).

## Example

```rust
use golf_threads::{Designation, Side, Spec};

fn main() -> Result<(), golf_threads::ThreadError> {
    let bolt = Spec::named("M8x1-6g")?;
    assert_eq!(bolt.pitch(), 1.);
    let limits = bolt.limits(Side::External).expect("ISO 965-1 lists M8x1 6g");
    assert!(limits.major.contains(7.9));

    let pipe: Designation = "g 1/2 a".parse()?;
    assert_eq!(pipe.to_string(), "G1/2A");
    Ok(())
}
```
