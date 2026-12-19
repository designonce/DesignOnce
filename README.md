[![Golf by DesignOnce · Jet engine cutaway](docs/brand/github-v1.png)](https://www.designonce.ai/golf/)

# Golf · Open-source CAD

**Computer, design me a jet engine.** Or start with four holes in a plate. In Golf, a part can be a
Python function. Change a dimension, inspect the result in 3D and export a STEP file. Keep the
design in Git alongside your firmware and code.

[Golf website](https://www.designonce.ai/golf/) · [Python](#with-python) ·
[All tools](#choose-a-tool) · [Contribute](CONTRIBUTING.md) ·
[DesignOnce](https://www.designonce.ai/)

## Build your first part

### With Claude or Codex

Install the design-once plugin in your coding agent. Use the commands for your app.

**Claude Code**

```sh
claude plugin marketplace add designonce/DesignOnce
claude plugin install design-once@design-once
```

**Codex CLI**

```sh
codex plugin marketplace add designonce/DesignOnce
codex plugin add design-once@design-once
```

For other apps, see the [plugin setup guide](golf_live/release/marketplace-README.md). On your
computer, the plugin asks before it installs Golf. Try this prompt.

> Make a 100 × 60 × 5 mm mounting plate with a 6 mm hole in each corner. Put the hole centers 10 mm
> from both edges. Show me the result.

### With Python

You need Git, [uv](https://docs.astral.sh/uv/) and Python 3.11+ on a
[supported platform](#platform-support). Install the `golf` command and create a project named
`plate`.

```sh
uv tool install design-once
golf init --directory plate
cd plate
```

In `src/plate/model.py`, keep the imports and the starter class `Stand`. Replace only the `build`
function. All dimensions are in millimeters.

```python
def build(radius=3):
    plate = golf_py.Part.cuboid(100, 60, 5)
    for x in (-40, 40):
        for y in (-20, 20):
            center = golf_py.Location.translation(x, y, 0)
            plate.cut(golf_py.Part.cylinder(radius, 10, center))
    return Stand(plate, "aluminium")
```

Build the plate and open it in your browser. Then export the model to `build/exports/`.

```sh
golf build
golf live open
golf export step
```

The browser shows a plate with four 6 mm holes. Need larger holes? Build a version with 8 mm holes
in a separate folder.

```sh
golf build --param radius=4 --out build/plate-8mm
golf export step --model build/plate-8mm --out build/exports/plate-8mm.step
```

## Choose a tool

Golf uses a Rust CAD kernel. It represents solids with exact curves and surfaces joined into faces,
edges and bodies (boundary representation, or B-rep). Golf reads and writes STEP files. It also
reads Parasolid XT and the Parasolid data in SolidWorks, Solid Edge and NX files.

Golf is early software. Its APIs change often.

[![PyPI](https://img.shields.io/pypi/v/design-once.svg)](https://pypi.org/project/design-once/)
[![npm golf-js](https://img.shields.io/npm/v/@design-once/golf-js.svg?label=npm%20golf-js)](https://www.npmjs.com/package/@design-once/golf-js)
[![npm cinema-js](https://img.shields.io/npm/v/@design-once/cinema-js.svg?label=npm%20cinema-js)](https://www.npmjs.com/package/@design-once/cinema-js)

| I want to                                                                                     | Start here                                                                                             |
| --------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------ |
| Build, render or compare parts                                                                | [Golf CLI](golf_live/README.md)                                                                        |
| Write Python models or run compatible [build123d](https://github.com/gumyr/build123d) scripts | [Python bindings](bindings/python/golf_py/README.md)                                                   |
| Create geometry in the browser                                                                | [Golf JS](https://www.npmjs.com/package/@design-once/golf-js) · [API](bindings/wasm/golf_js/README.md) |
| Put an interactive model on a web page                                                        | [Cinema JS](https://www.npmjs.com/package/@design-once/cinema-js) · [API](cinema_js/README.md)         |
| Simulate mechanisms and check assembly steps                                                  | [Golf simulation](golf_simulation/README.md)                                                           |
| Use the kernel directly                                                                       | [Rust crate](golf/README.md)                                                                           |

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

## Building this repository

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
| `golf/comparisons/`     | checks of Golf's results against build123d on Open CASCADE       |
| `golf_reference_tests/` | tests of `golf` through its public API                           |
| `bindings/`             | the Python and JavaScript bindings                               |
| `golf_live/`            | the `golf` command, its Python worker and the design-once plugin |
| `golf_simulation/`      | assembly and mechanism simulation                                |
| `cinema_js/`            | Cinema JS, the web viewer                                        |
| `build/`, `nix/`        | the Buck2 build and the Nix development shell                    |
| `docs/agent-guide/`     | a page that tells what agents can do with Golf                   |

## Network use

Golf has no telemetry, analytics or crash reporting. The kernel crates, `golf_py`, `golf_js` and
`golf_simulation` make no network requests. The `golf` command makes these:

- **Update check.** `golf context` asks whether a newer version of Golf is out on its release
  channel: one GET request to `pypi.org` for full, the beta plugin's `golf.json` for beta, or
  `github.com/designonce/golf-live` for branch builds. It sends no identifiers. The answer is kept
  for 24 hours, so Golf asks at most once a day. Set `GOLF_NO_UPDATE_CHECK=1` to turn the check off.
- **ChatGPT Sites.** Golf sends model data and progress to a ChatGPT Site only after you connect one
  with `golf live site-connect`, and only to the Site you give.
- **Installs.** Installing Golf, and `golf init`, download full and beta packages from PyPI. Branch
  releases download from `designonce/golf-live` on GitHub. For a branch channel, `golf init` writes
  the package index `https://designonce.github.io/golf-live/branch-<name>/simple/` into the
  project's `pyproject.toml` and runs `uv sync`. Beta and full use normal PyPI resolution.

The live page is served on `127.0.0.1` only.

The [Privacy Policy](PRIVACY.md) and [Terms of Use](TERMS.md) cover the repository, Golf tools,
plugins, and skills.

## Reporting problems

Report bugs and ask for features in
[GitHub issues](https://github.com/designonce/DesignOnce/issues). For a security problem, follow
[SECURITY.md](SECURITY.md); do not open a public issue.

## Trademarks

Claude is a trademark of Anthropic. ChatGPT and Codex are trademarks of OpenAI. Parasolid, Solid
Edge and NX are trademarks of Siemens. SolidWorks is a trademark of Dassault Systèmes. Other names
are trademarks of their owners. Golf is not affiliated with or endorsed by any of them.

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
