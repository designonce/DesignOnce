# golf_surfacing contract

- `compatible(sections, matching, tolerance)` cuts closed sections, each a run of curves end to end,
  into pieces that match one to one. By `LoftMatching::Curves`, for sections of as many curves, the
  pieces are the curves, each section run the way the first turns and started at the curve from
  which its curves' starts are nearest the one before's, by the sum of their squared distances, or,
  a section of one curve with a period, at its point nearest where the one before starts; sections
  of different numbers of curves are refused. By `LoftMatching::Length`, the default, piece `k` of
  each section covers the same share of its length. Each section is run the way the first turns and
  starts at its point nearest where the one before starts, or at a curve's end within ten times the
  tolerance of that point along the curve, unless starting at one of its curves' ends puts its
  points at equal shares of length clearly nearer the one before's, by the sum of their squared
  distances. A section of one curve with a period, such as a circle, is not cut there: its range is
  moved round to start there. Each is cut at its own curves' ends and at the same shares of the
  others, as OCCT's `ThruSections` does, cuts within the tolerance of each other along the longest
  section being one. Points within a piece match by share of the curve's parameter, which is length
  along lines and arcs. Sections in planes run the same way round about the way from one to the next
  (or, where that is across both, by their turnings directly); where a section is out of its plane
  by more than the tolerance, as a twisted one is, by the sign of the two turnings' dot product, and
  sections for which that is within rounding of zero are `Unsupported`.
- `compatible_open(sections, matching, tolerance)` does the same for open sections, whose ends are
  apart. No section is started elsewhere: each after the first runs the way that puts its ends
  nearer the one before's, by the sum of the distances between their starts and between their ends,
  and is cut as `compatible` cuts it.
- `spacing(sections)` places the sections in `v` by the distances between their centres. A section's
  centre is the centre of its curves weighted by length, so it does not move when a curve is split
  into several.
- `loft_face(pieces, v, closed)` gives the `Loft` surface through one set of matched pieces, exact
  at each section, and each piece's pcurve on it, which shares the piece's curve's `u`. Where each
  piece is its whole closed section, the surface goes all the way round, so the face has no seam.
  `loft_faces(faces, v, closed)` gives the faces through several sets of pieces as pieces of one
  loft, so that `Loft::same_loft` holds for any two of them.
- `loft_spline(v)` gives the spline a loft follows in `v` through three or more sections: of degree
  up to three, with knots that average the sections' `v`. Two sections need none.
- `simpler(face, tolerance)` gives the plane, cylinder or cone that a loft face between two sections
  is within `tolerance`, with how far the face is from it: proven for planes through sections of
  lines, circles, ellipses, polylines, sinusoids and NURBS curves and for coaxial cylinders and
  cones, and estimated from a grid of points only for planes through `Mapped` or `Coordinates`
  sections.
- `linear_pcurve` gives a straight pcurve sharing its edge's `u`: a line where `u` is length along
  it, and otherwise a line run at a steady rate.
- `turning(section)` gives the direction a closed run of curves turns about, as long as the area it
  bounds, by Newell's method on points spread along it.
- `fill(curves, joints, normal)` gives an exact NURBS surface, over parameters from 0 to 1, whose
  boundary is a closed loop of NURBS curves meeting exactly end to end. Its sides are the runs of
  curves between `joints`, the curves that may start a side (two or more, in order; of more than
  four, the four where the loop turns most sharply), each curve of a run an equal share of its side:
  two runs give the ruled surface between them, collapsed to a point at each shared end; three a
  Coons patch, its fourth side collapsed at the third run's start; four a Coons patch. Rational
  curves are put in standard form piece by piece, so the patch meets its sides exactly; a Coons
  patch with a weight that is not positive is `Unsupported`. `Fill::sides` gives where each curve
  runs along the boundary, for curves whose parameter does so at a steady rate (those that are not
  rational). `Fill::sign` is `golf_core::nurbs::SplineSurface::normal_sign(normal)`; where that
  proves no sign, as where the surface folds, it is `Unsupported`.
- `stations(path, tolerance)` gives, for each piece of a path of lines and arcs, the motion that
  carries a profile from the path's start to the piece's start: unturned along lines, turned with
  arcs. A path whose pieces do not meet within the tolerance is invalid, as is a piece of no length,
  which an arc whose angle is zero or not finite is. A path with a corner is not supported: one
  where carrying on along either piece at a joint moves the longer piece's far end by more than the
  tolerance.
- For blends between planes: `fillet_axis` and `corner_centre` place the rolling ball's axis and a
  corner's ball; and `circle_arc`, `ellipse_arc` and `cylinder_plane_arc` give the arc from one
  point to another the way round that passes nearer a third. The two points must be apart on the
  curve, and `circle_arc`'s first must be in its plane. A plane cuts a cylinder in a circle where
  the ellipse's radii differ by no more than a tenth of the tolerance, and the difference is
  returned as the circle's proven error. Faces so near parallel, or three planes so near meeting in
  a line, that rounding could move the ball by more than the tolerance are refused, as are an arc
  that starts at its centre and a normal or axis of no length.
