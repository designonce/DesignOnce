# golf_xt_io

Imports Parasolid XT, SolidWorks, Solid Edge and NX files into golf assemblies. It converts the file
to STEP data with `golf_xt_step`, in memory, and reads that data with `golf_step_io::read_data`, so
an import gives the same `StepRead` as a STEP import: placed parts, names, colours, threads,
warnings and the reader's report. The threads are those of SolidWorks tapped holes and cosmetic
threads. `golf` re-exports it as `golf::xt_io`.

| Function    | Input      | Accepts                                                                 |
| ----------- | ---------- | ----------------------------------------------------------------------- |
| `read`      | file bytes | XT text and binary, and the part files that hold XT (`golf_xt_extract`) |
| `read_path` | a path     | the same, and SolidWorks assemblies, whose component files it reads too |
| `opens`     | a path     | supported suffixes; for `.prt`, also checks the NX file header          |

`golf_modelling_api::import_parasolid_file` calls `read_path`, and turns the converter's report into
import warnings. Python's `import_cad_file` uses this reader for supported paths; see
[`golf_bind`](../../../bindings/golf_bind/README.md). There is no import from bytes in the bindings.

`golf_xt_io` is part of [golf](https://crates.io/crates/golf), a CAD kernel written in Rust. `golf`
re-exports it as `golf::xt_io`: depend on `golf`, and start with `golf::modelling_api`. API
documentation: [docs.rs/golf](https://docs.rs/golf) and
[docs.rs/golf_xt_io](https://docs.rs/golf_xt_io).

## Example

```rust
use std::path::Path;

use golf_xt_io::ReadOptions;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let imported = golf_xt_io::read_path(Path::new("bracket.x_t"), &ReadOptions::default())?;
    if !imported.is_complete() {
        eprintln!("some of the model was left out:\n{}", imported.report);
    }
    for (_, part) in imported.step.assembly.parts() {
        println!("a part with {} faces", part.faces().count());
    }
    Ok(())
}
```

[CONTRACT.md](CONTRACT.md) lists what the crate promises; the tests in `tests/` check it.

## Limits

- Which stream of a part file is converted, and why, is in
  [`golf_xt_extract`](../golf_xt_extract/README.md#which-stream-to-convert). A file with no B-rep
  (only sketches, a mesh or a picture) gives `ConvertError::NoBody` or `ConvertError::NoPart`.
- An assembly's components are looked up in the assembly's folder tree, by the rules in
  [`golf_xt_step`](../golf_xt_step/CONTRACT.md). A component whose file is missing is left out with
  a warning and the rest is imported. Assemblies shared without their part files, and assemblies
  that leave out library parts such as fasteners, import with components left out. The converter
  places what the component tree records: it does not evaluate patterns or other assembly features.
- When a sub-assembly's file is missing, its whole branch is left out, even where the parent's tree
  lists the sub-assembly's children.
- A component path that names a file outside the folder tree falls back to a file of the same name
  inside it. When several files share that name, the choice is stable (nearest the referring
  assembly, then the shallowest, then by path) but may not be the file SolidWorks saved.
- A face is left out, with its count in the report, when the converter cannot write its geometry
  within the fit tolerance; see `golf_xt_step` for the reasons.
