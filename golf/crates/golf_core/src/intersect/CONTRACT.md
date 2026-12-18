# golf_core::intersect contract

The tests in `golf_core/tests/` whose names start with `intersect_` check this contract.

- `surfaces`, `face_face`, `face_face_given` and `mesh_face` take a `golf_spaces::Tolerance` or a
  number of millimetres, and refuse one that is not finite and above zero (zero, negative, NaN,
  infinite) as `IntersectError::Tolerance` before any work. The default is `BASE_TOLERANCE`, or the
  rounding of the largest coordinate of the box (`surfaces`), of the faces' boxes (`face_face`,
  `face_face_given`) or of the other face's box (`mesh_face`) where that is larger.

- `on_one_surface` and `meet_in_closed_form` take a number of millimetres and refuse one that is not
  finite and above zero with a `golf_spaces::ToleranceError`.

- `surfaces(a, b, bounds, tolerance)` gives the curves where two placed surfaces meet near a box, or
  that they are one surface. In closed form: plane with plane, cylinder (circle, lines or ellipse),
  sphere, cone across its axis or through its apex (two lines crossing there, one where the plane
  touches the cone along it, or none), cone where the plane is steeper than its side (a hyperbola, a
  branch either side of the apex, unless its distance from centre to vertex is over 1000 times its
  conjugate radius), and torus across its axis; sphere with sphere; cylinders with parallel axes,
  and cylinders of one radius whose axes meet (two ellipses); cones with parallel axes and one
  slope, where the plane halving the line between their apexes meets either; a sphere on a
  cylinder's axis; and any two of planes across, cylinders, cones, spheres and tori about one axis,
  in circles where their profiles in a half-plane through the axis meet, touching where the profiles
  touch, and one surface where the profiles are one. A surface of revolution whose profile is a line
  or circle is the plane, cylinder, cone, sphere or torus it makes, and an extrusion of a line or
  circle the plane or cylinder; a line counts as square to an axis where, over its length, it strays
  no further than the rounding of its ends. Two planes, two cylinders, two cones or two tori are one
  surface where they keep within the tolerance of each other over the box, whatever the angle
  between their normals or axes; for the other closed forms, two directions are parallel where the
  sine of the angle between them is at most 1e-12. Where the surfaces come within the tolerance of
  each other along a line or circle without crossing (a plane on a cylinder's or cone's side or on
  top of a torus's tube, parallel cylinders side by side or one inside the other, a sphere on a
  cylinder's axis with the cylinder's radius), that one curve is given and the surfaces are
  `touching`. Any pair that is one surface within the box, by projecting the points of a 4 × 4 × 4
  grid over it onto both, at least four of them looked at, is reported as one; a point whose nearest
  point of the first surface is not along its normal, as where that surface ends, is not looked at,
  so that two pieces of a loft tangent along their shared edge are not one. Their normals may turn
  apart there, as two fits of one shape do, by an angle whose sine is up to ten times the tolerance
  over a quarter of the box's diagonal, but at most 0.05 and at least 1e-6. Two other neighbouring
  pieces of one loft (made by `Loft::piece`, each section of one ending where the same section of
  the other starts) or of one sweep (one frame and range, one profile ending where the other starts)
  meet along their shared sides alone, touching where their normals are parallel at every point
  given; each side is given as points at most the marching step apart inside the box, and one point
  past it at each end. The rest are marched from seeds found by Newton steps from the points of a
  grid in the box, each traced both ways until it leaves the box or closes. A branch that closes
  starts at its point furthest back along a fixed direction, (0.577, 0.613, 0.539) normalised: the
  vertex of the parabola through the traced point furthest back and its neighbours, corrected onto
  both surfaces, or the traced point within a quarter of a chord of it. The vertex is found from
  traced points, so it still moves a little with the marching step. Steps are at most 1/400 of the
  box's diagonal, and are halved where the tangent turns more than 0.05 rad in one or no point of
  both surfaces is found near the next, down to ten tolerances or a millionth of the longest,
  whichever is longer; for a turn, down to a quarter of 0.05 times the smallest radius of a
  cylinder, sphere or torus's tube where that is shorter. A branch that stops for another reason
  says why (`Stop`): no point of both surfaces near the next step, or a turn of more than 0.05 rad
  in it, at the shortest step; the surfaces' normals parallel there where they touch only at a point
  or two branches cross; or its most points. Where the normals are parallel and the surfaces touch
  along a curve, within the tolerance of each other, the branch goes on along the direction in which
  the gap between them does not bend, each point corrected across it to where the gap's slope is
  zero. Where no point is found next to the edge of a surface's clamped rectangle, from a point
  within two of the shortest steps of the edge in space and on that surface as near as the point is
  known to be, the branch ends with the surface (`Stop::SurfaceEnd`), which is not stopping short. A
  side of the rectangle that collapses to a point, as at a pole, is not an end.

