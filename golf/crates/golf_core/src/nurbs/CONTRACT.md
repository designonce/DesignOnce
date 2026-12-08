# golf_core::nurbs contract

The tests in `golf_core/tests/` whose names start with `nurbs_` check this contract.

- `BezierSegment::derivative_bounds` and `BezierPatch::derivative_bounds` bound the size of a Bézier
  piece's point and of its derivatives up to an order, mixed ones for a patch, orders above the
  degree included. They are proven from the control points for positive weights, rational ones
  included. An order above `MAX_DEGREE + 1`, a piece of no width, a weight that is not positive and
  a value that is not finite give `None`.
- `NurbsCurve::extended` carries a curve on past either end of its domain along the polynomial of
  its end span, and `NurbsSurface::extended` a surface past any side of its domain, row by row; over
  the old domain each is unchanged, to rounding. A surface's closed direction is not carried on, as
  its parameters wrap; it and a direction carried on by nothing keep their knots and period. A
  weight carried on to zero or less is an error.
- `BezierPatch::split` cuts a patch along one parameter, at a value inside it, into two patches of
  the same surface, each over the part of the parameters it covers.
- `BezierPatch::beyond` proves separation from a point by a distance along a unit direction. Invalid
  patches and inconclusive bounds return false.
- `NurbsSurface::difference(a, b)` is the surface `a(u) - b(v)`, exactly, on `a`'s knots along `u`
  and `b`'s along `v`, so each curve's creases are its creases.
- `NurbsSurface::stationary_boxes(equations, lo, hi)` gives where `equations`
  (`StationaryEquations`) hold in the rectangle of parameters from `lo` to `hi`, inside and along
  each of its four sides, proven from each Bézier patch's equations as polynomials, for positive
  weights, to rounding. Inside, each solution is in one of four lists. `single` gives points where
  both equations are zero to rounding, each with a part of a patch proven to hold no other solution.
  `unresolved` gives parts no wider each way than the error of a parameter solved to rounding that
  are proven neither empty nor to hold one solution. `wide` gives parts over which one equation is
  zero to rounding, and `held` parts over which both are, some of no width one way: a side of a part
  along which both are zero. A part proven to hold no solution is dropped and any other is split.
  Where more than 1024 parts of one patch have been tested, or the parts of two depths in a row are
  each 1.5 to 2.5 times as many as those before and more than 8, as they are along a curve of
  solutions, the parts of the first depth quartered into more than 8 are given in `wide`, and
  `crowded` is set. Unless `crowded` is set, every isolated solution where neither equation is zero
  to rounding over a part around it is a point of `single` or in a part of `unresolved`. Along each
  side, it gives intervals that together hold every solution there, each a part of the side unless
  more than 8 parts of a patch's side are left at one depth. `NormalAlong(d)` is the unit normal's
  component along `d`, stationary inside and along each side; it is zero all over a patch whose
  normal is the same everywhere. `AngleAround(n)` is where the angle of the point about `n` is
  stationary, inside and along each side; both equations hold where the point is along `n`.
  `Directed { along, across }` is where `along · S` is stationary over the points where `across · S`
  is zero, inside, and where `across · S` is zero along each side.
  `pivot_boxes(first, second, (pivot, axis), equations, lo, hi)` gives the same lists for two
  curves, `first`'s parameter along `u` and `second`'s along `v`, seen along `axis` from the line
  through `pivot`: `PivotEquations::Touch` is where the two points are equally far from the axis and
  the angle between them about it is stationary over such pairs, inside, and where they are equally
  far along each side; for a curve against itself both equations are divided by the difference of
  the parameters inside, so the pairs of one parameter twice are not solutions.
  `PivotEquations::Opposite` is where the second point is the first turned half a turn.
  `IndexedSurface::stationary_boxes` gives the same, keeping the polynomials `NormalAlong` is made
  from for any direction. A rectangle that is not finite and wider than nothing gives none.
- `NurbsSurface::normal_sign(d)` proves which way `S_u × S_v` points along `d` over the whole
  surface, from the Bernstein coefficients of `(S_u × S_v)·d` over each Bézier patch, within their
  rounding, each patch halved each way up to four times where they do not settle it: `Along` or
  `Against`. Zero is allowed along whole sides and at surface corners whose tangent control points
  are exactly collinear. `None` where the sign may change or the normal may vanish inside a patch.
- `NurbsCurve::interpolate` gives a curve through points at given, strictly increasing parameters,
  which it keeps as its own, with the derivative at either end where one is given, with respect to
  those parameters. Its knots are clamped and averaged from the parameters, an end derivative
  counting as one more parameter there. Its system is solved, then solved again for what is left
  over, to the rounding of its control points and the points. Parameters that do not increase,
  values that are not finite, and points and derivatives that do not fix a well-conditioned curve
  are errors.
- `NurbsCurve::interpolate_on` does the same on knots the caller gives, which the curve keeps: they
  must be clamped at both ends, have one control point for each point and end derivative, and cover
  the parameters. A parameter within rounding of an end of the knots' domain is taken as that end,
  and the parameters must still increase after that. An end derivative is taken at the first or last
  parameter.
