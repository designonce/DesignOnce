# Epsilons

How to choose and compute the bound a float comparison decides with. Read before writing or changing
any comparison against an epsilon, a tolerance or zero. Test assertions follow
[tests.md](tests.md#a-float-compared-with-a-closed-form-is-within-a-named-rounding-bound).

- [Pick the kind first](#pick-the-kind-first)
- [Never](#never)
- [Rounding bounds](#rounding-bounds)
- [Compute so the error stays small](#compute-so-the-error-stays-small)
- [Solver stops](#solver-stops)
- [Tolerances and precision](#tolerances-and-precision)
- [One fact, one computation](#one-fact-one-computation)
- [Tests](#tests)

## Pick the kind first

Every float comparison is one of these five. Decide which before writing a number.

| The comparison decides                                                                                        | Bound                              | Written as                                                            |
| ------------------------------------------------------------------------------------------------------------- | ---------------------------------- | --------------------------------------------------------------------- |
| whether computed values differ, or a value differs from zero, beyond the arithmetic's error                   | rounding bound                     | `golf_spaces::rounding` helpers, [below](#rounding-bounds)            |
| when a solver (Newton, bisection, a search) stops                                                             | a stop from what its reader needs  | `rounding::stop(need, size)`                                          |
| whether things are within a user's epsilon or a record's tolerance                                            | the caller's epsilon, or precision | a parameter; see [Tolerances](#tolerances-and-precision)              |
| a design choice: the thickness of a thin wall, the shortest piece worth splitting off                         | a design value                     | a named `const` whose doc says what it is and that it is not rounding |
| a tie or an ordering, a sign in a solver where either branch works, a range test where an error costs a split | none                               | `==`, `<`, `total_cmp`                                                |

A comparison that fits none of them is usually wrong. Say so in the review; do not pick a number.

## Never

- A bare literal as a threshold: `1e-9`, `1e-12`, `8. * f64::EPSILON`. Name it, and make it one of
  the kinds above.
- A fixed absolute epsilon for a length or a determinant. Rounding grows with the operands: a part a
  kilometre from the origin has a million times the rounding of the same part at the origin, so a
  fixed value is too loose near the origin and decides on noise far from it.
- `f64::MIN_POSITIVE` or `0.` as a "nonzero" test of a computed value. It is right only for a closed
  form whose zeros are known exactly, such as an analytic surface's normal at its pole.
- glam's default allowances (`is_normalized`, `abs_diff_eq` defaults): they are sized for `f32`. Use
  `golf_spaces::is_rigid` and `rigid`.
- Raising a constant until a test passes. Find which term of the bound is missing.

## Rounding bounds

A rounding bound is `rounding::ROUNDING` (`1e-12`) times a size: the largest magnitude of the
**operands**, in the frame the arithmetic is done in. The difference of two points `1e6` from the
origin has the rounding of `1e6`, even when the difference is `1`. Geometry evaluated in its local
frame and then placed has the size of its local coordinates.

| Quantity                                             | Bound                                                                                             |
| ---------------------------------------------------- | ------------------------------------------------------------------------------------------------- |
| a coordinate, length or distance among points        | `of(size_of(points))`                                                                             |
| a sum of `n` terms, each at most `size`              | `over(n, size)`                                                                                   |
| a cross product of two differences of points         | `of_cross(size_of(corners), ab, ac)`; for a triangle, `of_triangle`                               |
| a squared value against zero                         | `squared(bound of its square root)`                                                               |
| a gap the code measured, as an allowance             | `with_gap(gap, size)`                                                                             |
| a parameter against a range end; a parameter snapped | `place`, `params_equal`, `snap`, `snap_range`, `splits`                                           |
| a range against a whole period                       | `is_whole_period`                                                                                 |
| a length on a curve or surface as a parameter step   | `to_t(length, speed)`; `stretches([su, sv])`, then `to_uv` or `from_uv`                           |
| a value read from a solver that stopped at `stop`    | `solved(size, stop)`                                                                              |
| the solution of a 2×2 or 3×3 solve                   | `solution_error(condition2(m), size)`; scale the columns first where the unknowns differ in scale |
| a direction from a cross product or derivative       | `v.try_normalize_over(bound)`, the bound from the operands' lengths                               |

Decide with `rounding::sign(value, error)`. `Sign::Zero` means "within the error": treat it as its
own case (refuse, report, or take the branch where either answer is safe), never silently as one
side.

## Compute so the error stays small

A guard cannot repair a formula that loses its accuracy. Change the formula first.

- **Work relative to a nearby point.** Subtract first, then compute in differences. The intersection
  marcher solved its 3×3 system in world coordinates; near tangency the right-hand side cancelled
  and gave a wrong exact zero. Solving for the step from the current point fixed it.
- **Measure small quantities directly.** `mm * ee - me * me` (a Gram determinant) has relative error
  `EPSILON / sin²` for chords at angle `sin`. Take the component perpendicular to one chord instead:
  its error is `EPSILON / sin`.

```rust
// WRONG: cancels when the points are nearly in a line; no guard value fixes it
let det = mm * ee - me * me;
if det <= 1e-24 * mm * ee { return Err(Collinear) }

// CORRECT: the end's offset from the line, against the points' rounding
let perp = to_end - to_middle * (to_middle.dot(to_end) / mm);
if rounding::sign(perp.length(), rounding::of(rounding::size_of([start, middle, end])))
    != rounding::Sign::Positive
{
    return Err(Collinear);
}
```

- Form `(a - b).dot(c)`, not `a.dot(c) - b.dot(c)`.

## Solver stops

- The stop is `rounding::stop(need, size)`: a tenth of what the result's reader needs
  (`SOLVER_SHARE`), never below `SOLVER_FLOOR` (16 ulps) of the values. The need comes from the
  caller (a fit's tolerance, the reach a trim compares with), never from the limits of `f64`.
- A solver that cannot reach the need returns an error, not its last iterate.
- An iteration count, a damping cap or a finite-difference step is not an epsilon. Name it as what
  it is.
- Projections: `Curve::project_for` and `Surface::project_for` take a `ProjectionRequest` (`Foot`,
  `Parameter` or `Distance`, each with its need). `project_for_or_within` falls back to the ordinary
  projection when the request is `Unsettled`. Pass a hint whenever there is one: a hint-less fine
  request on a NURBS surface cannot prune beside a collapsed edge, and has run about 20 times
  slower. Time the change on a real model before moving a caller.

## Tolerances and precision

- **Queries** (intersects, clearance, touch, validation, overlap) take an optional epsilon. In the
  public API it defaults to the body tolerance; with none (internal callers) they use precision.
- **Constructions** (Booleans, imprint, fillets, fits, interpolation) take no epsilon. They compute
  at precision, and refuse a result outside the precision their caller needs instead of reporting it
  "within tolerance".
- **The body tolerance** (the largest stated tolerance in a file) is used only for STEP healing and
  as that default query epsilon. Never one value for a whole body inside a construction.
- Older code mixes these. Do not copy its pattern into new code.

## One fact, one computation

Two sites that decide the same fact, such as "this point is within reach of this edge", compute it
once and share the result. With two projections or two epsilons they disagree on a point exactly at
the boundary: the Boolean's edge tests did, one ulp apart, and a DeepCAD model failed to close.

## Tests

- Test each side of the bound: a value just inside and one just outside.
- Translate the input far from the origin (`1e6`, `2^30`) and scale it; the decision must not
  change.
- A test of a solver stop asserts the result is within the reader's need, not within a guess.