- `fit_branch_points(branch, range, a, b, ends, tolerance)` fits a cubic NURBS curve over `range` of
  a traced `Branch::Points` branch lying on placed surfaces `a` and `b`, pinning either end to
  `ends` when given, and returns the curve, placement, optional surface pcurves and whether the fit
  stayed within `tolerance` (`FittedBranch`). `hyperbola_arc` builds a rational quadratic spline
  over a range of a `Branch::Hyperbola`.

- `face_face_given(a, b, points, known, reach, tolerance)` gives the pieces of curve where two faces
  meet, or that their surfaces are one, where `points` gives every point where an edge of either
  face meets the other face, inside it, within `reach` of its surface, but for edges along the
  `known` stretches; it is called only where needed. A `Known` stretch is a range of a curve that
  the caller knows lies on both surfaces, as an edge of one face that lies on the other's surface
  does; a point is on it within its own reach, and no piece runs along it. Faces whose surfaces are
  one where the faces overlap, as `on_one_surface` finds them, are coincident. Supplied
  `trim_precision` controls membership independently of the solver tolerance: a distant loose coedge
  does not widen a precise trim. A walk leaving a face without a boundary point reports
  `Stop::TrimExit`, a short stop, rather than a complete end. Near tangency, surfaces without a
  closed-form radius use the local bend of their gap to set the distance searched across a section.
  A short spline-revolution contact is not a crossing merely because its trace has only two points;
  sidedness still decides the classification.

  - In closed form, each curve is cut at boundary curves, supplied points within `reach`, and known
    stretches' ends. Boundary curves supply crossings even when the 3D edge points lie off the
    surfaces. Pieces whose middles lie on both faces and no known stretch are kept. Adjacent pieces
    join into one.
  - Otherwise each piece is traced inside both faces from one of the points to another: corrected
    onto both surfaces, it is walked both ways while the corrector's parameters are inside both
    faces' domains and off the known stretches. A walk ends at the point nearest the step that
    leaves a face or reaches a known stretch, which then starts nothing, or else at the point it
    reached the known stretch at, or else, for a step out of a face, at the point of a known stretch
    within the stretch's reach of where the walk leaves the face (that step halved until the
    corrected points either side are within the tolerance, or the corrector finds no point between
    them, as where the surfaces touch); or, where the corrector stops, as at the end of a surface's
    clamped rectangle, at the nearest point within the reach a cut end is put on the boundary from,
    or else on a known stretch within the longest step: at its point where the surfaces' normals are
    parallel, as where two curves on both surfaces cross, if the chord to it turns from the walk's
    direction by at most 0.05 rad. That point is proven within the tolerance of every such point
    within two longest steps either way along the stretch, from proven bounds on how fast the
    normals turn there (the stretch a line, circle or NURBS, each surface a plane or one with proven
    second derivatives, its normal bounded away from having no direction where its nearest points
    run); otherwise the walk stops as before. A walk from a point on a known stretch, or corrected
    onto one, along it is none. A point corrected more than ten tolerances from where it was given
    starts its piece where it was corrected to, and a walk ends at a point given behind it only
    within ten tolerances of it. The two ways from a point are one piece. Steps are as in
    `surfaces`, each corrector refined from the last point's parameters.
  - Closed pieces through none of the points are looked for only where they can be. One that bounds
    a disc on both surfaces holds a point of each where the normals lie along one line, so seeds are
    taken on a 33 × 33 grid over each face's parameters near the normals, of 17 × 17 sampled within
    the meeting box grown by a quarter of its diagonal, that come within the angles between
    neighbouring samples (and 1e-3 rad) of lying along one of the other face's: between neighbours
    on opposite sides of the other surface, and where the distance from it is least of a point and
    its neighbours. Any other closed piece runs round a period that a face goes round, and crosses a
    line across it, along which 65 points are looked at the same way. A point is projected only
    where it, or its step to a neighbour, meets the meeting box. From each seed a branch is traced
    as `surfaces` traces one, given up where it comes near a piece traced before; only closed
    branches are kept, clipped to both faces and off the known stretches.
  - Neighbouring pieces of one loft or sweep, faces with a traced piece that comes within 20
    tolerances of either face's boundary away from its ends (along an edge rather than across), and
    faces with a piece that closes from one of the points (touching an edge there) are instead
    marched from where their leaves come near and clipped as described below; their pieces may run
    along a known stretch, and a branch whose corrector stops by one ends where it crosses it, as a
    walk does. Of those, a piece traced short whose ends and 7 points evenly between lie within ten
    tolerances plus 0.05 longest steps of a complete piece is that curve again, and is left out.

