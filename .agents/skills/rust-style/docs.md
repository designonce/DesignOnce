# Doc comments — bad version beside its fix

Illustrative examples of the rules in [SKILL.md § Documentation](SKILL.md#documentation). These
snippets do not refer to existing repository types, fixtures, or bugs.

1. [Do not restate the signature](#1-do-not-restate-the-signature)
2. [State the contract directly](#2-state-the-contract-directly)
3. [Keep regression history in tests](#3-keep-regression-history-in-tests)
4. [Use a clearer name](#4-use-a-clearer-name)
5. [Omit lists of callers](#5-omit-lists-of-callers)
6. [Put invariants on fields](#6-put-invariants-on-fields)
7. [Document each function's contract](#7-document-each-functions-contract)

## 1. Do not restate the signature

```rust
// WRONG — repeats the name, signature, and body
/// Returns the entries as a slice.
pub fn entries(&self) -> &[String] {
    &self.entries
}

// CORRECT — no doc needed
pub fn entries(&self) -> &[String] {
    &self.entries
}
```

## 2. State the contract directly

```rust
// WRONG — implementation steps hide the behaviour the caller needs
/// Walks through the entries, comparing the current score with the best score.
/// Replaces the candidate whenever the score improves, leaving ties untouched.
fn best_index(scores: &[i32]) -> Option<usize> { /* ... */ }

// CORRECT — result, tie behaviour, and empty-input case
/// Returns the index of the highest score, preferring the first on ties.
/// Returns `None` for an empty slice.
fn best_index(scores: &[i32]) -> Option<usize> { /* ... */ }
```

Explain a non-obvious implementation step beside that step, only when the code does not explain it.

## 3. Keep regression history in tests

```rust
// WRONG — ties the contract to one fixture and an earlier implementation
/// Merges records. The old implementation lost two records in a regression fixture
/// because it stopped when timestamps matched.
fn merge_records(...) -> Vec<Record> { /* ... */ }

// CORRECT — describes the behaviour callers receive
/// Merges records in timestamp order, retaining records with equal timestamps.
fn merge_records(...) -> Vec<Record> { /* ... */ }
```

Put the regression input and exact expected result in a test. A fixture name, observed count, or
rejected implementation does not belong in the function's contract.

## 4. Use a clearer name

```rust
// WRONG — the comment exists only to explain an ambiguous name
/// Replaces every negative value with zero.
fn fix_values(values: &mut [i32]) { /* ... */ }

// CORRECT — the name states the operation
fn clamp_negative_values_to_zero(values: &mut [i32]) { /* ... */ }
```

Detailed explanations belong on the type or operation that requires them, rather than on a helper
whose name can state its purpose.

## 5. Omit lists of callers

```rust
// WRONG — changes whenever a caller changes
/// Shared by the command-line runner and the background worker.
pub struct JobQueue { /* ... */ }

// CORRECT — describes the contract
/// A bounded queue that returns jobs in insertion order.
pub struct JobQueue { /* ... */ }
```

Find callers with `rg`. Do not duplicate that list in documentation.

## 6. Put invariants on fields

```rust
// WRONG — repeats fields and collects their invariants on the parent
/// A lookup table with sorted keys and values, one value per key.
pub struct LookupTable {
    keys: Vec<u64>,
    values: Vec<String>,
}

// CORRECT — each invariant sits on the field it constrains
/// A lookup table indexed by numeric keys.
pub struct LookupTable {
    /// Sorted in ascending order.
    keys: Vec<u64>,
    /// One entry per key, in the same order.
    values: Vec<String>,
}
```

A field whose meaning is already clear from its name and type needs no comment.

## 7. Document each function's contract

```rust
// WRONG — the parent narrates calls to its helpers
/// Reads the file, splits it into entries, then rejects entries missing a required field.
fn load_entries(path: &Path) -> Result<Vec<Entry>, LoadError> { /* ... */ }

// CORRECT — the parent describes its result and failure cases
/// Loads entries from `path`.
/// Returns an error if the file cannot be read or an entry lacks a required field.
fn load_entries(path: &Path) -> Result<Vec<Entry>, LoadError> { /* ... */ }
```

If a helper needs a comment, describe that helper's own inputs, result, or preconditions there. Do
not repeat those details as a step-by-step outline on the parent.
