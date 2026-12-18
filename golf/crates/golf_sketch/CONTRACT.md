# golf_sketch contract

- A `Sketch` holds its surface, its entities and the constraints between them. Points are entities,
  and lines, arcs and circles refer to them by `EntityId`, so curves that share a point meet there,
  and a constraint names the points it holds together.
- An arc is one thing: the arc of the circle about its centre through its start, running
  anticlockwise to its end, the whole circle where the end is at the start. `arc` (a centre, a start
  and an angle either way, of at most a turn, a whole turn being the whole circle) and `arc_through`
  (three points) build every other description into it.
- A sketch's coordinates are its surface's parameters: a plane's own coordinates, or another
  surface's `UVmm`. Each curve becomes a curve in standard position and its placement (a `Pcurve`),
  the exact pcurve of the edge it becomes. A curve that refers to an entity that is not a point, or
  to none, is an error.
- `wires` joins a sketch's curves whose ends are within the tolerance, in any order and either way
  round, into wires. Ends that are within the tolerance of each other meet at one vertex. Curves
  that lead to an end no other curve meets are open wires, which end where more than two curves
  meet. The rest are closed wires: loops that use each curve once, pass through each vertex once,
  and touch other loops at vertices without crossing them. Wires are ordered by their first curve in
  the sketch, and each runs that curve forwards; a closed wire starts with it. A loop of one curve
  whose parameter does not run round it once, such as a spline that ends where it starts, is cut in
  two: at its spline knot nearest the middle of its parameter, or at that middle.
- `Wire::domain` gives a closed wire as the domain of a face with that one loop, for
  `golf_core::geometry`'s queries on it.
- An odd number of curve ends meeting at a vertex of the loops (`SketchError::Branch`), curves that
  cross or overlap so that they do not split into loops (`Crossing`), a curve no longer than the
  tolerance (`Short`), and a loop that encloses no point further than the tolerance from it
  (`NoWidth`) are errors.
- `Wire::gaps` gives the gap left at each join, which extrusions and revolutions take as the
  tolerance of the vertices there.
- `regions` nests the closed wires: a wire inside an even number of others bounds a region from
  outside, running anticlockwise; one inside an odd number is a hole, running clockwise, in the
  innermost wire around it. A hole may touch the wire around it at a vertex. Open wires, and wires
  with no curves, bound nothing. Which way a wire runs is the sign of its winding round a point
  inside it (`Wire::inside`), and nesting is decided by the curves themselves: neither uses an area.
- A `Profile` is what a builder sweeps: a `Region`, or a chain, an open `Wire` whose curves bound no
  area. `Profile::wires` gives a region's outer wire and holes, or the chain.
- `combine` fuses, cuts or intersects two sets of regions: each operand's curves are cut where they
  meet the other's, and each piece is kept by whether its middle is inside, outside or on the other
  operand, a piece both share being kept once where the result lies on one side of it. The pieces
  are joined as `wires` joins curves and nested as `regions` nests wires. A result whose loops cross
  is `Crossing`, and one with a part no wider than the tolerance `Sliver`.
- `fillet_corners` rounds each corner of the regions' wires, where the curves either side meet at an
  angle of more than 1e-9 (as a sine), with an arc of the radius touching both curves: inside the
  region where the wire turns the way it runs round the region, outside it where it turns the other
  way. Each curve is cut back to the arcs at its ends, and left out where they meet; joins where the
  curves run on smoothly, and arcs no longer than the tolerance, are left out. Beside a curve other
  than a line or an arc, the arc's contact is found by Newton's method from samples along the curve.
  A radius that is not positive is `Radius`, one whose arc would reach past either curve's other
  end, or past the arc at that end, `TooLarge`, and arcs that cross another loop, or leave a hole
  outside its region, `Crossing`.
- `offset` grows regions by a distance, or shrinks them where it is negative: the result is bounded
  by the points that far outside them, or inside, with an arc of the distance about each corner the
  boundary moves away from. Regions that grow into each other become one, holes shrink as their
  region grows, a part exactly twice the distance wide vanishes, and arcs no longer than the
  tolerance are left out. A curve other than a line or an arc moves as a cubic within the tolerance
  of its offset (`OffsetCurve::approximate`), cut where it crosses itself. A distance that is not
  finite is `Distance`, regions that shrink to nothing `Empty`, and a result whose loops cross
  `Crossing`; a distance within the tolerance gives the regions back. Pieces that are the same are
  kept once where they run the same way and left out where they run opposite ways.
- `offset_with` is `offset` with a choice of `Corners`: `Round` is `offset`'s arcs, and `Extend`
  fills each corner the boundary moves away from with two lines, on along the moved curves' end
  tangents to where they meet. Both lines are `distance · tan(turn / 2)` long; where that is no
  longer than the tolerance one line joins the moved ends. A corner that turns within 1e-6 radians
  of a half turn gets the arc. Pieces of the moved curves inside the area a corner's lines close
  with the corner, by more than the tolerance, are left out.
