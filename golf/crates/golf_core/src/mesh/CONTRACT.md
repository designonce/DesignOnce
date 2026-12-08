# golf_core::mesh contract

The tests in `golf_core/tests/` whose names start with `mesh_` check this contract.

## Traits

- `CurveMap::plan(from, to, tolerance)` gives the parameters an edge is sampled at, both ends
  included. A curve that does not plan itself is planned from samples: chords that stray too far at
  a quarter, a half and three quarters are split at their middles, up to six times, and the error is
  estimated as the most a chord strays there, or the chord tolerance where that is larger; an empty
  range gives its two ends with no error.
- A `SurfaceMap`'s parameters should be lengths on the surface: chords are sampled, and the shape of
  triangles judged, in them.
- `SurfaceMap::second_bounds(lo, hi)` bounds `|S_uu|`, `|S_uv|` and `|S_vv|` over a box. Where a
  surface gives them and `½·M·R²` is within the chord tolerance, a side or triangle is taken as
  within it without sampling (M is the bounds raised by their own error; R is half a side, or the
  radius of the smallest circle round a triangle, in parameters). A surface whose bounds are costly
  says so with `costly_bounds`, and its bounds are kept over cells of a power-of-two grid: each box
  asked about is covered by at most four cells at least as large as it, each computed once.
- `MeshSource` gives vertices, edges (a curve, a range and the vertices at its ends), each vertex's
  and edge's own tolerance where it has one, and faces: either a surface bounded by loops closed
  inside one period, with coedges along period cuts and poles, or triangles already made. It can say
  whether a point of a face's parameters is inside the face or on its boundary (`inside`); by
  default every point is.

## Levels

- `EdgePlans::new(source, tolerance)` plans every edge once (level 3a), and `for_edges` plans only
  those given. An edge the source cannot give is an `Edge` error.
- `mesh_face(source, face, plans, ...)` meshes one face from its loops and its edges' points alone
  (level 3b). It reads no other face. Where it needs a point on one of its edges beyond the edge's
  own, it adds an extra point `(edge, t)`, placed on the edge's curve, and lists it in `extras()`. A
  face meshed alone can have gaps against its neighbours where they added extra points. Where its
  loops cross in its parameters, each crossing chord takes extra points at the feet on its edge of
  the other loop's points beside it. A point within `1e-9` of its chord's length of its foot, and
  within the larger of `least` and the edges' tolerances, is one point of the mesh with the foot; a
  foot that near an end of the chord, or a point that near an end with no foot inside the chord, is
  one point with that end, as where two loops touch at a point of both that is no vertex. Two chords
  from one point that leave it the same way, the sine of the angle between them in the face's
  parameters under `1e-9`, as the chords of two circles touching inside each other and sampled at
  the same angles do, cross.
- `stitch(source, plans, faces, least, tolerance)` joins the face meshes (level 3c). Each edge's
  extra points from all its faces are sorted by `t` and merged where they are within the edge's own
  tolerance, or `least` where that is larger, in space with no planned point between, keeping the
  smallest `t`. Points a face found to be one point are one point of the mesh. Each face takes the
  merged points it lacks by splitting the chords they lie on; where a split would fold a triangle,
  the triangles beside the chord are triangulated again with the point on the boundary, unless the
  point is outside the face beyond the chord's ends, or its sides to the chord's ends would cross
  the face's boundary, leave a vertex of the face outside it, or need more than 16 triangles or ones
  with a vertex inside them. Each face then flips inside itself only. Faces are given as `Cow`s, and
  only a face offered a point it lacks or with a side split is copied. A point a face cannot take is
  a `Stitch` error naming the face, the edge and why. `stitch_partial` leaves such a point out of
  the face, which keeps the chord across it, and lists it as a `NotJoined` with its parameter on the
  edge; `NotJoined::error` is the error `stitch` gives for it, and its mesh is `stitch`'s wherever
  `stitch` succeeds. Two faces' sides between the same two points of the mesh, one of them along no
  edge, are separated by a point; two sides of one face between the same points, as from two places
  of an apex, are not. Last, a triangle whose facet, with its corners at their places in the mesh,
  faces against its surface's normal at a corner is turned back by flipping one of its sides where
  both triangles that makes face with the surface and the new side does not join two points other
  faces use, else by moving a corner that is the face's own point to the middle of those joined to
  it, where no triangle round it then faces against it; a face no flip or move turns back keeps the
  triangle.