- Faces whose surfaces have no closed form, and that are one within half the tolerance over part of
  them but not where they overlap, give the curves that bound that part, each with `apart`, how far
  the first face is from the second's surface along the second's normal there: half the tolerance,
  with its sign. The part is looked for on a grid of 32 steps each way over the box of the
  parameters of the face whose surface's offset has no closed form (the first, where both or neither
  have one): points inside it, near the meeting box (grown by its diagonal), whose nearest point of
  the other surface is inside the other face, within half the tolerance of it, measured in space and
  not only along the normal, so that a point past the end of the other surface is not on it, and
  with normals within 0.05 of parallel (as a sine); it is there where such a point's four neighbours
  are too, so that faces touching along a line are not one over a part. It is looked for only where
  the planes of a pair of the faces' leaf parts that come within the tolerance of each other are
  within 0.05 of parallel (as a sine), or either part has no plane; first only at points within the
  tolerance of where those parts overlap, and the whole grid is made only where it is found. Where
  no step of the grid leaves the part, faces that `same_faces` finds one are coincident. An error
  clipping those curves, or fitting their pcurves, is passed up, as is one marching where the faces
  meet; so is `Unresolved` where a step leaves the part inside the meeting box (grown by a marching
  step) and no point of its edge is found there, or that point is on no curve traced. For two NURBS
  surfaces, if the offset cannot be made, the search starts again on the other grid with the
  surfaces exchanged. The pcurves and signed distance still follow the input order. Where no offset
  is available the faces are marched as though they were not one over a part. Each curve lies on the
  surface sampled by the grid and on the other surface moved half the tolerance along its normal,
  traced from where a step of the grid leaves the part, as `surfaces` traces a branch, and is
  clipped and fitted as a closed piece is; its pcurve on the other face is fitted to it, and its
  `error` includes how far that pcurve, raised, is from it, at least half the tolerance. With them,
  the pieces marched where the faces meet are kept but for those whose normals are within 0.05 of
  parallel at each of 7 points evenly inside them: complete or not, touching or crossing.

- `face_face(a, b, tolerance)` is `face_face_given`, with no known stretches, and with the points
  where each face's coedges, raised onto its surface, meet the other face within 20 tolerances of
  its surface, inside it, found by `section_seeds_near`; faces are first tested for being one
  surface as `on_one_surface` tests them. `meet_in_closed_form` says whether two surfaces meet in
  closed form, so that `face_face_given` cuts their curves at the points.

- `offset_face(face, distance, options)` moves a face's surface `distance` along the surface's
  normal over the face's box of parameters, as `geometry::offset_surface` does with `options`, and
  gives the moved surface placed as the face's, the face's loops on its parameters, and the map from
  the face surface's parameters to the moved surface's. `OffsetFaceError::Unsupported` where the
  surface has no offset there, `Reversed` where the moved parameters run the other way round,
  `TrimCurve` where a trim curve cannot be mapped (a polyline or coordinate pcurve, or a mapped
  curve of one, on a surface whose parameters change), and `NoBox` for a face with no box of
  parameters.

