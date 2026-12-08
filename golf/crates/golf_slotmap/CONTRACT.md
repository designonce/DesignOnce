# golf_slotmap contract

- A new map gives its first key index 1 and version 1. Its `Display` is `1v1` and, for the kind
  `Face`, its `Debug` is `FaceKey(1v1)`.
- A key finds its value until the value is removed or the map is cleared. A map never gives the same
  key twice: an insertion reuses the most recently emptied slot with a new odd version, and a slot
  emptied at version `u32::MAX` is not used again.
- `try_map` and `map` keep every key, and the mapped map gives the same keys to later insertions as
  the original does. `try_map` returns the first error `map` returns.
- `to_bits` puts the version in the high 32 bits and the index in the low 32 bits; `from_bits` gives
  the key back, and `None` for a zero version. The null key finds nothing in any map.
- Keys are `Copy`, `Eq`, `Ord` and `Hash` for any `T`, and are ordered by index, then version.
  Iteration is in key order.
- A `SecondaryMap` finds a value only by the key it was stored under. Inserting under a newer key
  with the same index replaces the value; inserting under an older key, or a key with index
  `u32::MAX` such as the null key, does nothing and `entry` gives `None`. It holds room for every
  index up to the largest it was given, so it is for the keys a `SlotMap` gives. Versions are
  ordered monotonically, including gaps larger than half the version range; primary slots retire
  instead of wrapping. Removing an entry retains no version watermark. `Entry::replace` returns the
  displaced value even when it belonged to an older generation.
- Two maps of either kind are equal when they hold equal values under the same keys, and equal maps
  hash equally. Two equal `SlotMap`s may still give different keys to later insertions.
- With the `serde` feature, a key is written as `{index, version}`. A `SlotMap` is written as its
  slots and free list, and a map read back holds the same values under the same keys and gives the
  same keys to later insertions; reading fails for slots or a free list a map does not make. A
  `SecondaryMap` is written as `(key, value)` pairs in key order.
