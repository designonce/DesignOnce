# Repository checks

Run scoped compiler checks and repository linting together:

```sh
bargo check oss//path/to/crate: --json=true --use-clippy=true
bargo lint
```

`bargo lint` checks the whole checkout, from any working directory. It changes no source files,
reports every failing check, and exits nonzero if any check fails. `bargo chores`, including
`--check` and `--fix`, runs the same checks. These checks require manual fixes.

| Check                  | Validates                                                                               |
| ---------------------- | --------------------------------------------------------------------------------------- |
| `api_documentation`    | The modelling API guide covers script declarations and uses instance methods on values. |
| `binding_declarations` | The Python stub is current and agrees with the generated JavaScript declarations.       |
| `test_targets`         | Unit-test settings are current; duplicate Rust test declarations produce warnings.      |

Run one check with, for example, `bargo lint api_documentation`. The binding check builds the WASM
package because wasm-bindgen produces the authoritative TypeScript declarations. It does not execute
the Python or JavaScript modelling API; runtime parity remains a test.

On pull requests the exported repository checks declarations through
`oss//bindings/parity:test-binding-declarations`. Buck selects it when its inputs change and shares
the Node package with the runtime parity test. The private checkout also runs the lint for changes
outside public product sources. Local chores and pushes keep the lint.

Both repositories register checks in `[ainc_lints]` in `build/shared.buckconfig` (under `oss/` in
the private repository). Keep validators with the code they validate. Unit tests exercise their
parsers and rules on fixtures; checkout validation belongs in these commands.

`bargo chores` also maintains empty Rust unit-test harnesses. It writes `unittest = False` with a
`# bargo: no unit tests` marker when the declared sources contain no tests, and removes that setting
when tests appear. Unknown macros, custom attributes, generated Rust and conditional source lists
retain the harness. Explicit settings without the marker remain manual overrides. `--check` reports
out-of-date settings without changing them.

The shared CI test runner resolves aliases and selects each destination once, warning when aliases
repeat a selected test. It preserves aliases with distinct configuration modifiers. Rust test rules
with the same sources, features and environment also produce a lint warning, even when their
dependency lists differ; review whether those differences justify the extra test. Native/wasm runner
inputs are excluded from that comparison. Empty Rust test runs produce a runtime warning.
