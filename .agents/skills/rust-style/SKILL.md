---
name: rust-style
description: Rust code style for this codebase. Iterator idioms, error handling (thiserror/anyhow, no String errors), .unwrap rules, Result-loss anti-patterns, the Buck2/Clippy workflow, and test rules. Load before writing any Rust code or `#[test]` function; load /rust-code-review to review a change.
---

# Rust Code Style Guide

Rust style conventions. Code snippets below are illustrative, not references to existing types.

For running tests (`-unittest`, `test-<file>` and `example-<file>` targets), the test tiers, how to
assert, `dev_*` tests and the test review before a PR, see [tests.md](tests.md).

**A result with one correct value is asserted exactly, never with a range.** `assert!(x <= n)`,
`>= n` or `len() < k` on such a result proves nothing and hides non-determinism. The only bounds in
an assertion are a contract that is itself a bound (within the chord tolerance) and a float against
its closed form within a named rounding constant. See [tests.md](tests.md#writing-a-test).

**Never lock bad behaviour or current limitations into a contract.** Do not write contract tests
that assert failures or missing capability. When a fix removes a bug or limitation an existing
contract test asserts, update the contract and test instead of preserving the old bad behaviour. See
[tests.md](tests.md#contracts-promise-good-behaviour-not-bugs-or-limitations).

**No float comparison without a reason for its bound.** Each one decides with a rounding bound from
`golf_spaces::rounding`, a solver stop from what its reader needs, a caller's epsilon or a record's
precision, a named design value, or exactly. Read [epsilons.md](epsilons.md) before writing or
changing a comparison against an epsilon, a tolerance or zero.

**Tests never wait for real time.** No sleep to let something happen, and no waiting out a product
timer, timeout or idle limit. Pass the time to the rule (as `Calls::tick(now)` in `golf_live`'s
`live/calls.rs`) and unit-test it; drive end-to-end tests with gates, short test-only limits and
polling. See [tests.md](tests.md#tests-never-wait-for-real-time).

**Fix the cause where it is, however many callers that changes.** A small blast radius is never a
reason to choose a lesser design.

- A refactor that could add a wrapper or change the upstream type or function changes it upstream
  and updates every caller. Wrappers added to avoid call-site edits pile up.
- A bug that shows downstream is fixed where it starts. Example: a mesh fault caused by poor
  sampling in some case is fixed in the sampling, not by extra handling in the mesher.
- An option that changes results in their last bits, renames a type in many files or moves tests is
  still the right one when it is the better design. Name the tests that see the change.

______________________________________________________________________

## Documentation

**The default is no doc.** Write a `///` only when a reader with passing knowledge of the module
cannot get the answer from the name, the signature and the body. Most items don't need one, and
deleting a doc is a normal review outcome.

**Public items of published crates are the exception:** every one gets a doc. Read
[api-docs.md](api-docs.md) before writing docs in a crate with `cargo_publish = True`.

`///` docs go on the smallest item that owns the detail — field, helper fn, enum variant — never
aggregated at the parent. Inline `//` comments follow the global default: write none unless the
*why* is non-obvious.

Every rule below with the rejected version beside its fix: [docs.md](docs.md).

### Write the contract, nothing else

A doc says what the caller gets. These four classes never appear in one:

| Never document                                     | Where it goes instead                                |
| -------------------------------------------------- | ---------------------------------------------------- |
| How the body works or the step order               | Code, or an inline comment for non-obvious reasoning |
| Who calls it or what one caller needs              | Search the code with `rg`                            |
| A specific fixture, bug report, or measured result | A regression test with the input and expected result |
| An earlier version or why it changed               | A regression test if needed; otherwise Git history   |

Litmus test: if deleting a call site, renaming a fixture, or rewriting the body would force a doc
edit, the doc was wrong.

Exception: an invariant the caller must uphold is part of the contract — keep it.

### Keep it short and literal

- One or two sentences. The reader is skimming on the way to the code, and an unnecessary line makes
  the necessary ones less likely to be read.
- Simple present, active voice, 25 words per sentence at most.
- No metaphor, personification or suspense. State the result and its condition directly, such as
  "Returns `None` when the input is empty."

### Structure instead of a doc

- Struct: one line names the type; each invariant sits on the field it constrains.
- Nested fns: the parent states what the caller gets, each helper owns its own detail. The parent
  gets no step-by-step outline of its helpers.
- If a doc exists to explain where an item sits, move the item — a helper called once goes private
  directly under its caller, an operation on one struct becomes a method on it. See
  [§ Short helpers](#short-helpers).

______________________________________________________________________

## Short helpers

A 1–5 line helper has to earn its name. Both of these need to hold:

1. It hangs off a type as a method (discoverable via autocomplete on a value).
2. It collapses real friction — nested-field access, an awkward lookup, a type-system detail the
   caller shouldn't see.

A free function that just forwards, reorders args, or supplies a default fails both. Inline it.

### Helpers that do not justify a separate function

- A forwarding wrapper that requires the caller to supply the same arguments as the underlying
  function adds no useful abstraction. Call that function directly.
- A wrapper that only reorders arguments is unnecessary in normal code, including FFI and trait
  implementations.
- Splitting one operation into several private helpers, each called once with the same arguments,
  adds navigation without reuse. Inline those helpers unless each has a clear independent purpose.

A helper earns its place when it has a clean signature and either gets reused or represents an
independent operation. Named comparator `fn`s for sorting (see [§ Sorting](#sorting)) are exempt
from this rule.

### A method that simplifies access

```rust
struct Table {
    rows: Vec<Vec<String>>,
    selected_row: usize,
}

impl Table {
    pub fn selected_cell(&self, column: usize) -> Option<&str> {
        self.rows.get(self.selected_row)?.get(column).map(String::as_str)
    }
}
```

The caller can retrieve a cell without repeating the selected-row lookup and bounds checks.

______________________________________________________________________

## Sorting

`slice::sort_by::<T, F>` monomorphizes `driftsort` (~6 KB at `-O3` in Wasm) for every `(T, F)` pair.
An inline closure inside a generic function inherits the outer type parameters and duplicates the
sort for every instantiation.

- Pass `f64::total_cmp` directly for `&mut [f64]`, not `|a, b| a.total_cmp(b)`. For descending
  order, call `sort_by(f64::total_cmp)` then `.reverse()`.
- Pass a named `fn` comparator instead of an inline closure whenever the comparator captures no
  local state — especially inside generic functions. Parameterize the comparator only by the sorted
  element type, not outer curve/surface generics.
- For capturing comparators inside generic functions, extract a helper parameterized only by what
  the closure uses.
- Use one sort variant (`.sort()` by default, not a mix of `.sort()` and `.sort_unstable()`) per
  element type `T`: at `-O3`, `ipnsort` is similar in size to `driftsort`, so mixing both pays
  twice.

______________________________________________________________________

## Iterators

Prefer iterator APIs over for loops wherever possible — `.collect()`, `.any()`, `.all()`, `.find()`,
`.fold()`, `.try_fold()`, `.try_for_each()`, `std::iter::chain`. `for` is the right choice only when
async, complex control flow (`break`/`continue` with context), chunked processing, or accumulating
across multiple collections demand explicit looping.

Prefer `itertools` where it simplifies iterator code, including `.collect_vec()`,
`.partition_result()`, and `.tuple_windows()`. Check the target's dependencies before using it; if
it is missing, follow [rust-deps](../rust-deps/SKILL.md) to add it.

### Grouping into a HashMap — fold, don't set-and-mutate

```rust
let by_pair = items.iter().fold(
    HashMap::<(KeyA, KeyB), Vec<_>>::new(),
    |mut map, item| {
        map.entry((item.key_a, item.key_b)).or_default().push(item);
        map
    },
);
```

### Fallible iteration

```rust
items.iter().try_for_each(|x| writer.write(x))?;
items.iter().try_fold(0u64, |acc, x| Ok::<_, MyError>(acc + x.size()?))?;
```

### Chunked processing — `for` is fine here

```rust
for tri in indices.chunks(3) {
    if tri.len() < 3 {
        normals.push([0.0, 1.0, 0.0]);
        continue;
    }
    // multi-step computation using tri[0], tri[1], tri[2]
}
```

______________________________________________________________________

## Never lose a `Result`

`.flat_map`/`.flatten` over an iterator of `Result`s **silently discards every `Err`.** Use
`.collect::<Result<Vec<_>, _>>()` to bubble the first failure, or `itertools::partition_result` when
you need both halves.

```rust
// WRONG — every parse error vanishes
let values: Vec<u32> = strings.iter().flat_map(|s| s.parse()).collect();

// CORRECT
let values: Vec<u32> = strings.iter().map(|s| s.parse()).collect::<Result<_, _>>()?;
```

Never ignore a `Result` by dropping it silently. Write `let _ = ...` if the discard is intentional,
so the intent is on the page.

______________________________________________________________________

## Error types

Pick in this order:

1. **Match surrounding code.** Don't introduce a second error type in the same module.
2. **`#[derive(thiserror::Error)]` enum** for small modules with enumerable failure modes — callers
   can pattern-match the variants.
3. **`anyhow::Error`** when you want `.context("...")` chains for traceable causes — top-level
   binaries, glue code, places where the error type doesn't matter to callers.

Check the target's dependencies before using `thiserror` or `anyhow`; add missing dependencies
through [rust-deps](../rust-deps/SKILL.md).

**Never use `String` or `&str` as an error type.** It throws away structure and breaks `.context()`
chaining.

```rust
#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    #[error("failed to load file from {path:?}")]
    Load { path: PathBuf },
    #[error("missing required field: {0}")]
    MissingField(&'static str),
}
```

______________________________________________________________________

## `.unwrap()` / `.expect()`

Never write `.unwrap()`. Bare unwraps panic with no context.

- **Tests:** `.expect("what does a panic here mean?")` — describe what the panic indicates, not what
  the value is.
- **Non-test code:** use `?`, `.ok_or_else()`, or `match`. Don't reach for `.expect()` to silence a
  `Result`/`Option` you could propagate.
- **Infallible unwrap that materially simplifies the code:** confirm with the user first. If
  approved, write `.expect("if a panic happens here what assumption was violated")` — name the
  invariant.

```rust
assert!(!items.is_empty());
let last = items.last_mut().expect("non-empty by assert above");
```

______________________________________________________________________

## Clippy & format

Run `buck2 run fmt` and scoped Clippy checks with
`bargo check <cell>//dir: --json=true --use-clippy=true`. Keep fixes scoped to the work; don't
change unrelated crates.

### Clippy warnings that won't cleanly fix

Ask the user before suppressing a warning. Present the applicable options:

1. **Fix the code** — preferred; describe the fix.
2. **`#[allow(...)]` on the item** — one function/struct/impl.
3. **`#![allow(...)]` on the module** — at file top.
4. **Crate-wide** in `lib.rs`/`main.rs` — only when the lint is structurally inapplicable.

> For a `result_large_err` warning, explain whether the error can be reduced in size and which
> suppression scope would be needed if the code remains unchanged.
