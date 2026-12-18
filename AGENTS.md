# Agent Notes

## Language

Use plain language. Avoid inventing compound nouns, especially for concepts you have just pulled out
of thin air. Do not make use of metaphors to describe code. Phrases such as "load-bearing", code
being "pinned", "seams", etc are extremely discouraged. Find another way. This is a computer and we
work with code, not mixed metaphors. Do not try to impress the user with how much jargon you can
cram in a sentence. This is extremely tiring to wade through. Instead, try to be as clear as
possible.

## Skills

Skills are in `.agents/skills/`; `.claude/skills/` has relative symlinks to them. Read the relevant
`SKILL.md` before working in its scope. Read [golf-api](.agents/skills/golf-api/SKILL.md) before
changing the modelling API, bindings, assembly ownership, or model serialization. Never hide
references to parts.

## Golf guidance and starter projects

For every change to `golf_live/` or `cinema_js/`, and for changes anywhere that affect how agents
use Golf, check the sources below. Include new capabilities, changed defaults, limitations and
recovery steps even when the old instructions still work. **Update every affected source in the same
PR** without waiting for a separate request.

| Check                                                                            | Source                                                                                 |
| -------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------- |
| Installed plugin entry skills, references, examples and session instructions     | `golf_live/plugins/design-once/skills/`                                                |
| Installed full and beta plugin capabilities, commands, setup, examples and links | [Agent guide](docs/agent-guide/index.html)                                             |
| Project instructions, page components, review and spin starters                  | `golf_live/crates/golf_guidance/templates/` including `AGENTS.md`                      |
| Default and STEP projects, builders, analyses, tests and configuration           | `golf_live/worker/golf_live_worker/scaffold.py`                                        |
| Project homepage                                                                 | `cinema_js/examples/stage.html`                                                        |
| Site setup and diagnostic example                                                | `golf_live/crates/golf_live/src/site.rs` and `golf_live/crates/golf_live/src/setup.rs` |

- Before editing, read the relevant shipped instructions and follow the workflow from a new project.
  Check what an agent should do differently. Searching for old names alone misses new features.
- Edit the sources above. Changes to repository skills in `.agents/skills/` alone never reach plugin
  users. Verify changed examples and generated projects with the relevant named tests.
- Before finishing, report which skills, guide sections and templates changed or why each unaffected
  category needs no edit. Skip edits when usage and documented behaviour stay the same.

## Using Golf in this repository

The installed plugin supplies its skills before the first Golf command. Keep every agent entry route
consistent with `golf init`. For an approved ChatGPT Site, obtain the Site checkout first and
initialize the Golf project there.

- In this repository, run `tools/golf-live` in place of `golf`.
- The `golf` plugin skill is the entry point: show a supplied model on the renderer stage first.
  `design-once` manages installs and channel changes. CAD commands need no prior `golf setup`; use
  `golf setup --check` for optional diagnostics. Local Claude Code uses the live stage, remote
  Claude (app or Code) an artifact stage, and remote Codex a Site only after user approval. The full
  live UI and review/spin page starters are optional. Read plugin skills directly; `golf docs` is a
  lookup, not the required way to read guidance.

## Hard Rules

- Build and test with Buck2 on named targets. Cargo works too, for users without Buck, but the BUCK
  files are the source of truth.
- Start with changed targets' own, declared and package-local tests, plus known file readers. Name
  targets explicitly. Add named consumer tests for changed behaviour, API, serialization or linking;
  not every transitive dependent. Do not run `buck2 test` with `//...`, `oss//...` or directory
  `...` patterns, or repeat in release mode. Run named `cinema_local` targets without permission
  when a change touches what they test: Cinema JS's renderer, test driver, fixtures or goldens for
  its browser tests. Do not run them for upstream-only changes (shared crates, types, docs or
  unrelated code) where CPU tests cover the change. Run golf sweeps only when requested. Do not
  rerun passing tests without changed dependencies. CI runs the full suite with `-m test` excluding
  `cinema_local`. Report which `cinema_local` tests ran and why, and which were left; CI does not
  cover the excluded tests.