- `section_seeds_near` uses the caller's search reach as the penetration depth needed for two
  boundary seeds. A shallower dip gives one contact, as does a dip exactly as deep as the reach. The
  Boolean supplies the reach of the edge and the destination face. `face_face` supplies twenty times
  its face tolerance. `section_events_near` applies the same depth rule and also returns stretches
  on the supporting surface. Their endpoints have curve and surface parameters. The caller clips
  those stretches to the trimmed face.

- Faces are looked at inside the meeting box: where their boxes overlap, grown by the tolerance.
  Boxes meeting only at a point within the tolerance give no meeting. For faces whose surfaces have
  no closed form, each pair of the parts of their leaves (`geometry::face_leaves`, cut to each
  face's box of parameters) whose boxes come within the tolerance of each other is kept apart along
  the plane of either one's corners, along which they keep that far apart, or else the larger is cut
  in four, six times at most for a pair and 65,536 pairs in all; faces whose parts are all kept
  apart meet nowhere, and are not marched at all. Where faces are marched from their leaves, they
  are marched from the middle of each pair of parts left after the last split, in increasing order
  of the lowest corners of their overlaps, then the highest, but for one a traced branch already
  passes within a step of, rather than from the grid; where a face has no leaves, or too many pairs
  were looked at, from the grid. A face's leaves are those it is given with (`FaceGeometry::parts`
  or `leaves`), or made once for the pair, which `face_face` also searches its edges' meetings from.
  They are also marched from each of their edges' points nearest the box, after those seeds, so that
  a meeting along or across a face too narrow for them is found. A seed whose correction steps out
  of the box by more than the box is across is given up.

- Circles and ellipses are looked along only in the arcs where they are inside both faces' boxes,
  and points of an ellipse are found from the middle of their arc, so that an ellipse far larger
  than the faces keeps its precision there. Pieces no longer than the tolerance along the curve are
  left out. Each piece comes back as a curve of its own from `u = 0` to its span, exact for lines,
  circles and ellipses and a cubic within the tolerance for marched pieces, with its pcurve on each
  face sharing its `u`; a piece of an ellipse within a tenth of the tolerance of its chord comes
  back as the chord. Each piece gives its pcurves' error, the furthest they were found, raised onto
  their surfaces, from its curve at samples, and its curve's: for a marched piece the furthest the
  cubic was found from the points corrected onto both surfaces that it was fitted through and the
  middles between them, plus how far those points may be from the surfaces, as an estimate; for a
  chord of an ellipse, a proven bound; zero for a curve in closed form. It also gives whether it is
  `complete`: traced in full, every point found on both surfaces, and every fit within the
  tolerance. A piece whose corrected points fix no curve, as where the surfaces are tangent and meet
  all along a band, is the curve through its traced points, its curve's error the furthest it was
  found from either surface; where they fix a curve only with fewer spans than it needs, that curve
  stands. The spans of a marched piece's fit stop doubling where a corrected point may be further
  than the tolerance from a surface, and where the worst miss is no less than it was two doublings
  before; that fit stands. None of these is complete. A piece that ends on the faces' boundaries at
  both ends, cut there or moved onto them, is traced in full wherever its curve's tracing stopped. A
  curve that stopped short of leaving the box or closing, and that gives no piece, is
  `IntersectError::Unresolved`. A marched piece is `touching` where the surfaces do not cross along
  it: at none of five points along it are the points of the first surface either side of it on
  opposite sides of the second, looked at a hundred tolerances away and then twice as far each time,
  up to the piece's length or a thousand tolerances where that is more, until both are further than
  the tolerance from it. Where one side leaves the tolerance and the other stays within it as far as
  it is looked at, or the first surface ends nearer the piece than half the distance looked at, it
  does not cross there. A point where that cannot be told otherwise counts as crossing, so the piece
  is not touching. A piece fitted short of the tolerance is looked at through its marched points
  instead of its curve. Pieces of faces marched from their leaves are touching where they are, or
  where their surfaces only touch.

