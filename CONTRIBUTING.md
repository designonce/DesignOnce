# Contributing

Thank you for your interest in golf.

## How changes get in

golf is developed in a private repository. This repository is exported from it with
[Copybara](https://github.com/google/copybara). Each export brings in the changes made in the
private repository, and overwrites anything committed directly here.

- **Bugs and feature requests**: open a
  [GitHub issue](https://github.com/designonce/DesignOnce/issues). Give the golf version
  (`golf --version`, or the crate version), your platform, and a script or file that shows the
  problem.
- **Code changes**: pull requests are welcome as proposals. A maintainer reviews the pull request on
  GitHub. When it is ready, the maintainer imports the change into the private repository with you
  as its author, and closes the pull request with a link to the exported commit. CI runs on each
  pull request, once a maintainer approves the run.
- **Large changes**: open an issue first, so that we can agree on the approach before you write the
  code.
- **Security problems**: follow [SECURITY.md](SECURITY.md). Do not open a public issue.

### Developer Certificate of Origin

Every commit must have a `Signed-off-by` line with your name and e-mail address. It states that you
wrote the change, or have the right to send it, under the
[Developer Certificate of Origin](https://developercertificate.org/). `git commit -s` adds the line.

By sending a contribution, you agree that it is licensed under MIT OR Apache-2.0, as the
"Contribution" section of the [README](README.md#contribution) says.

## Building with Cargo

Cargo is the simplest way to build and test the Rust crates. Install [rustup](https://rustup.rs/);
it installs the Rust version in `rust-toolchain.toml` when you first run Cargo here. Nix is not
needed.

```sh
cargo build -p golf
cargo test -p golf_ops
cargo test -p golf_modelling_api
```

`tools/ci.sh` has the Cargo commands CI runs for the whole workspace.

Each crate's `Cargo.toml` is generated from its `BUCK` file. Do not edit it: change the `BUCK` file
and run `bargo gen -r` (see below).

## Building with Buck2

Buck2 is the main build. It also builds what Cargo cannot: the Python and JavaScript bindings, the
`golf` command and Cinema JS.

You need Linux x86_64 and [Nix](https://nixos.org/download/) with flakes turned on. The Nix shell
has every tool at the version CI uses:

```sh
nix develop                      # or `direnv allow`, if you use direnv
buck2 build oss//golf:golf
buck2 test oss//golf/crates/golf_ops:test-contract
```

Name the targets you build and test. They are in the `BUCK` file of each folder;
`buck2 uquery oss//golf/crates/golf_ops:` lists those of one folder. `oss//` is the root of this
repository. Do not run `buck2 test //...`: it also runs the tests in the table below, which fail on
most machines.

Build modes: the default is debug. `-m release` builds with optimisation. `-m test` builds with
optimisation and debug assertions; CI uses it. golf_live's binaries and wheels build only in the
optimised modes: release, their default, or test.

Some tests need hardware or programs that most machines do not have. They have Buck labels, and CI
does not run them:

| Label          | Needs                                          |
| -------------- | ---------------------------------------------- |
| `cinema_local` | a GPU driver (or Mesa's lavapipe) and Chromium |
| `wine`         | Wine, to run the Windows build                 |
| `darling`      | Darling, to run macOS programs                 |
| `wasi`         | a WASI runtime                                 |

If you change Cinema JS's renderer, run its `cinema_local` tests yourself.

### Windows and macOS cross builds

The Windows and macOS cross builds need SDKs that are not open source. The build downloads them only
after you accept their licences:

- Windows: xwin downloads the MSVC CRT and the Windows SDK from Microsoft. They are under
  Microsoft's licence terms for the Visual Studio build tools and the Windows SDK. To accept them,
  put `[licenses]` and `accept_msvc_license = true` in `.buckconfig.local`. The project's CI accepts
  them. See [`build/windows/README.md`](build/windows/README.md).
- macOS: the Nix shell downloads Apple's macOS SDK. It is under Apple's Xcode and Apple SDKs
  Agreement, which allows use only on Apple-branded computers. To accept it, set
  `ACCEPT_APPLE_SDK_LICENSE=1` and enter the shell with `nix develop --impure` (direnv adds
  `--impure` when the variable is set). See [`build/macos/README.md`](build/macos/README.md).

Without these, the other builds and tests work as before. `buck2 test //...` skips the targets that
need an SDK: the Windows and macOS tests, and golf-live's wheels and the tests that use them, as the
wheels include Windows ones.

## Before you send a change

In the Nix shell:

```sh
buck2 run fmt                    # formats everything
buck2 run check -- --clippy      # compiler, clippy and rustdoc warnings; any warning fails CI
bargo chores                     # headers, generated files, formatting and lints; fixes what it can
tools/ci.sh                      # everything CI runs (slow)
```

`bargo` is a command of the Nix shell. `bargo chores --check` reports problems and changes nothing.

Rules:

- Every source file starts with the MIT OR Apache-2.0 copyright header.
  `tools/add_copyright_header.py` adds it.
- Do not edit generated files: `Cargo.lock`, each crate's `Cargo.toml`, and `third_party/rust/`
  (except `fixups/` and `toplevel/Cargo.toml`).
- The README of most kernel crates in `golf/crates/` has a "Contract" section, which the crate's
  tests check. If your change changes what a crate does, change its README in the same commit.
- A test that sometimes fails is a failing test. Fix the cause; do not re-run CI until it passes.
- To add or update a Rust dependency, read `.agents/skills/rust-deps/SKILL.md`.
- Commit messages: one short line that says what the change does.

## Versioning

`golf` and the crates it depends on share one version number, `[workspace.package]`'s in
`Cargo.toml`. The `golf_simulation` crates share one of their own, and the `design-once` package has
its own. While a version is 0.x, a new minor version (0.2 to 0.3) can break the API; a new patch
version (0.2.0 to 0.2.1) does not. A version never goes down.

To release crates, raise the family's version in a pull request. CI checks the new version against
crates.io with `cargo semver-checks`, and publishes the crates after the pull request is merged. A
change without a new version is allowed; it is published with the next version.

## Working with an AI agent

`AGENTS.md` and the skills in `.agents/skills/` give coding agents the same rules in more detail.
