# golf_core::nurbs contract

The tests in `golf_core/tests/` whose names start with `nurbs_` check this contract.

- `BezierSegment::derivative_bounds` and `BezierPatch::derivative_bounds` bound the size of a Bézier
  piece's point and of its derivatives up to an order, mixed ones for a patch, orders above the
  degree included. They are proven from the control points for positive weights, rational ones
  included. An order above `MAX_DEGREE + 1`, a piece of no width, a weight that is not positive and
  a value that is not finite give `None`.
- `Spline::extended` carries a curve on past either end of its domain along the polynomial of its
  end span, and `SplineSurface::extended` a surface past any side of its domain, row by row; over
  the old domain each is unchanged, to rounding, with the same knots inside it, so its continuity at
  them is unchanged. A surface's closed direction is not carried on, as its parameters wrap; it and
  a direction carried on by nothing keep their knots and period. A weight carried on to zero or less
  is an error.
- `BezierPatch::split` cuts a patch along one parameter, at a value inside it, into two patches of
  the same surface, each over the part of the parameters it covers.
- `BezierPatch::beyond` proves separation from a point by a distance along a unit direction. Invalid
  patches and inconclusive bounds return false.
- `SplineSurface::difference(a, b)` is the surface `a(u) - b(v)`, exactly, on `a`'s knots along `u`
  and `b`'s along `v`, so each curve's creases are its creases.
- `SplineSurface::normal_sign(d)` proves which way `S_u × S_v` points along `d` over the whole
  surface, from the Bernstein coefficients of `(S_u × S_v)·d` over each Bézier patch, within their
  rounding, each patch halved each way up to four times where they do not settle it: `Along` or
  `Against`. Zero is allowed along whole sides and at surface corners whose tangent control points
  are exactly collinear. `None` where the sign may change or the normal may vanish inside a patch.
- `Spline::torsion_within(most)` proves that a space curve's curvature is nowhere zero and the size
  of its torsion at most `most` per unit of length, from the Bernstein coefficients of
  `P = C' × C''` and `P × P'` (of their rational forms for a rational curve) over each Bézier span,
  within their rounding, halving where they do not settle it. Otherwise it gives the first stretch,
  in order along the domain, whose middle has curvature zero to rounding or torsion past `most`, or
  that 40 halvings did not settle, as a `Twist` with whether the curve may straighten there. A plane
  curve that bends one way all along is proven within any bound past the rounding.
- `Spline::interpolate` gives a curve through points at given, strictly increasing parameters, which
  it keeps as its own, with the derivative at either end where one is given, with respect to those
  parameters. Its knots are clamped and averaged from the parameters, an end derivative counting as
  one more parameter there. Its system is solved, then solved again for what is left over, to the
  rounding of its control points and the points. Parameters that do not increase, values that are
  not finite, and points and derivatives that do not fix a well-conditioned curve are errors.
- `Spline::interpolate_on` does the same on knots the caller gives, which the curve keeps: they must
  be clamped at both ends, have one control point for each point and end derivative, and cover the
  parameters. A parameter within rounding of an end of the knots' domain is taken as that end, and
  the parameters must still increase after that. An end derivative is taken at the first or last
  parameter.
- `Spline::with_ends(start, end)` gives a curve clamped at both ends with each end moved to its
  `EndEdit`'s point, where one is given, and its derivative there unchanged (`EndTangent::Kept`), of
  the same length along a given direction (`Along`), or as moving only the end control point leaves
  it (`Free`). Knots are inserted, keeping the shape, until there are four control points; then only
  the two at each end change. An end that is not clamped, a zero derivative to turn and a direction
  that is zero or not finite are errors.
- `derivatives_from_left` gives a curve's derivatives, or a surface's along each parameter asked
  for, from the span to the left of an interior knot; at an end of the domain, from the span of
  non-zero width inside it, as `derivatives` does, whatever the end knots' multiplicity.
- Curves and surfaces are read-only once built. Parameters outside the domain are wrapped where a
  direction is closed, and clamped otherwise.
- `Spline::chord_leaves(limits)` cuts a curve into leaves in order along its domain, each starting
  where the one before ends, with no control points kept. Each Bézier piece is halved, while its
  halves differ and at most 24 times, until its bounds meet `limits` (`LeafLimits`): its `sag` at
  most `limits.sag` times its chord and its `spread` at most `limits.turn`, or its chord and `sag`
  within the rounding of its ends, and, for its first eight halvings, until its point halfway
  through its domain is within a tenth of its chord of the chord's middle. A Bézier piece gives at
  most 4096 leaves: its remaining pieces are not halved further. Each leaf's `sag` bounds how far
  the curve is from its chord, and every tangent over it is within `spread` of `heading`, proven
  from the control points.
- `SplineSurface::quad_hierarchy(limits)` cuts each Bézier patch along its longer side into quad
  leaves (`QuadLeaf`) at most twice as long as they are wide in the parameters, halves a leaf whose
  corners meet across a direction across it, and then halves each leaf across the way whose halves
  are flatter, at most eight times and only while halving makes it flatter, until its normals turn
  through at most `limits.turn`, twice their spread, and its `sag` is at most `limits.sag` times its
  longer diagonal (`QuadLimits`). A leaf's `sag` bounds how far the patch is from the bilinear patch
  through its corners, and every normal is within `spread` of `heading` where the net bounds them,
  proven from its net. Two leaves share a corner only where their points there are the same to the
  bit. A `QuadLeaf`'s `nearest_possible` is no more than the distance to any point of it, and its
  `seed` is inside its rectangle.
- `arc_length` measures a curve to a tolerance for the whole of it, with an error estimated from the
  rules it integrates by, which is larger than the tolerance where they never agree. Parameterising
  by length measures to a billionth of the net's size, and gives a domain at least
  `MIN_DOMAIN_SHARE` of it, or one for a net of no size.
- `SplineSurface::point_and_derivatives` gives the point and first derivatives that `derivatives`
  gives with a count of 2, to rounding, and so does a `SurfaceRow` at its v, which `row(v)` makes
  and `move_to(v)` moves, at a u.
- `KnotVector::basis_maximum(i)` gives the greatest value of basis function `i` over its knots and
  the first parameter where it is, to rounding: the larger of each span's ends and the point inside
  a span where its slope falls through zero. `None` where the knots have no function `i`.
- `KnotVector::basis_values(t)` gives every basis function's value at `t`: those of the span
  `KnotVector::span(t)` gives, and zero for the others; all zero for a `t` outside the domain or
  NaN.
- `Spline::mapped(f)` gives the curve with each control point moved by `f`, on the same knots and
  with the same weights. A moved point that is not finite is `ControlPointNotFinite`.
- `second_bounds` gives, for each span with any width, a bound on the second derivatives over it,
  which is proven and holds at every point of the span, polynomial or rational.
- `SplineSurface::curvature_bound(lo, hi)` is a proven bound on the absolute principal curvatures
  over the box, however skew the parameters; `None` where the box is empty or outside the domain, or
  `S_u × S_v` is not proven away from zero over it.
- `Spline::arc(centre, axes, from, to, closed)` is the arc `centre + axes[0] cos θ + axes[1] sin θ`
  from `θ = from` to `θ = to`, to rounding: a rational quadratic in pieces of at most a quarter
  turn, with knots from 0 to the number of pieces, one per piece, each knot at the point a whole
  number of pieces along, and a closed knot vector where `closed` is given.
