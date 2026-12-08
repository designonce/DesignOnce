# golf_inspect contract

## Requests

- An occurrence gives a part, an identifier and a rigid placement into the report's frame. Keys are
  looked up in their occurrence's part.
- These reject the whole request: two occurrences or selections with the same identifier, a
  placement that is not a finite rigid transform, invalid precision options or tolerances (an
  angular tolerance must be at most 90 degrees), and an explicit pair that names an unknown
  selection.
- These give a diagnostic for one selection, and the rest of the report goes on: a missing
  occurrence, a versioned entity key that no longer resolves, or a parameter outside its edge's
  range or face's trim.
- With no explicit pairs, a request of exactly two selections measures them as a pair. Three
  selections never make a pair, even when one of them fails. Explicit pairs name selection IDs.
  Items are reported in selection order.
- A diagnostic of the whole request, such as the search limit, names no selection.

## Distances

- An edge is measured over its recorded range. A free curve (`Target::Curve`) is curves that are no
  part's edges, each measured over its range as an edge is; its witnesses name no entity, and a
  range outside its curve's span gives a diagnostic. A face is measured over its trimmed surface
  domain, holes and separate pieces included. A point on a face's boundary is on the face's own
  pcurve, which can differ from the edge's 3D curve by up to the input tolerance.
- The minimum distance between selections is the distance between their boundaries, for whole parts
  too: a part inside another is a positive distance from it. Distances do not show whether solids
  overlap or how deep.
- Each point of a distance (a witness) names its selection, its occurrence and the vertex, edge or
  face it is on, in the part's coordinates and in the report's. It gives the edge or face parameter,
  or mesh triangle, where there is one. A free point has no occurrence. Work is done in the first
  selection's frame, so distances, coordinate deltas and part coordinates keep small gaps under a
  large shared translation; report coordinates can still round two near points to one.
- Minimum and maximum distances in general, lengths, extents and centroids are estimates, with no
  proof of a global optimum or a bound on the error. Each start of the distance search is refined by
  Newton steps on both points together, so two curved faces close to touching converge to their gap.
  A point on a face's boundary moves along its boundary edge, and a point on a mesh does not move.
  Dimensions of analytic surfaces are closed forms. A witness on a face either passes the face's
  trim test or is on its boundary.
- An infinite axis or plane has no finite maximum distance to another target that is not empty. A
  minimum distance of zero is a measurement; a positive gap is never rounded to zero.
- Datum directions that differ only by rounding count as parallel.

## Relations between two selections

- `Angle` is between the selections' directions, from 0 to 90 degrees. A plane's direction is its
  normal and an axis's is along it. A circular edge's direction is its axis, normal to its plane, as
  for a cylinder: a circle is at 90 degrees to the plane it lies in and at 0 degrees to the cylinder
  it lies on.
- Two axes are parallel when the angle between them is within the angular tolerance.
  `AxisSeparation` is then their perpendicular distance; otherwise it is the distance between their
  nearest points. Axes that are parallel and within the distance tolerance of each other also give
  `AxialOffset` and, for two radii, `RadiusDifference`.
- `PlaneSeparation` is a reference gap between planes within the angular tolerance of parallel: the
  midpoint of their origins is projected onto each plane, and the gap is between the two
  projections. Swapping the selections swaps the witnesses and keeps the gap. For parallel planes it
  is their perpendicular distance.
- Relations are closed forms, except `AxialOffset` between faces: a face's axis is placed at the
  middle of the face's extent along it, which is an estimate.

## Properties

- Selected geometry reports what applies to it: length, face area, extents along the surface's axes,
  the dimensions of analytic curves and surfaces, axes and centres. Part extents are along the
  part's axes. A face normal or edge tangent at a picked point is a unit vector, and absent where it
  is not defined.
- A cone's radii over a face are its smallest and largest distances from the axis.
- Lengths are in millimetres, areas in square millimetres, volumes in cubic millimetres and angles
  in degrees, and so is the angular tolerance. Each measurement exposes its unit as `mm`, `mm²`,
  `mm³`, `°`, `count` or `unitless` (for `Inward`).
- Values keep full floating-point precision. The options set a target accuracy for estimates: three
  significant figures by default, with a separate smallest increment near zero for each quantity.
  The target is one tenth of the larger of the two. This sets how hard estimates work; it does not
  round values or prove their accuracy.

## Areas, volumes and totals

- Areas and volumes use each face's cached integrals. Volumes and centres use the same body grouping
  and contributing face boxes as part mass properties. Each body's volume error includes
  integration, placement rounding and the larger of the trim strip and residual vector area
  estimates. `EstimatedTargetMet` means the estimated error is within the target. A centroid has no
  reported error.
- A volume is only reported as `Volume` when the caller states that the part is closed, faces
  outward and has its shells correctly nested. Otherwise the boundary integral is reported as an
  `Unchecked` `SignedVolume`, and the volume total is incomplete. An owned open sheet body
  contributes zero signed volume. Loose faces contribute their signed integral about their shared
  box centre. Inspection does not check the caller's statement.
- Totals count each edge or face of an occurrence once: selecting a part and one of its faces counts
  that face's area once. Different occurrences count separately, even where they overlap. A total
  names its source selections, and is marked incomplete when one of them fails.

## Work limits

- One search budget is shared by all pairs. It counts the search's own steps and its calls to
  projections and curve queries, but not the work inside those calls.
- Face integrals have their own limit. Each face of a part is integrated at most once per request,
  even when the part has already cached it. A face's domain is made when its part is built, so
  reading it costs nothing. The limits do not bound time or memory spent in existing operations.
- When a limit is reached, the report keeps the properties already known and the best candidates
  found. `WorkLimit` marks a spent search budget; `Incomplete` marks missing contributors, or a
  maximum distance whose search for a farthest point on a surface was crowded
  (`inspection::Distance::crowded`), so that a greater distance may be missing.
- A mesh face is measured on its own triangles. Queries between a mesh and a curved face use the
  triangles and the exact surface, without meshing the surface. No query makes body meshes.
