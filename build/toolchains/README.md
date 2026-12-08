# Toolchains

The cell `toolchains`, in both repos: Rust, C++, Python and OCI toolchains, configured from Nix
store paths. Its `BUCK` file calls the functions in `../ainc/toolchains/toolchains.bzl`
(`rust_toolchain`, `cxx_toolchain` and so on), one for each toolchain or small group of toolchains.
The definitions, and the files and tools they refer to, are in `oss//build/ainc/toolchains`.
