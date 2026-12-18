# rust_python_extension

The macro exposes a pyo3 module as a Python library. The `__extension` alias supplies the unstripped
binary to packaging rules. Use the module name when installing it as a `.so` or `.pyd`.

The Rust library's `[cdylib]` output links the crate objects directly. This skips a static archive
of all the module's Rust dependencies. The link includes the C libraries its crates depend on. The
Python library maps the output to the import name. On Linux the wheel uses the stripped copy from
`elf_patch`. The module must link its native dependencies statically apart from system libraries.
Packaging it as a Python source does not collect other shared objects or split debug files.

The prelude also has a `rust_python_extension` rule. It does not link when the toolchain sets
`advanced_unstable_linking`, as ours does: it leaves out the allocator functions that rustc
generates for the final link.
