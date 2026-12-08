# Windows tests

## The MSVC CRT and Windows SDK

Windows builds link against the MSVC CRT and the Windows SDK. `oss//build/ainc/build_defs/xwin:sdk`
downloads them from Microsoft with [xwin](https://github.com/Jake-Shadle/xwin). They are under
Microsoft's licence terms for the Visual Studio build tools and the Windows SDK, not under this
repository's licence. The build downloads them only after you accept those terms in
`.buckconfig.local`:

```ini
[licenses]
accept_msvc_license = true
```

Without this setting, the targets that build for Windows are incompatible with every platform, so
`buck2 test //...` skips them: the targets in this folder, `oss//golf_live:wheels`, which includes
Windows wheels, and the targets that depend on them. `license.bzl` adds the constraint. A Windows
build of another target stops with a message that names the licence. Other builds are not affected.
The project's CI accepts these terms (`.github/workflows/ci.yml`), so it builds and tests all of
these.

## Wine tests

All tests that execute Windows programs under Wine belong in this directory, including future Wine
tests. Use `wine_test` from `wine_test.bzl`: it adds the `wine` label and rejects targets outside
`build/windows`. Shared test assertions may remain with the library being tested; the Wine
invocation and Windows test targets live here.

The **Windows** CI workflow runs this suite on pull requests, main pushes and manual dispatch.
Compilation uses remote execution (the `kmart` platform); test execution is explicitly local to the
workflow container. The workflow overrides `[kmart_wine]` in `.buckconfig.local` with the path of
the Wine on its `PATH`. That is minimal Wine without Vulkan; these are executable and Python binding
smoke tests, not GPU tests.

Ordinary tests and `tools/ci.sh` exclude the `wine` label. This does not disable Windows
cross-compilation in other build/check targets.

Run the current tests explicitly from a developer shell with Wine:

```sh
buck2 test oss//build/windows:hello-wine oss//build/windows:hello-unittest-wine oss//build/windows:golf-py-smoke-wine -m test
```

- `hello-wine`: a cross-compiled Windows executable starts.
- `hello-unittest-wine`: Windows Rust tests exercise arguments and filesystem operations.
- `golf-py-smoke-wine`: Windows CPython imports the built extension and exercises its API.

Add new Windows/Wine tests here using the wrapper; the workflow discovers the directory recursively.
CI excludes these tests elsewhere through the automatically applied label.
