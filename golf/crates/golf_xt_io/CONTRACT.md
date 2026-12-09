# golf_xt_io contract

- `ReadOptions::default()` uses the converter and STEP reader defaults. `convert` holds the
  converter options: the name and the fit tolerance, in metres. `step` holds the STEP reader
  options: `default_tolerance`, in millimetres, for STEP data without an uncertainty.
- `XtRead::step` is the STEP reader result. It contains the assembly, warnings, names and reader
  report. `XtRead::report` is the converter's report: counts by reason of faces left out and bodies
  skipped, curves fitted, streams cut short, instances not placed and, for an assembly, components
  left out, configurations not found and whether the component tree was cut short.
- `XtRead::is_complete` is true when the converter left out no face, skipped only wire or acorn
  bodies, left out no assembly component and read the whole component tree. It says nothing about
  the STEP reader: its warnings are in `step.warnings`.
- `opens` is true for the extensions `read_path` reads: `.x_t`, `.x_b`, `.xmt_txt`, `.xmt_bin`,
  `.sldprt`, `.sldasm`, `.par`, `.psm`, and `.prt` where the file starts as an OLE or `SPLMSSTR`
  container does (an NX part; a Creo part is text). It reads no more than a `.prt` file's first
  eight bytes.
- `read` refuses a SolidWorks assembly with a converter error that asks for a path: its geometry is
  in other files.
- `ReadError` keeps the converter or STEP reader error as its source. Bytes that do not contain a
  CAD file give `ReadError::Convert`, and a file that could not be read from disk
  `ReadError::Convert(ConvertError::File)`.
- `nut.x_t`, `block.x_b`, `Spine_A_H_PLOS.x_b` and `nist_mtc_crada_polycarb-window.SLDPRT` each
  import as one valid solid with the expected volume in cubic millimetres.