- `mesh(source, plans, least, tolerance)` is the last two in order, with the plans given, and also
  returns the faces left with sides over the tolerance, which refinement could not split, and how
  many, and the largest `FaceMesh::error` of the faces it meshed. The same source gives the same
  mesh on every run. A face reaching the vertex limit and one whose refinement stalls are separate
  errors. Refinement does not split an inside side at a point within a millionth of the side's
  length of a corner across it: it flips the side to that corner where the face's rule takes the
  other diagonal, and otherwise leaves the side. Where either diagonal of a quad leaves a sliver, a
  triangle whose area in parameters, doubled, is at most a millionth of its longest side squared,
  the rule takes the diagonal whose flatter triangle is less flat, so that a face narrower than that
  still flips its long sides across. A corner is near a side's middle where, in parameters, its foot
  on the side is on the side's middle half and it is at most a twentieth of the side's length from
  it. Of a quad's two diagonals, the face's rule does not keep one with a corner near its middle
  where the other has none, so that refinement does not split a side next to a corner and then each
  new side next to the last point. This applies to inside sides only. Nor does it split a side at a
  point the source's `inside` puts outside the face: it leaves the side. A chord of an edge on the
  face's boundary is split where the surface along the straight line between its ends in the face's
  parameters strays from it by more than the chord tolerance, as near a pole, or where the surface's
  normal turns between its ends by more than the angle and it is longer than the chord tolerance, as
  along a straight edge of a twisted surface. Once refinement needs no more splits, each chord of an
  edge on the face's boundary that it could not split, as the edge's point would fold a triangle,
  and whose facets still stray over the tolerance, takes the point by triangulating the triangles
  beside it again, as stitching does, unless a corner of the triangle beside it is on a run along a
  pole; refinement then goes on. Each chord is tried so once. A split helps where it takes the
  side's halves, where the side is over the tolerance, or else the four triangles round the new
  point, down to at most nine tenths of the excess of the side or of the two triangles it replaces,
  and turns none of them against the surface. Refinement makes at most five splits in a row that do
  not help on the way to a point, counted from the ends of the side it splits, and leaves the side
  where a split would be the sixth. Where a face of no width is left without triangles, only the
  faces of no width, those with an edge beside them and those that failed are meshed again; the rest
  keep their first meshes. A face is of no width where its loops pass at most two vertices and its
  edges' middles are within the chord of each other on any try, before or after its edges are
  sampled more finely to try it again.
- `join_partial(source, plans, faces, least, tolerance, track)` is `stitch_partial`, after which
  each face that could not take points its neighbours added is meshed again with them from the
  start, and the faces are stitched again where that leaves fewer points out. It returns the
  stitching with the faces it joined.
- `mesh_partial(source, plans, least, tolerance, track)` leaves each face that fails without
  triangles and lists it in `failed` with its error, and joins the rest by `join_partial`, listing
  the points not joined; any other face left with no triangles, other than one of no width, follows
  in `failed` as `Omitted`. Where `mesh` succeeds it gives the same mesh, faces over the tolerance
  and error, and with `track` the same provenance. `PartialMesh::whole` is `Ok` where `mesh`
  succeeds, else `mesh`'s error: the first face that failed, else the first point not joined, else
  what `accept` finds.
- Each point along an edge in a face's boundary is the copy in its parameters nearest the point
  before it, so a loop of one closed edge stays on one copy however far round it reaches.
- A coedge's point in the face's parameters is the pcurve's at `t` moved by at most the larger
  distance between the pcurve's ends and the covertices, so that the loop closes exactly at them.
- A face using one edge twice takes a point of the edge on the use nearer it, and a vertex its loops
  pass in two places a width of the face apart, as at the seam of a surface closed on itself with no
  period, is two points of its parameters. Two places of one vertex, or of one point of an edge, are
  one point of the parameters only where they are within its own tolerance, or `least` where that is
  larger, in space. `FaceMesh::is_proven` says whether every side and triangle was found within the
  chord by a proven bound. `FaceMesh::error` bounds how far the face's facets can be from its
  surface once joined: the chord tolerance (none where no chord was asked for or sides were left
  over it), plus the most a point of its boundary, as the body's vertex or a point on the edge's
  curve, is from the surface at its parameters, plus how far stitching can move its extra and pole
  points in merging them. It is estimated, as the boundary is measured only at the face's own
  points.
- `accept(source, mesh, left_out)` is run on every mesh `mesh` returns: every face has triangles but
  those left out for having no width, and `Mesh::issues` reports nothing, with the rule for a closed
  body where `MeshSource::closed` says the source is one. `omitted(source, mesh, known)` lists the
  faces with no triangles, in the source's order, but those in `known`.

