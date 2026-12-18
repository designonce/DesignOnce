# golf

[![crates.io](https://img.shields.io/crates/v/golf.svg)](https://crates.io/crates/golf)
[![PyPI](https://img.shields.io/pypi/v/design-once.svg)](https://pypi.org/project/design-once/)
[![npm golf-js](https://img.shields.io/npm/v/@design-once/golf-js.svg?label=npm%20golf-js)](https://www.npmjs.com/package/@design-once/golf-js)
[![npm cinema-js](https://img.shields.io/npm/v/@design-once/cinema-js.svg?label=npm%20cinema-js)](https://www.npmjs.com/package/@design-once/cinema-js)

golf is a CAD kernel written in Rust. It makes and changes solid models as boundary representations
(B-reps): exact curves and surfaces, joined into faces, edges and bodies. It reads and writes STEP
files, reads Parasolid XT files and the Parasolid data inside SolidWorks, Solid Edge and NX files,
and measures, checks and compares parts.

This repository has:

- **The kernel**: the Rust crate [`golf`](golf/README.md).
- **Bindings**: golf in Python ([`golf_py`](bindings/python/golf_py/README.md)) and in JavaScript
  through WebAssembly ([`golf_js`](bindings/wasm/golf_js/README.md)). The Python binding can also
  run many [build123d](https://github.com/gumyr/build123d) scripts without changes
  (`golf_py.compat`).
- **The `golf` command** ([`golf_live`](golf_live/README.md)): runs Python CAD scripts, saves and
  checks the models, renders images and serves a live page in the browser. AI agents such as Claude
  and Codex use it through the design-once plugin.
- **A web viewer**: [Cinema JS](cinema_js/README.md) shows golf models in web pages.
- **Simulation**: [`golf_simulation`](golf_simulation/README.md) checks assembly steps and simulates
  mechanisms with joints.

golf is early software. Its APIs change often.

## Getting started

### With Claude or Codex

Add the design-once plugin from this repository's `design-once` marketplace. In Claude Code:

```sh
claude plugin marketplace add designonce/DesignOnce && claude plugin install design-once@design-once
```

The steps for other apps, and for the beta plugin, are in the
[marketplace README](golf_live/release/marketplace-README.md). Then ask the agent, for example: "Use
golf to make a mounting plate, 100 × 60 × 5 mm, with a screw hole in each corner." The plugin
installs the `golf` command when it is needed, after it asks you.

### The `golf` command

The `golf` command is in the `design-once` package on PyPI:

```sh
uv tool install design-once      # installs the `golf` command
golf init --directory plate      # makes a new project in the folder `plate`
cd plate
golf build                       # runs src/plate/model.py and saves the model
golf render --view iso           # writes PNG images
golf export step                 # writes a STEP file
```

A project's build function is plain Python:

```python
import golf_py


def build():
    plate = golf_py.Part.cuboid(100, 60, 5)
    plate.cut(golf_py.Part.cylinder(3, 10, golf_py.Location.translation(40, 20, 0)))
    return plate
```

[golf_live/README.md](golf_live/README.md) describes the commands.

### In Rust

The next release of the `golf` crate on crates.io will be made from this repository. Until then, use
it from Git:

```toml
[dependencies]
golf = { git = "https://github.com/designonce/DesignOnce" }
```

```rust
use golf::modelling_api::{Location, Part, export_step};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut plate = Part::cuboid(100., 60., 5., None)?;
    let hole = Part::cylinder(3., 10., Some(&Location::translation(40., 20., 0.)?))?;
    plate.cut(&hole)?;
    println!("volume: {:.1} mm³", plate.volume()?);
    std::fs::write(std::env::temp_dir().join("plate.step"), export_step(&[&plate])?)?;
    Ok(())
}
```

Start with `golf::modelling_api`. The other modules of `golf` are the kernel's lower layers.

### Building this repository

Cargo builds and tests the Rust crates: `cargo build -p golf`, `cargo test -p golf_ops`. Buck2, in
the Nix development shell, builds everything else: the bindings, the `golf` command and Cinema JS.
[CONTRIBUTING.md](CONTRIBUTING.md) has the details.

## Platform support

| What                        | Platforms                                                                                         |
| --------------------------- | ------------------------------------------------------------------------------------------------- |
| The `golf` command          | Linux x86_64 (glibc 2.34 or later), Windows x64 and macOS 11+ on Apple silicon, with Python 3.11+ |
| The Rust crates             | Rust 1.97 or later; CI tests on Linux x86_64                                                      |
| Building with Buck2 and Nix | Linux x86_64                                                                                      |

The macOS wheel is built on a Mac: see [golf_live/README.md](golf_live/README.md#macos-wheel).

## Repository layout

| Path                    | What                                                             |
| ----------------------- | ---------------------------------------------------------------- |
| `golf/`                 | the `golf` crate, and the kernel's crates in `golf/crates/`      |
| `golf/comparisons/`     | checks of golf's results against build123d on Open CASCADE       |
| `golf_reference_tests/` | tests of `golf` through its public API                           |
| `bindings/`             | the Python and JavaScript bindings                               |
| `golf_live/`            | the `golf` command, its Python worker and the design-once plugin |
| `golf_simulation/`      | assembly and mechanism simulation                                |
| `cinema_js/`            | Cinema JS, the web viewer                                        |
| `build/`, `nix/`        | the Buck2 build and the Nix development shell                    |
| `docs/agent-guide/`     | a page that tells what agents can do with golf                   |

## Network use

golf has no telemetry, analytics or crash reporting. The kernel crates, `golf_py`, `golf_js` and
`golf_simulation` make no network requests. The `golf` command makes these:

- **Update check.** `golf context` asks whether a newer golf is out on its release channel: one GET
  request to `pypi.org` for full, the beta plugin's `golf.json` for beta, or
  `github.com/designonce/golf-live` for branch builds. It sends no identifiers. The answer is kept
  for 24 hours, so golf asks at most once a day. Set `GOLF_NO_UPDATE_CHECK=1` to turn the check off.
- **ChatGPT Sites.** golf sends model data and progress to a ChatGPT Site only after you connect one
  with `golf live site-connect`, and only to the Site you give.
- **Installs.** Installing golf, and `golf init`, download full and beta packages from PyPI. Branch
  releases download from `designonce/golf-live` on GitHub. For a branch channel, `golf init` writes
  the package index `https://designonce.github.io/golf-live/branch-<name>/simple/` into the
  project's `pyproject.toml` and runs `uv sync`. Beta and full use normal PyPI resolution.

The live page is served on `127.0.0.1` only.

The [Privacy Policy](PRIVACY.md) and [Terms of Use](TERMS.md) cover the repository, golf tools,
plugins, and skills.

## Reporting problems

Report bugs and ask for features in
[GitHub issues](https://github.com/designonce/DesignOnce/issues). For a security problem, follow
[SECURITY.md](SECURITY.md); do not open a public issue.

## Acknowledgements

golf has an optional Python layer, `golf_py.compat`, that uses the class and function names of
[build123d](https://github.com/gumyr/build123d) (Apache-2.0, the build123d contributors), so a
build123d script runs on golf by changing its import. golf contains no build123d code.

During development, golf's results are compared with build123d running on
[Open CASCADE Technology](https://dev.opencascade.org/) (LGPL-2.1 with an exception, Open Cascade
SAS), in `golf/comparisons/`. Where golf follows the same conventions, such as where a helix starts
or where a spline's knots go, it was written from their documented and observed behaviour; golf
contains no Open CASCADE code.

[agentcad](https://github.com/jdilla1277/agentcad) (Apache-2.0) showed how an agent can work with a
CAD kernel through scripts, screenshots and checks. `golf_live` follows that way of working and
contains none of agentcad's code.

## Trademarks

Claude is a trademark of Anthropic. ChatGPT and Codex are trademarks of OpenAI. Parasolid, Solid
Edge and NX are trademarks of Siemens. SolidWorks is a trademark of Dassault Systèmes. Other names
are trademarks of their owners. golf is not affiliated with or endorsed by any of them.

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) or
  <https://www.apache.org/licenses/LICENSE-2.0>)
- MIT license ([LICENSE-MIT](LICENSE-MIT) or <https://opensource.org/licenses/MIT>)

at your option. See also [NOTICE](NOTICE).

The build downloads boolmesh, which is under the Mozilla Public License 2.0, from crates.io as
[golf_boolmesh](https://crates.io/crates/golf_boolmesh): boolmesh with the changes of
[komietty/boolmesh#21](https://github.com/komietty/boolmesh/pull/21), until a boolmesh release has
them.

### Contribution

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in the
work by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any
additional terms or conditions.