- A marched piece's curve and pcurves are fitted from the same points corrected onto both surfaces,
  the curve through the points and each pcurve through their parameters on its surface, each a cubic
  with spans of its own, at most as many as the curve's for a pcurve. They share the length along
  the corrected points of the curve's last round as their `u`. A pcurve is kept where, raised onto
  its surface, it is within the tolerance of the curve at every one of those points. A pcurve on a
  plane, or one that is not within the tolerance, is fitted to the curve instead, as other pieces'
  are, and is checked against the curve at those points as well.

- A curve that is clipped to both faces (a closed piece, or a curve of faces marched from their
  leaves) is cut where it meets either face's boundary within the tolerance, by `geometry::meet`
  against each coedge's pcurve raised onto its surface, or the curve of its own that is exactly it
  (`Raised::as_free`), but for coedges along limits of the parameters: in closed form for lines,
  circles and ellipses against lines and conics (an ellipse more than 1,000 times longer than it is
  wide is searched instead, as its points from its centre would lose its precision), and by
  searching otherwise. A marched curve's chords stray from the surfaces by up to their sag, so it is
  met within the tolerance plus a quarter of its longest chord times the 0.05 rad a step may turn,
  and each meeting is refined to where the exact side of that face's boundary changes, within a
  chord either way and no further than halfway to the next meeting with that face. A meeting where
  the curve only touches a face's boundary, within a chord of a meeting where it crosses either
  face's boundary, is not a cut, as where a blend's surface leaves a face it is tangent to. An end
  of a marched piece where it was cut is then put on the boundary: at the point of the coedge,
  raised onto its surface, that is on the other surface, found by secant steps from the coedge's
  point nearest it within twice that allowance, and the piece is fitted through its points between
  the two ends, leaving out any an end was moved past. The pieces between cuts whose middles are on
  both faces, within the tolerance, are kept, those that meet as one; a piece reaching an end of the
  curve's range is kept only where that end is on both faces too. Round all of a closed curve a cut
  at its start is one too, and a closed curve cut nowhere and inside both, or kept all the way round
  between cuts where it only touches a boundary, is whole and closed; a marched one cut only where
  it touches is whole from that cut, its ends put at the tangency on the boundary within two of its
  longest chords. Each face's period window has its loops in the middle.

- Every curve `face_face_given` gives pieces of, in closed form, traced or clipped, is also cut
  where it runs through a point where either surface collapses (`Surface::singular_points`, as at a
  pole or an apex), within the tolerance and, for a marched curve, its chords' sag. No piece's
  middle is there, each piece has a pcurve of its own, and the pieces either side of such a cut are
  never one. A circle through a sphere's poles in a plane through its axis is two meridians, each
  with its exact pcurve, and a closed curve through one pole is one piece from the pole round to it,
  not closed.

- `Walls` and `RAY_DIRECTIONS` are in `geometry`. `Walls` of faces give the faces a ray crosses
  beyond the tolerance from its start, or `None` where it touches a face or meets a face's boundary,
  so that it cannot be counted. A ray touches a cylinder, sphere or cone as a line does in
  `curve_surface`. Along a surface with no closed form the ray meets the surface only within the
  parts of the face's leaves, found by Newton steps and, where they may miss one, from where the
  distance from the surface changes sign along the ray; two meetings within the tolerance along the
  ray are a touch. A meeting within the tolerance of the face's boundary in space is on it.
  `encloses` says whether faces that close round a solid hold a point, by the first of
  `RAY_DIRECTIONS` along which the ray can be counted, and `None` where none can.