## The mesh

- Faces meeting along an edge share every point along it; where the source is closed, every side is
  used once each way.
- `Mesh::issues(closed)` lists what keeps a mesh from being a valid surface: points that are not
  finite, triangles naming missing or repeated points, triangles collapsed onto a line in space,
  sides used other than once each way (closed) or more than once in one direction (a sheet), and
  points round which the triangles form more than one fan. `open_edges` alone cannot see a side used
  twice each way.
- Every corner of a face's triangles is on its surface. The middle of each side, taken in
  parameters, is within the chord tolerance of the surface, proven by `½·M·R²` or sampled; each
  triangle is within it by `½·M·R²`, or by its centroid and the peak of the quadratic through its
  corners and its sides' middles.
- Triangles face the same way as their faces' normals; each corner's normal is its surface's unit
  normal there, against it where the face runs against its surface. A corner with none, as at a
  pole, takes the facet's, or where the facet has no area the surface's at the triangle's middle.
- A point at a pole or an apex within the vertex's own tolerance of a body vertex, or `least` where
  that is larger, is that vertex; other pole points within `least` of each other are one point.
- Triangulated faces are passed through. Their points that are body vertices, or that are exactly
  another point of the mesh, become those points. Each triangle is split at the points of the mesh
  its neighbours put along its sides: a fan from the opposite corner where one side has any, and
  from a new point at its centre where more do. Where several edges join a side's ends, the side
  takes the points of the edge whose points stray least from it. So a mesh face beside an analytic
  one leaves no T-junction, and an edge split for `max_length` leaves no point unused. A triangle
  with a corner that is not one of its face's points is a `Triangulation` error, whose reason says
  why a face could not be triangulated.

## Provenance

- `stitch_with_provenance` and `mesh_with_provenance` give the mesh `stitch` and `mesh` give, with a
  `Provenance`. Their meshes are equal to those of `stitch` and `mesh`; those functions are
  unchanged.
- `Provenance::origins` has one `PointOrigin` for each of `Mesh::positions`: `Vertex(v)` for a body
  vertex; `Edge { edge, t }` for a point on an edge's curve at parameter `t`, whether the edge's own
  plan or an extra point that faces added and stitching merged; `Pole` for a pole or apex that is no
  vertex; `Interior { face }` for a face's own point, or a point of a triangulated face that is no
  vertex or other point of the mesh. A point on an edge has one origin, so every face using the edge
  reports the same `edge` and `t` for it.
- `Provenance::corner_uvs` has one entry for each of `Mesh::triangles`, in its order. For a triangle
  of a surface face it is the parameters in the face's surface of the triangle's corners, in the
  order of `Triangle::vertices` (reversed with them for a face against its surface). It is `None`
  for a triangle of a triangulated face.
- `Provenance::dropped` lists the triangles of surface faces left out of `Mesh::triangles` because
  two or three of their corners are one point of the mesh, as along an apex or a pole, in the order
  they were left out. Each entry has the `face`, its three corners `vertices` as indices of
  `Mesh::positions` and their `uvs`, in the order a kept triangle would have (reversed with them for
  a face against its surface), with the window rule below. A body with no singular coedge gives an
  empty list. `Mesh`, `origins` and `corner_uvs` are the same with or without it.
- Each triangle's corners are moved together by whole periods so that the triangle's middle (the
  mean of its three corners) is in the face's window on each periodic axis. The window is the
  half-open range from `start` up to but not including `start + period`. `start` is the least coedge
  start of any of the face's loops on that axis, or zero for a face with no loops, such as a whole
  torus. A middle exactly at `start + period` is moved to `start`. The rule applies to the middle
  only: a triangle that crosses the window's end has some corners at or beyond `start + period`, or
  before `start` for the other end. Only a triangle wholly inside the window has all its corners in
  it. The corners are the surface points at the parameters, to the mesher's tolerance: a vertex's
  and an edge point's position is its vertex's or its curve's, which lie on the surface within the
  vertex's or edge's tolerance. A point on a period cut (a seam point) has one point of the mesh and
  a different parameter in the triangles on either side of the cut: near `start` on one side and
  near `start + period` on the other.
- On a periodic axis each exported corner parameter is a whole number of `period / 2^40` steps, to
  the rounding of its f64 product and window shift: its distance from a whole number of steps is at
  most 2^-8 of a step. The two copies of a seam point differ by exactly 2^40 steps.
