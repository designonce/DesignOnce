# golf_spaces contract

- `rounding` bounds the error floating-point arithmetic adds: `of(size)` is `ROUNDING` (`1e-12`)
  times the size of the operands. `sign` gives a value's sign within its error, `Unknown` for a NaN
  value or an error that is not finite, and keeps the sign of an infinite value. `place` tells where
  a parameter lies against a range, to the rounding of the range's size; `snap` and `snap_range`
  move values to targets within rounding and refuse a snap to either of two targets or one that
  leaves a range empty. `stop` is a solver's stop: `SOLVER_SHARE` of its reader's need, never below
  `SOLVER_FLOOR` of the values' size.
- `is_rigid` checks that a 3D placement has a finite translation and a finite unit rotation.
- The raw pose aliases accept arbitrary components. `Rigid::new` accepts a finite translation and a
  rotation within the unit tolerance, then normalizes the rotation. `compose` and `inverse` return
  `PlacementError::Overflow` when the translation exceeds the finite range. A product rotation
  outside the unit tolerance gives `PlacementError::Invalid`. Applying a checked placement to a
  point or vector is infallible.
- `rotation_distance` gives the unsigned angle between normalized rotations in radians,
  independently of quaternion sign.
- A typed `Isometry<A, B>` maps points and vectors of `A` to `B`; composing `Isometry<B, C>` with
  `Isometry<A, B>` gives the same results as applying them in turn, up to rounding; `inverse` undoes
  it. The space-typed `from_raw` and `from_parts` check their input. Space-typed `compose` and
  `inverse` return the same errors as `Rigid`.
- `Point - Point` is a `Vector` of the same space; `Point + Vector` is a `Point`.
- Errors add their bounds. A sum is proven only when every part is proven. `Error::ZERO` is proven.
- `Error::max` is the worst of two values' errors: the larger bound, proven only if both are. A NaN
  bound gives a NaN bound that is not proven.
- `Toleranced::map` keeps the error; `with_added` adds to it.
- A `Tolerance` is `Default`, which `resolve` turns into the larger of an operation's base tolerance
  and the rounding of the model's size, or a given distance. `Tolerance::given`, the conversion from
  `f64` and `IntoTolerance` refuse a distance that is not finite and above zero (zero, negative,
  NaN, infinite) with `ToleranceError`.
- `along_segment` and `segment_distance` give the point of a segment nearest a point, as a fraction
  along it, and the distance to it; `segments_nearest` gives the nearest points of two segments, as
  fractions along each, and the distance between them; in any number of dimensions, and to rounding
  for segments crossing at however small an angle.
- A `Toleranced` carries a `Record` of the approximations and repairs behind it: each `Event` says
  what was done, the error asked for and the error reached, proven or estimated. A repair that
  introduces no error is recorded with a zero error. `map`, `as_ref` and clones keep the record;
  `zip` adds the two errors and joins the records, listing an event both share once. The error is
  composed on its own, never from the events, so no error is counted twice.
- `real` holds `sin`, `cos`, `sin_cos`, `tan`, `asin`, `acos`, `atan`, `atan2`, `hypot`, `exp2` and
  `log2` of `f64`, from the `libm` crate on every target, so a native and a wasm32 build give the
  same bits where the system libraries round differently. `real::rotation2` and `real::rotation3`
  build rotations from these `sin` and `cos`, and `real::angle2` reads the angle of a `Rotation2`.
- `quadrature::GaussLegendre` is the Gauss–Legendre rule of a given degree, with nodes from
  `real::cos`. It integrates a polynomial of degree `2 * degree - 1` exactly, up to rounding.
  `quadrature::doubling_rule(k)` is the rule of degree `8 << k` for `k` below 8, built once and
  shared, and `None` from `k = 8`.
