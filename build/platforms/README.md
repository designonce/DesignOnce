# build/platforms

The package `oss//build/platforms`: execution and target platforms (host, kmart, wasm32, Windows,
macOS). `kmart` is remote execution on a nativelink service with the toolchains from the Nix dev
shell.

## Windows

`buck2 build -m windows <target>` builds for x86_64-pc-windows-msvc on x86_64 Linux: clang and
lld-link from the dev shell, with the MSVC CRT and Windows SDK that
`oss//build/ainc/build_defs/xwin` downloads. `wine_test` (`oss//build/windows`) runs the result
under Wine.
