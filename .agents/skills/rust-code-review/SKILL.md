---
name: rust-code-review
description: Reviews Rust changes in ten checks, each reported OK / FIX / N/A, and the short review of one's own diff before finishing work. Load when asked to review a Rust change, branch or PR, or before finishing a change; load /rust-style first.
---

# Rust Code Review

Two reviews: the [full review](#the-full-review) when someone asks for one, and the
[review of your own diff](#reviewing-your-own-diff-before-finishing) before you finish any change.
Load `/rust-style` first: it holds the rules both apply.

______________________________________________________________________

## Reviewing your own diff before finishing

Before saying a change is done, read its whole diff (`git diff`, and `git diff --cached`) as a
reviewer would. Look for:

| Look for                    | Examples                                                                                     |
| --------------------------- | -------------------------------------------------------------------------------------------- |
| Skill violations            | `.unwrap()`, a suppressed lint, a range on an exact result, a bare float bound, an inline `.sort_by` closure inside a generic fn or on `f64` |
| Epsilons                    | a new threshold that is not one of the five kinds in `rust-style`'s epsilons.md              |
| Dead code                   | a helper nothing calls since the change, an import only an earlier version used              |
| Leftovers                   | timers, counters, `eprintln!`, temporary prints, `dev_*` tests, a file reverted only in part |
| Docs that drifted           | a `CONTRACT.md` or a doc comment that no longer says what the code does                      |
| References outside the code | a plan, an issue list, a step number or a branch named in a comment                          |
| Lines rustfmt leaves alone  | doc comments and strings past 100 columns                                                    |

Run [check 10](#10-golf-guidance-and-starter-projects) even when the diff contains no docs. Fix what
you find. Then say, in your reply, what you fixed, or that nothing needed changing.

______________________________________________________________________

## The full review

Ten checks. Run all of them on the diff and report `OK`, `FIX: <file:line> <one line>` or `N/A` for
each. Then list the proposed fixes and ask which to apply. How fixes are committed is the
developer's decision.

Run it only when asked: it is ten passes over the diff, too heavy for every change.

### 1. `/rust-style`

Apply every rule in `/rust-style` to the diff. Where this skill and `/rust-style` disagree,
`/rust-style` is right; fix this skill.

### 2. The crate's own patterns

Match the surrounding crate, not generic Rust. Open three peer files in the same crate before
flagging:

- module layout, and whether related logic is split across files the same way;
- imports (`use foo::Bar` against `use foo;` then `foo::Bar`);
- the error type: a crate of `thiserror` enums gets no `anyhow::Error`, and the reverse;
- names (`build_*`, `make_*`, `new_*`, as the peers have them);
- where trait impls go.

### 3. Duplicated functionality

- **Within the change:** the same logic written twice, as a closure here and a function there.
  Extract it to one place.
- **Against the crate:** `rg` the crate for the operation; use the helper that exists.
- **Against a dependency:** a kernel crate the code already depends on (`golf_spaces`, `golf_bvh`,
  `golf_core`'s `nurbs` and `geometry`) often has the helper. Use it, or add a general one there
  (see [Adding to a dependency](#adding-to-a-dependency)).

### 4. Named constants in production code

Every literal in production code used as a threshold, a tolerance, a share of a tolerance, a count
of steps or an `assert!` target is `0`, `1` or `-1` as a bound or identity, a standard constant
(`PI`, `TAU`), or a named `const` whose doc says what it is. Tests may write simple values inline;
see [tests.md](../rust-style/tests.md#simple-values-inline-others-as-named-consts).

```rust
// WRONG
if gap > 0.1 * tolerance { ... }

// CORRECT
/// The share of a tolerance a collapse to a simpler kind may use.
const COLLAPSE_SHARE: f64 = 0.1;
if gap > COLLAPSE_SHARE * tolerance { ... }
```

### 5. `for` loops that should be iterators

`for` is right for `?` across several statements, `break` with state, and chunked work. Otherwise:

| `for` pattern                                 | Iterator                                           |
| --------------------------------------------- | -------------------------------------------------- |
| Build a `Vec`, `HashMap` or `HashSet` by push | `.collect()`                                       |
| Keep items that pass a test                   | `.filter(...).collect()`                           |
| Sum, count or find the first match            | `.sum()`, `.count()`, `.find(...)`                 |
| Group into `HashMap<K, Vec<V>>`               | `.into_group_map_by(...)` or `.fold`               |
| Consecutive pairs                             | `.tuple_windows()`, `.circular_tuple_windows()`    |
| Index two arrays by one counter               | `.zip(...)`, with `.enumerate()` for the index     |
| Fail fast with `?`                            | `.collect::<Result<Vec<_>, _>>()`, `.try_for_each` |

### 6. The fix is at the source

The change fixes the cause, not its effect downstream:

- a producer gives a wrong value and the change filters it in the consumer: fix the producer;
- a field has the wrong type and the change casts at every use: change the field;
- a test fails and the change loosens its bound or filters what it measures: fix the code, or show
  that the expected value was wrong;
- a function returns `Err` and the change adds `Err(_) => <another method>`: find why it fails. Only
  fallbacks the change adds are flagged;
- a refactor adds a wrapper, adapter, conversion or forwarding layer so that an upstream type or
  function with many callers stays as it is: change it upstream and update the callers;
- a bug fix adds special cases, retries, extra passes or a matching step downstream of the code
  that produced the bad input (a mesh fault handled in the mesher when the sampling is wrong):
  fix the code that produced it.

For each new branch, wrapper or helper the diff adds, ask which upstream fault it works around. If
one exists, flag it with the upstream fix, even when the fix is larger.

A fix that touches many files or rewrites a hot function is still the fix, provided the tests, the
comparisons and the sweeps confirm it. "It unblocks shipping" and "it keeps the blast radius small"
are not reasons to patch downstream.

### 7. Tests

Run the [test review](../rust-style/tests.md#test-review-before-a-pr): gaps, pointless tests, wrong
assertions, `dev_*` tests left, wrong tier. In particular:

- a result with one correct value is asserted exactly;
- a contract that is a bound is asserted as that bound;
- a float against its closed form is within a named rounding constant;
- a bug found on a corpus file has a small synthetic test where it was fixed, checked to fail
  without the fix;
- no test sleeps or waits out a real timer: the rule takes the time and is unit-tested; end-to-end
  tests use gates, short test-only limits and polling;
- a faster or cached path is compared with the old one, and a changed results file is explained.

### 8. Doc comments state only the contract

For every `///` the diff adds or changes, and every `//` past one line (rules and examples in
[`/rust-style` § Documentation](../rust-style/SKILL.md#documentation) and
[docs.md](../rust-style/docs.md)). This check only ever removes text:

1. Hide the doc and read the name, signature and body. If you can say what the caller gets, the doc
   goes.
2. Delete each sentence that walks the body's steps, names a caller, names a part, file, bug or
   measurement, or describes an earlier version. If nothing is left, the doc goes.
3. What is left is one or two literal sentences, simple present and active, 25 words each at most.

Report a count:
`FIX: 4 of 7 new docs delete entirely; 2 lose narrative lines (mod.rs:812, mod.rs:1104)`. If step 2
removes the record of a real regression, propose the test that should hold it, and name the part
there.

### 9. Epsilons

Check 4 asks that a threshold has a name; this check asks whether its value is right. For every
float comparison the diff adds or changes, name its kind from
[epsilons.md](../rust-style/epsilons.md#pick-the-kind-first) and flag:

- a fixed absolute value for a length, a determinant or a direction (`1e-9`, `k * f64::EPSILON`,
  `f64::MIN_POSITIVE` on a computed value) where a rounding bound of the operands' size belongs;
- a rounding bound sized from the result, or from the wrong frame, instead of from the operands;
- a solver stop not derived from what the result's reader needs, or a solver that returns its last
  iterate when it misses that need;
- a construction that decides with a tolerance or a body-wide value instead of precision, or a query
  that ignores the caller's epsilon;
- a guard added to a formula that cancels (`a * b - c * c`, world coordinates near tangency) where
  the formula should be rewritten;
- a fact decided at two sites with two different computations;
- a new bound with no test on each side of it, and none far from the origin.

```
Check 9 (epsilons): FIX: `near` (meet.rs:212) is 1e-9 on a distance between points of size up to
  1e3; use rounding::of(size_of(..)) and test it at a translation of 1e6.
```

### 10. Golf guidance and starter projects

Use [the shared checklist](../../../AGENTS.md#golf-guidance-and-starter-projects). Review the
affected files even if absent from the diff. Could an agent discover the new capability, follow the
shipped example and run a newly initialized project? Report `FIX` with the missing or stale
instruction or template and its location. For `OK`, name what was checked. For `N/A`, explain why
the change leaves agent workflows unchanged.

______________________________________________________________________

## Adding to a dependency

Adding a method to a kernel crate the change depends on is right when it is general: a `try_*` or
`_or_else` form of an existing method, an `into_*` form beside a borrowing one, a pattern with trait
bounds the caller should not spell out, or a lookup the caller would otherwise write as several
statements. A method that only wraps one iterator chain under a new name is not.

______________________________________________________________________

## Report

```
Check 1 (/rust-style): OK
Check 2 (crate patterns): OK
Check 3 (duplicated functionality):
  FIX: `count_crossings` (split.rs:325) repeats `crossings` (mod.rs:298).
Check 4 (named constants): OK
Check 5 (for loops): N/A
Check 6 (fix at the source): OK
Check 7 (tests): FIX: the new branch for touching inputs has no test (split.rs:444).
Check 8 (doc comments): FIX: 2 of 3 new docs delete entirely (mod.rs:812, mod.rs:940).
Check 9 (epsilons): OK
Check 10 (Golf guidance and starter projects): OK (CAD skill, guide and both init examples checked).

Proposed fixes:
  1. Use `crossings` in `count_crossings`.
  2. Add a contract test of two inputs that touch.
  3. Delete the two docs.

Apply?
```

## Reasons to refuse

| "But..."                                   | The answer                                                                |
| ------------------------------------------ | ------------------------------------------------------------------------- |
| "It's only used in two places"             | Two is enough. Extract it.                                                |
| "The threshold is obvious from context"    | The reader does not have your context. Name it.                           |
| "The `Err` branch never happens"           | Then it is not a branch: change the API, or `unreachable!` with a reason. |
| "Fixing the source is too invasive"        | Size is not the test. If the fix is right and the checks agree, do it.    |
| "I'll fix it in a follow-up"               | Raise it now. A follow-up is often not done.                              |
| "The doc is long but accurate"             | The length is the defect.                                                 |
| "The part name records why the code is so" | That is a test. Docs carry no part names.                                 |
| "`1e-9` has always worked"                 | At the sizes tested. Far from the origin it decides on rounding noise.    |
| "The tests pass with this epsilon"         | Then find the missing term of the bound; do not tune the constant.                             |
| "The sleep is only a few seconds"          | Seconds add up over a suite, and CI load stretches them into failures. Make the time an input. |
