# golf_bind_macro

The macros that write golf's Python and JavaScript bindings from the descriptions in
`bindings/golf_bind`: `#[class]`, `#[enumeration]`, `#[function]` and `module!`. How to write a
description, and the rules for how each value is passed, are in `golf_bind`'s README.

| File       | What                                                                             |
| ---------- | -------------------------------------------------------------------------------- |
| `class.rs` | Reads a description's `impl` block and writes its pyo3 and wasm-bindgen wrappers |
| `items.rs` | Enumerations, module-level functions and `module!`                               |
| `ty.rs`    | The type table: how each type is passed in each language, and converted          |
| `stub.rs`  | The Python stub text                                                             |