- Never edit generated files: `buck-out/`, per-crate `Cargo.toml` (`cargo_autogenerated = true`),
  anything under `third_party/rust/` but `fixups/` and `toplevel/Cargo.toml`, `Cargo.lock`,
  `.buckconfig.d/06-kmart-toolchains.ini`, `.buckconfig.d/07-kmart-windows.ini`.
- `third_party/rust/toplevel/Cargo.toml` depends on each third-party crate in `Cargo.toml`'s
  `[workspace.dependencies]`, so reindeer also makes targets for crates only dev-dependencies use.
  Add a crate there when you add it to `Cargo.toml`.
- BUCK files refer to code in this repo with `oss//` labels, never `//`: this code is developed in a
  private repo where it is the cell `oss//`, and is exported here. `oss` is another name for the
  root cell.
- Every source file starts with the MIT OR Apache-2.0 header; `tools/add_copyright_header.py` adds
  it.
- `buck2 run fmt` formats the repo; `buck2 run check -- --clippy` shows compiler, clippy and rustdoc
  warnings for every crate; any warning fails CI.
- `tools/ci.sh` runs everything CI runs; its `buck2 test -m test //...` is for CI, not per-change
  validation.
- golf has no long-term users. Change an API, its docs or a file format directly: give the format a
  new version and refuse older versions with a clear error. Do not keep code that reads, writes or
  converts a format or API nobody uses. Keep tests that the current format round-trips and refuses
  what it does not know.
- Never re-run a CI job to make a flaky test pass. A test that passes and fails on the same code is
  a failing test. If a change touches a test that CI finds flaky, or the code that the test checks,
  fix the cause in that change. A change must never make other developers re-run their pipelines.
- Run `bargo lint` alongside scoped crate checks: it checks API documentation, binding declarations
  and renderer architecture across the repository. `bargo chores` includes it.
- `bargo chores` runs all of the above and fixes what has only one fix (`--check` changes nothing;
  `--fix` also applies clippy and ruff suggestions).
- When adding CI pipeline checks, include the same checks in `bargo chores`.
- After changing a dependency, regenerate `third_party/rust/` with `reindeer buckify`, and each
  crate's `Cargo.toml` with `bargo gen -r`.

## Codebase Map

| Path                                        | What                                                                                                              |
| ------------------------------------------- | ----------------------------------------------------------------------------------------------------------------- |
| `golf/`                                     | crate `golf`: re-exports `golf_internal` (as `bevy` does `bevy_internal`)                                         |
| `golf/crates/`                              | the kernel's crates behind `golf`; see `golf/AGENTS.md`                                                           |
| `golf/comparisons/`                         | the kernel against OCCT through build123d, a benchmark and a profiler                                             |
| `bindings/`                                 | `golf_bind`, the bindings' descriptions, and `golf_bind_macro`, which writes them out                             |
| `bindings/python/`                          | `golf_py` (pyo3), the modelling API in Python, and `golf_py.compat`, build123d's names over it                    |
| `bindings/wasm/`                            | `golf_js` (wasm-bindgen), the modelling API in JavaScript                                                         |
| `golf_reference_tests/`                     | tests of `golf` written against its public API, as code outside the kernel uses it                                |
| `golf_live/`                                | `golf-live`, which runs golf scripts for an agent from the command line, with the live page and its Python worker |
| `golf_live/crates/golf_guidance/templates/` | page assets and the `AGENTS.md` section golf writes into projects                                                 |
| `golf_live/plugins/design-once/skills/`     | the plugin's skills and reference docs; also embedded in golf for `docs` and `init`                               |
| `golf_render/`                              | crate `golf_render`: PNG images of golf models, and the `look.json` Cinema JS also reads                          |
| `cinema_js/`                                | Cinema JS, the JavaScript viewer for golf models in web pages                                                     |
| `build/`                                    | Buck cells `prelude`, `toolchains`, `shim`; `ainc` (rules, `check`, `fmt`, `bargo`), `platforms`                  |
| `nix/`, `flake.nix`                         | the dev shell (`direnv allow`)                                                                                    |
| `tools/`                                    | copyright header and pyrefly scripts                                                                              |
| `third_party/`                              | third-party Rust crates, generated by reindeer from `Cargo.toml`                                                  |
