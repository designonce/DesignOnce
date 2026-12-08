# golf_slotmap

Maps that give a key for each value they store. `Key<T>` is a key for values of the kind `T`, which
can be any type, such as the type of the values or an empty `enum Face {}`; it needs no traits.
`SlotMap<T, V>` stores values and gives keys; `SecondaryMap<T, V>` stores more values under keys a
`SlotMap<T, _>` gave.

The `serde` feature writes and reads keys and both maps with serde.

`golf_slotmap` is part of [golf](https://crates.io/crates/golf), a CAD kernel written in Rust, and
has no other golf dependency. API documentation:
[docs.rs/golf_slotmap](https://docs.rs/golf_slotmap).

[CONTRACT.md](CONTRACT.md) lists what the crate promises; the tests in `tests/` check it.
