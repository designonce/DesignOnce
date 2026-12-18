# macOS cross builds

Linux-hosted Clang and LLD compile and link x86_64 and arm64 Mach-O files. Builds use Apple's macOS
26.5 SDK and a macOS 11.0 deployment target. A new SDK does not require the same minimum OS version.
Calls to newer APIs need availability checks and fallbacks.

The macOS configuration shares the Linux kmart execution platform (remote execution with Nix-built
toolchains), as Windows does. The Nix shell writes `.buckconfig.d/07-kmart-macos.ini` separately
from the Linux and Windows toolchain files. Unwrapped Clang receives explicit target and SDK
arguments. Darwin libraries and setup hooks do not enter the Linux `kmart-env`.

## Building on a Mac

On an Apple silicon Mac running macOS, the dev shell (`aarch64-darwin`) builds macOS targets
natively with the `host` execution platform. `.buckconfig.d/07-kmart-macos.ini` then names the SDK
of the installed Xcode or Command Line Tools (`xcode_sdk_buckconfig.sh`), not a downloaded one. The
private repo's `golf-live / macOS` workflow builds and tries the arm64 wheel this way on a
GitHub-hosted Mac.

## SDK and tools

Apple's macOS SDK is under Apple's Xcode and Apple SDKs Agreement, not under this repository's
licence. That agreement allows use of the SDK only on Apple-branded computers. The Nix shell
downloads the SDK only after you accept the agreement:

```sh
ACCEPT_APPLE_SDK_LICENSE=1 nix develop --impure
```

With direnv, export `ACCEPT_APPLE_SDK_LICENSE=1` and run `direnv reload`: `.envrc` adds `--impure`
when the variable is set. Flakes read environment variables only with `--impure`.

Without the SDK, `.buckconfig.d/07-kmart-macos.ini` has no `[kmart_apple_sdk]` section. The macOS
tests in this folder are then incompatible with every platform, so `buck2 test` skips them in
patterns. A macOS build stops with a message that names the agreement. Other builds are not
affected.

`nix/apple-sdk.nix` downloads the SDK-only package directly from Apple and extracts it on Linux. Its
URL, hash and SDK version are independent of nixpkgs. To update the SDK, change those three values
together. The extraction checks the version in `SDKSettings.json`.

`toolchains//:apple-sdk` uses `apple_sdk_toolchain` from `build/ainc/toolchains/apple_sdk.bzl`. Its
`AppleSdkToolchainInfo` provider contains:

- `sdk_root`: headers and framework link stubs.
- `version`: the SDK version.
- `deployment_target`: the minimum macOS version.
- `developer_dir`: the packaged SDK's Developer directory, without an Xcode installation.
- `tools`: optional names mapped to `RunInfo` commands, through the rule's `tools` dependencies.

A rule that needs an Apple tool can require this provider and use its `tools` entry. Each tool
dependency supplies its executable command, including a Darling wrapper when necessary.

The SDK supplies Metal headers and link stubs. Runtime shader compilation uses the target system's
Metal implementation. It does not require the offline `metal` compiler or `metallib` tools. Those
tools are not included here. Darling needs its own runtime Metal implementation.

Clang's availability checks also need compiler-rt's `os_version_check.c`. The toolchain compiles the
unmodified LLVM source for each target architecture and links its archive when needed. Its version
follows LLVM, separately from the SDK.

## Minimum macOS version

The minimum macOS version is the constraint `oss//build/ainc/macos_deployment_target`. Its values
are listed in `build/ainc/macos_deployment_target/defs.bzl`; without one, the minimum is 11.0. A
target that needs a newer version adds the value to its modifiers:

```python
rust_binary(
    name = "app",
    modifiers = ["prelude//os:macos", "prelude//cpu:arm64", "oss//build/ainc/macos_deployment_target:13.0"],
    ...
)
```

`-m oss//build/ainc/macos_deployment_target:13.0` sets it for one build. A rule's transition can
also set it, as `cross_test.bzl` does. Targets with different minimums build together. A dependency
they share builds once for each minimum.

The `deployment_target` of `toolchains//:apple-sdk` selects on the constraint. The C/C++ compiler
and linker flags and Rust's `MACOSX_DEPLOYMENT_TARGET` use that value. The application and its
dependencies must also support that OS version.

## Checks

```sh
buck2 test oss//build/macos:cross_test oss//build/macos:run_darling_test
```

`cross_test` builds Rust and Objective-C++ executables for both architectures, and the arm64 ones
again with a minimum of macOS 13.0. The Objective-C++ source uses a Metal 4 API behind an
availability check. The test checks the architecture, SDK version, minimum OS and library paths in
the linked Mach-O files. It does not run macOS programs.

## Darling execution

On x86_64 Linux, the Nix shell includes the upstream Darling
[v0.1.20260608 release](https://github.com/darlinghq/darling/releases/tag/v0.1.20260608).
`nix/darling.nix` builds the release's `system` components from its source archive, including its
submodules. This package does not include GUI frameworks or Metal runtime support.

The shell writes the runtime path to `.buckconfig.d/07-kmart-macos.ini`. Build the runtime
separately with `nix build .#darling`, or run a macOS executable directly:

```sh
nix run .#darling -- exec /absolute/path/to/program
```

The launcher starts Darling's normal container in an unprivileged Linux user namespace. It uses
`launchd`, mount namespaces and overlayfs. No setuid installation or host service is required. Later
commands enter the same user namespace for that prefix. The host must allow unprivileged user
namespaces and overlayfs mounts.

Darling tests run locally and have the `darling` label. Ordinary CI excludes them. Each test starts
a separate prefix, executes the binary with Darling's `exec` command, and stops the prefix before
cleanup. Darling receives the host binary path and maps it into the guest filesystem.

To use a different installed runtime, override the configuration in `.buckconfig.local`:

```ini
[kmart_darling]
darling = /path/to/darling
mode = shell
```

[Mozilla's Darling fork](https://github.com/mozilla/darling) also provides `darling-run` for
unprivileged command-line programs. It needs no namespace, mount or setuid launcher. For that
runtime, use its absolute path and `mode = standalone`. Programs that need XPC still need the full
Darling environment.

```sh
buck2 test oss//build/macos:hello-darling oss//build/macos:hello-unittest-darling -m test
```

The first test starts a Rust executable. The second checks file access and threads through Darling.
These tests target x86_64; the arm64 checks only compile and inspect binaries.