- `Canal` is the surface of the balls whose centres run along a line between two planes, touching
  both, while their radius follows a polynomial `Radius` of the distance along the line.
  `Canal::surface` gives it over pieces end to end as one rational surface whose `u` is that
  distance and whose `v` runs from the contact with the first plane at 0 to the second at 1. Every
  point is on its ball and on the ball's characteristic circle, to rounding; the surface is exact,
  not fitted. A piece whose regularity cannot be proven, where the balls' envelope may fold, or
  whose radius cannot be proven positive, is refused. `Canal::plane_cut` gives where a plane cuts
  the canal of one radius, from the first contact to the second: a cubic through points of the cut
  at equal steps of `v`, with as many steps as bring its proven error within the caller's need,
  leaving each contact the way the cut does: along the plane, square to the contact's direction. The
  error is the larger of its distance from the plane, from its control points, and its distance from
  the canal, bounded on each of its pieces from the Bernstein coefficients of two polynomials that
  vanish on the balls' characteristic circles, with their rounding; it is not sampled. It also gives
  the least and greatest `s` of the balls that distance is measured to. A cut that cannot reach the
  need in 512 steps is `Unsupported`. `Canal::record` gives the `golf_core::geometry` `CanalRecord`
  of a canal over its pieces, and `Canal::from_record` the canal and pieces back. `Canal::grown(d)`,
  with each piece's `Radius::grown(d)`, is the canal of the same centres with each radius `d`
  larger, in the same parameters. `Radius::is_positive` proves a radius positive over a range from
  its Bernstein coefficients on halves of it, eight halvings deep.
- `fit_on_balls` fits a curve given by its points and the `s` of the ball each is measured to: a
  cubic through points at equal steps of its parameter between given nodes, joined at the nodes,
  with the balls' `s` a cubic on the same knots, the steps doubling from 8 until a caller's bound on
  every Bézier piece is within the need; at 512 steps it is `Unsupported`. `Canal::segment_error` is
  the bound `plane_cut` uses for a piece's distance from the canal. `tube_error` bounds a piece's
  distance from the pipe of a radius about a polynomial curve of the same parameter, from the
  Bernstein coefficients of `|x - c|² - r²` and `(x - c) · c'` and the least speed of `c`; where the
  curve's derivative may not keep to one side, the bound is infinite. A part of the piece's range
  between two knots of the curve within rounding of each other is bounded by the bound of a part
  beside it, before or after it, plus how far the part's control points spread; where no part beside
  it is wider, it is bounded as any part is.
- `implicit_error(surface, x, size)` bounds a Bézier piece's distance from a plane, cylinder,
  sphere, cone or torus in its own frame (`Implicit`), from the Bernstein coefficients of the
  surface's implicit polynomial of the piece over a lower bound of the factor that makes it a
  distance; it is infinite where that factor may not stay positive, as at a cone's apex.
- `Canal::chords_offset_error` bounds a Bézier piece's distance, at each `s`, from the first contact
  of the balls moved by a distance along the normal of the ruled surface between the two contacts,
  from the Bernstein coefficients of polynomials in `s`; it is infinite where the piece may cross
  the first contact or that normal may vanish.
- `rotation_minimizing_frame` gives a frame along an open path whose curvature is continuous,
  straight stretches and inflections included: x directions carried along the path by double
  reflection, interpolated by a `HermiteFrame` at the path's knots and halved intervals until, by
  estimate, its x directions are within the tolerance of those carried, at the profile radius from
  the path. A path whose curvature may jump is `FrameSamples`, a closed path `Unsupported`, and one
  that needs more intervals than allowed `FrameUnsettled`.
- `frenet_frame` takes the same paths and options, and gives a frame whose x keeps its angle to the
  path's principal normal: a `HermiteFrame::frenet` through those directions at the path's knots and
  halved intervals until, by estimate, its x directions are within the tolerance of them at the
  profile radius. A NURBS path must first be proven, by `Spline::torsion_within` over halves of its
  spans, to have curvature nowhere zero and torsion at most one over the profile radius: no point of
  the profile moves round the path faster than along it. Otherwise it is `FrenetTwist`, naming the
  first stretch that fails, its point at the middle, and whether the path may straighten there.
  Paths of other kinds are not checked. A point where the curvature is zero to rounding is
  `UndefinedFrame`, and a path whose normal turns too fast to settle within the allowed intervals
  and halvings `FrameUnsettled`.
- `validate_sweep_separation` proves that a `SweptSection`'s sections across a frame's path, one at
  each parameter of the range, do not meet each other, the end sections included. A section is the
  disc of the given radius about the frame's origin, within the given bounds along the frame's x and
  y. Sections at nearby parameters are kept apart because the distance along the tangent from any
  point in their discs grows along the path; sections further apart, by spheres round stretches of
  the path, by every disc of one stretch lying on one side of every plane across the path in the
  other, or by the bounds of every section of one stretch lying before those of the other along an
  axis of either frame at a stretch's middle, halved until apart. Bounds narrower than the disc so
  keep apart the turns of a helix closer than the disc's diameter. The path's speed and the
  tangent's turning are compared at each parameter, so that, given enough stretches, the proof
  reaches any radius below the path's least radius of curvature. Discs that reach past a centre of
  curvature meet; they are `SeparationUnsettled` once the middle of a stretch shows it. Where the
  stretches or pairs to check run out first, the result is also `SeparationUnsettled`, which does
  not then mean the discs meet. `validate_closed_sweep_separation` does the same for a frame that is
  the same at the range's end as at its start, where the path runs on smoothly: the end discs are
  one, and two stretches are also kept apart along the path between them through the range's ends.
- `fit_surface` gives a sweep or an offset over a rectangle of its parameters as a B-spline surface
  in the same parameters: quintic patches meeting with continuous first derivatives, with knots
  where the source's derivatives may jump, each patch through the source's points and first
  derivatives at its corners and middles. Patches are halved until, at a grid of points across each,
  sides included, the furthest the fit is from the source, by position and by first derivative over
  the patch, is within the tolerance, which is an estimate; it gives that furthest. Other surfaces
  are `Unsupported`, and a fit needing more patches or halvings than allowed is
  `SurfaceFitUnsettled`.