- `on_one_surface(a, b, tolerance)` says whether two faces' surfaces are one where the faces
  overlap, as `face_face` finds them coincident, looking only at points of both faces: a surface may
  run on past its face, and two surfaces that are one there need not be beyond it, however large a
  box the faces are given. The points are those of a grid over each part of the first face's leaves
  whose box comes within the tolerance of a part of the second's, more than the tolerance inside the
  first face's boundary in the parameters, and whose nearest point of the second face's surface is
  more than the tolerance inside the second face's boundary; the grid has 2 steps each way, made
  twice as fine, up to 16, while fewer than four points are found, and with fewer still the faces
  are not one. A point that the second face's leaves show is further than the tolerance from it can
  only show the faces apart, and is projected only once four points are found. Two planes, or two
  cylinders, cones or tori, with a closed form are one where they keep within the tolerance of each
  other over the box where the faces' boxes overlap, or else, where their normals or axes are within
  0.05 of parallel (the sine of the angle), over the box that holds each face's parts that come
  within the tolerance of the other's, cut to the other's. Others are one where at every point the
  second surface is within the tolerance and its normal along one line with the first's, to within
  ten tolerances over half the largest part's diagonal (at least 1e-6 and at most 0.05, as sines).

- `coincident_refits(a, b, tolerance)` tests two NURBS patches whose boundaries the caller has
  already checked. It samples in both directions. At the sampled points the surfaces must be within
  the given distance and the sine of the angle between the normals at most 0.05. A small difference
  in the derivatives of two fits need not mean a difference in position.