- `trim_offsets` trims loose offset pieces, each an `OffsetCurve` or another curve, by a distance
  from a set of original curves, the sign of the distance aside. Each piece is cut where it may not
  be smooth, where it meets itself or another piece, and where it is the distance from an original:
  where it meets an original moved by the distance either way, or the circle of that radius about an
  end of an original or a point inside one where it may not be smooth (a knot, for a NURBS). A part
  between cuts is kept where its middle is at least the distance from every original, to the
  rounding of its coordinates and the widest gap, up to the tolerance, between two ends of originals
  taken to meet that are both within the distance and that gap of the middle; and, for a piece that
  names the original it was moved from, where its tangent there runs the way that original's does at
  its point nearest the middle. Of parts that are the same, either way round, the first is kept.
  Kept parts that follow one another along a piece are one: across a point where it may not be
  smooth but is, to the tolerance, and across parts left out between them along which the curve
  stays within the tolerance of their start. Kept parts either side of a closed piece's seam stay
  two. Of the parts so joined, those along which the curve stays within the tolerance of its start
  are left out. The parts keep their pieces' parameters and order. `OffsetPath::pcurve` fits a part:
  a moved line as a line, a moved arc as an arc, and any other moved curve as a cubic within the
  tolerance. A distance that is not finite is `Distance`, and a piece naming an original that is not
  given `Source`.
- `raw_offsets` moves each curve of each wire, open or closed, by a distance to the right of the way
  the wire runs (`Sides::Right`; a negative distance moves left), to the left (`Sides::Left`) or
  both. Each moved curve is an exact `OffsetCurve` that runs the way its wire does and names the
  curve it was moved from; one whose points stay within the tolerance of its start is left out. At
  each corner where the moved curves part, between curves or where a curve turns at a knot, the gap
  is filled as `offset_with` fills it, with curves that name no original; an open wire's free ends
  get nothing. `offset_wires` is `raw_offsets` then `trim_offsets` against every curve of every
  wire, so wires trim each other; nothing left is an empty list. `offset_chains` joins pieces end to
  start, each piece to the only piece starting where it ends where it is the only piece ending
  there.
- A closed wire's area is that enclosed by its curves, with each gap closed by a straight segment.
  It is exact, to rounding, for lines, arcs, polylines and polynomial splines; along a rational
  spline it is found by Gauss–Legendre quadrature over each knot span, and along any other curve
  over equal pieces. Whether one wire is inside another is decided by the curves themselves, from a
  point halfway along its first curve.

## Dimensions

- `solve(&mut sketch)` moves the sketch's points and circles' radii until its constraints hold:
  fixed points, coincident points, tangents, distances between points or from a point to a line,
  angles, parallels, perpendiculars, horizontals, verticals, radii, points on circles, equal lines,
  equal radii, midpoints and points symmetric about a line. Each arc's end stays on its circle.
- Each constraint is one or two residual equations, with exact derivatives. The unknowns fall into
  groups no equation joins, and each group is solved by damped Newton steps (Levenberg–Marquardt),
  which move a free part as little as the steps allow. The sketch's size is the diagonal of the box
  around its points, or its largest radius where that is larger. A solved sketch has every length
  residual within 1e-12 of its size, and every angle residual within 1e-12 radians, beyond 8
  roundings of its largest coordinate. A distance of zero between two points holds them as
  `Coincident` does.
- A distance from a line and a tangent keep the side the sketch was drawn on; two arcs or circles
  touch from outside or inside as they were drawn nearer to.
- The `SolveReport` gives the freedom left, from the rank of the Jacobian, and the constraints the
  ones before them already imply: those none of whose equations adds to the rank of the equations
  before it, whichever groups they fall in. A constraint that cannot hold with the ones before it is
  `SolveError::Conflict`, named by its place in the list, and the sketch is left as it was; a
  redundant constraint beside a conflict is not one. A constraint on entities it does not apply to
  is `SolveError::Mismatch`. A negative distance, a radius that is not positive and a value that is
  not finite are `SolveError::Invalid`, and a constraint on the direction of a line whose ends are
  at one place is `SolveError::NoLength`.
- Two solves of one sketch give the same sketch.

## Constraints

These are tangency constructions; they do not solve a sketch's dimensions.

- `constraints` finds every circle touching three targets; touching two with a radius, or with its
  centre on a third; touching one about a centre, or with a radius and its centre on another; every
  line touching two targets; and every line touching one at an angle to a direction.
- A target is a point, a whole line, a circle, or another curve over a span of its parameter. A
  `Tangency` limits how a solution sits against it: enclosing it, inside it or outside it, the
  inside of a line or open curve being its left. A line solution encloses a target on its left, is
  outside one on its right, and is never inside one. A curve target is qualified as the same shape
  given as a circle would be. Each solution says where it touches each target.
- Where the conditions hold for infinitely many solutions, as for circles of radius 2 between
  parallel lines 4 apart, the result is `ConstraintError::Infinite`, not an empty list. A family the
  qualifiers rule out, at the points of it that are tested, gives no solutions; along a line of
  circles these run from radii a thousand times smaller than the inputs to a thousand times larger.
- Input is checked first, each error naming what is wrong: a tolerance or radius that is not
  positive (`ConstraintError::Tolerance`, `Radius`), a line target or reference direction of no
  length (`Direction`), or a line asked to touch a line (`LineAgainstLine`).
- Points, lines and circles are solved in closed form: each condition is linear or quadric in the
  circle's centre and radius, and the three are reduced to a quadratic or to two conics. Other
  curves are solved by Newton's method from seeds along them, each seed's tangent standing in for
  the curve at first, so a solution there can be missed. A circle is sought from two seeds on each
  piece of a curve along which both coordinates only rise or only fall, and a line from samples
  along it. Newton's method keeps each curve's parameter inside its span and gives nothing unless
  its residual is met.
