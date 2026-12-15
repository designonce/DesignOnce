# rust_python_extension

The macro exposes a pyo3 module as a Python library. The `__extension` alias supplies the unstripped
binary to packaging rules. Use the module name when installing it as a `.so` or `.pyd`.

On Linux the Rust library's `[cdylib]` output links the crate objects directly. This skips a static
archive of all the module's Rust dependencies. The Python library maps the output to the import
name, and the wheel uses the stripped copy from `elf_patch`. The Linux module must link its native
dependencies statically apart from system libraries. Packaging it as a Python source does not
collect other shared objects or split debug files.

Windows and macOS still link a static archive through `cxx_python_extension`. Buck's Rust link
extraction currently handles ELF version scripts but cannot carry the Windows module definition file
or the macOS export list from rustc to the final link.