- `NurbsCurve::with_ends(start, end)` gives a curve clamped at both ends with each end moved to its
  `EndEdit`'s point, where one is given, and its derivative there unchanged (`EndTangent::Kept`), of
  the same length along a given direction (`Along`), or as moving only the end control point leaves
  it (`Free`). Knots are inserted, keeping the shape, until there are four control points; then only
  the two at each end change. An end that is not clamped, a zero derivative to turn and a direction
  that is zero or not finite are errors.
- `derivatives_from_left` gives a surface's derivatives from the span to the left of an interior
  knot along each parameter asked for; at an end of the domain, from the span inside it.
- Curves and surfaces are read-only once built. Parameters outside the domain are wrapped where a
  direction is closed, and clamped otherwise.
- `IndexedCurve` and `IndexedSurface` hold a curve's or surface's tolerance, by default
  `PROJECTION_SHARE` of the size of the control points' box, and its hierarchy of leaves.
  `IndexedSurface::refine` and `newton` take Newton steps towards the nearest point from a hint or a
  seed, to the tolerance, stepping off edges that collapse to a point. Clones share the curve or
  surface, its hierarchy and its second-derivative bounds (`span_bounds`, `patch_bounds`), whether a
  clone was made before or after these were built; `into_curve` and `into_surface` copy the geometry
  only where another clone still holds it.
- `NurbsCurve::chord_leaves(limits)` cuts a curve into leaves in order along its domain, each
  starting where the one before ends, with no control points kept. Each Bézier piece is halved,
  while its halves differ and at most 24 times, until its bounds meet `limits` (`LeafLimits`): its
  `sag` at most `limits.sag` times its chord and its `spread` at most `limits.turn`, or its chord
  and `sag` within the rounding of its ends, and, for its first eight halvings, until its point
  halfway through its domain is within a tenth of its chord of the chord's middle. A Bézier piece
  gives at most 4096 leaves: its remaining pieces are not halved further. Each leaf's `sag` bounds
  how far the curve is from its chord, and every tangent over it is within `spread` of `heading`,
  proven from the control points. `IndexedCurve::hierarchy` keeps the leaves cut to `NURBS_LIMITS`,
  with a BVH of their boxes, built the first time they are asked for and shared by clones.
- `NurbsSurface::quad_hierarchy(limits)` cuts each Bézier patch along its longer side into quad
  leaves (`QuadLeaf`) at most twice as long as they are wide in the parameters, halves a leaf whose
  corners meet across a direction across it, and then halves each leaf across the way whose halves
  are flatter, at most eight times and only while halving makes it flatter, until its normals turn
  through at most `limits.turn`, twice their spread, and its `sag` is at most `limits.sag` times its
  longer diagonal (`QuadLimits`, `cut_to_limits`). A leaf's `sag` bounds how far the patch is from
  the bilinear patch through its corners, and every normal is within `spread` of `heading` where the
  net bounds them, proven from its net. Each leaf keeps its net (`SurfaceHierarchy::net`), from
  which `LeafNet::part` and `quarters` split parts with their corners and sags from their own nets
  and the leaf's normals, and `outside` says from it whether a part is outside a ball, and `beyond`
  whether every control point is further than a distance from a point along a direction.
  `distance_strictly_convex` certifies a positive definite Hessian for the homogeneous
  squared-distance polynomial at the given radius. False means the bound is inconclusive.
  `IndexedSurface::hierarchy` keeps the leaves cut to `NURBS_SURFACE_LIMITS`, with a BVH of their
  nets' boxes, built the first time it is asked for and shared by clones. Two leaves share a corner
  only where their points there are the same to the bit. A `QuadLeaf`'s `nearest_possible` is no
  more than the distance to any point of it, and its `seed` is inside its rectangle.
- `arc_length` measures a curve to a tolerance for the whole of it, with an error estimated from the
  rules it integrates by, which is larger than the tolerance where they never agree. Parameterising
  by length measures to a billionth of the net's size, and gives a domain at least
  `MIN_DOMAIN_SHARE` of it, or one for a net of no size.
- `NurbsSurface::point_and_derivatives` gives the point and first derivatives that `derivatives`
  gives with a count of 2, to rounding, and so does a `SurfaceRow` at its v, which `row(v)` makes
  and `move_to(v)` moves, at a u or at the u basis functions `row_basis(u)` gives.
- `KnotVector::basis_maximum(i)` gives the greatest value of basis function `i` over its knots and
  the first parameter where it is, to rounding: the larger of each span's ends and the point inside
  a span where its slope falls through zero. `None` where the knots have no function `i`.
- `second_bounds` gives, for each span with any width, a bound on the second derivatives over it,
  which is proven and holds at every point of the span, polynomial or rational.
- `NurbsSurface::curvature_bound(lo, hi)` is a proven bound on the absolute principal curvatures
  over the box, however skew the parameters; `None` where the box is empty or outside the domain, or
  `S_u × S_v` is not proven away from zero over it.
- `NurbsCurve::arc(centre, axes, from, to, closed)` is the arc
  `centre + axes[0] cos θ + axes[1] sin θ` from `θ = from` to `θ = to`, to rounding: a rational
  quadratic in pieces of at most a quarter turn, with knots from 0 to the number of pieces, one per
  piece, each knot at the point a whole number of pieces along, and a closed knot vector where
  `closed` is given.