- `curve_surface(curve, range, surface, tolerance)` gives where a curve meets a surface, in
  increasing parameter, each a `CurveSurfaceMeeting`: a `Point` (a `CurveMeeting`) or a `Stretch`
  (`t`, the curve's range in increasing order; `points`, the curve's points at its ends; `uv`, the
  surface's parameters at its points nearest them), ordered by its start; `ends` gives the point, or
  each end of the stretch as a `CurveMeeting` that does not touch. A point is where the curve passes
  from further than the tolerance on one side to further than it on the other, where it comes within
  tolerance and goes back, and at an end within tolerance. Where the one sample at an end is within
  the tolerance on the other side of the surface from the sample next to it, the curve crosses the
  surface between them: that crossing is the meeting, not the end, as where a closed curve crosses a
  surface at a small angle beside its start. On sampled curves a change in the signed distance slope
  locates a stationary point. A resolved penetration beyond normal-separation rounding gives a
  crossing on each side when both roots have consistent projections. A stationary point on the
  surface within rounding gives one touch. Other same-side approaches use a distance search. Each is
  within the tolerance of the surface's nearest point, not only along the normal there, which past a
  bounded surface's edge is not the distance from it. A line meets a plane, cylinder, sphere or cone
  in closed form: a root past an end of the range is at that end, and a line that passes a cylinder,
  sphere or cone within the tolerance, or goes no further than the tolerance past it between two
  meetings, touches it once where it comes nearest or goes furthest. Otherwise it crosses at each
  meeting, unless the sine of the angle there is under `1e-6`. A line within the tolerance of a
  plane at both ends and its middle lies on it. A line within the tolerance of a cylinder, sphere or
  cone there lies on it where it stays within the tolerance between them too: its distance from the
  surface is convex along it, so it is sampled where that allows a dip past the tolerance, down to
  steps of the rounding of its size. A line that lies on the surface, as a line in a plane or along
  a cylinder's or cone's straight direction does, meets it in one stretch over the whole range (one
  point where the range has no length). Other curves are sampled, each sample projected from the one
  before; a step between two samples on one side is halved only where their distances add up to less
  than the step and the distance turns back between them, as it must for the curve to come back to
  the surface. In a run of more than one sample within the tolerance along the normal that reaches
  an end of the range, or a sample that cannot be placed, each sample or run of samples within the
  tolerance of the surface's nearest point is a stretch, even a single sample next to ones past a
  bounded surface's edge, as a circle lying in a plane is over its whole range; each end not at an
  end of the range is where the curve leaves the tolerance, to the bisection's last step. A run with
  samples on one side of the surface at both ends is a touch or a crossing, as above, however long
  it is. `curve_surface_near` and `section_seeds_near` give only points: a line that lies on the
  surface gives them no meeting, and a sampled stretch gives them the samples at its ends. This
  keeps the Boolean's seeds as they were. `curve_surface_near` looks only along the curve's leaves
  that the parts of a face's leaves come within the tolerance of, in the surface's frame, by their
  boxes and along the plane of each part's corners; it samples them on the steps of a grid of 64
  over the whole range that they reach into, each step halved until a stretch has at least 8, so
  that where the leaves end does not move the samples, only which are looked at and how often the
  grid is halved.

- `line_surface_nearest(origin, direction, reach, surface, tolerance)` gives the meeting nearest
  `origin` of the line through it along a unit direction with a surface, within `reach` either way,
  as `curve_surface` finds the line's meetings, a stretch at its end nearer `origin`; of two equally
  near, the one ahead. Its `t` is how far along the direction it is, and it is `None` where the line
  meets the surface nowhere within reach.

- `ProjectedCurve::new(curve, surface, projection, tolerance)` projects a curve over its span onto a
  placed surface, to each point's nearest point of the surface (`Nearest`), or to the meeting
  nearest the point of the line through it along a direction (`Along`) or from an eye point
  (`From`), as `line_surface_nearest` finds it within the projection's reach. It holds a pcurve on
  the surface with the curve's `u`, within the tolerance of the true projection at the points it is
  checked at; `error` is the furthest it was found. On a plane the projection of a NURBS or a line
  is exact (`error` zero): its control points mapped, with weights changed for `From`, unless its
  control points are not all on one side of the plane through the eye parallel to the plane, when it
  is fitted. Otherwise `Nearest` is `geometry::fit_pcurve` of the curve, which refuses where the
  nearest points are not unique; `Along` and `From` fit a cubic through the projected points within
  half the tolerance and the pcurve to it within the other half. A line that meets the surface
  nowhere within reach, a point of the curve at the eye, or a direction along a plane is `Missed`.
  `ProjectedCurve` is a `Track`; `derivatives` gives the derivatives of its raised pcurve on a plane
  only; `trimmed`, `reversed` (for a line or NURBS pcurve) and `moved` keep its points;
  `approximate` is `NurbsCurve::approximate` of it.

- `ProjectedCurve::over(curve, range, ...)` is the projection of the part of the curve over `range`
  of its `u`, as `new` makes it, with `u` from zero at `range.0`; on a plane it is the exact
  projection trimmed. `ProjectedCurve::landing` gives the parts of a range over which the projection
  meets the surface, as `label_runs` finds them to steps over which the curve moves about the
  tolerance (`resolution`); `Nearest` meets it over the whole range. `Projection::meeting` is where
  one point's line meets the surface.

- `label_runs(range, resolution, label)` splits a range into runs of one value of `label`: it reads
  `label` at `RUN_SAMPLES` equal steps and halves each step between two different values until it is
  no longer than `resolution`. Each run's ends are where its value was read, so runs are apart by at
  most `resolution`; a run shorter than one step can be missed.

- `curve_face(curve, range, face, tolerance)` gives where a curve crosses a face, in increasing
  parameter order: where it passes from further than the tolerance on one side of the face's surface
  to further than it on the other, refined by bisection, and kept where the point is within the
  tolerance of the surface and on the face. A curve that comes within the tolerance of the surface
  and leaves on the side it came from touches it and does not cross; an end of the range within the
  tolerance is a crossing.

- `mesh_face(patch, isometry, other, tolerance)` gives where a mesh face's triangles meet another
  face: the indices of the triangles that lie on the other surface with a corner or their middle on
  the face (`coincident`), and the sections where the triangles not on the surface meet the face.
  Each triangle's plane meets the other surface in closed form, or by marching for surfaces with
  none; each curve is clipped where it crosses the triangle's edges, exactly for lines, circles and
  ellipses, and for a marched curve at the point of the edge on the other surface, so that the
  pieces either side of an edge meet; a closed curve inside one triangle and an edge crossed twice
  are both found. The pieces are sampled until each chord is within the tolerance (a marched piece
  until each chord's middle is within it of the point of both surfaces across it), chained by where
  their ends are, and cut where they leave the other face as `face_face` cuts a marched curve; a
  chain is closed only where it comes back to its first piece. Each has a pcurve on the other face,
  a polyline through its points' parameters run at the rate that meets each corner at the polyline's
  `u` there. A section that would need more than 2^20 points, a marched curve that stopped short or
  whose point is not found on both surfaces, or a point the other face's parameters cannot place, is
  `IntersectError::Unresolved`.
