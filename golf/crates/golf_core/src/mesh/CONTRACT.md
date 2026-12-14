# golf_core::mesh contract

The tests in `golf_core/tests/` whose names start with `mesh_` check this contract, on parts read
through `MeshScope`.

## Levels

- `MeshScope::of_owner(part, owner, uv)` covers one body, sheet or wireframe: its vertices, edges
  and faces. It reads each face once: a surface bounded by its domain's loops, closed inside one
  period, with coedges along period cuts and poles, or a mesh face's triangles. A face whose domain
  cannot be read, as it has none or it names an edge or a vertex bound to no record, is listed in
  `unread`, in key order, with a `Domain` error naming that record, and is not meshed. A part that
  cannot be read, an owner it does not have and a face whose query cannot be opened are an `Access`
  error. `MeshScope::of_owner_faces(part, owner, faces, uv)` covers some of the owner's faces, with
  its vertices and edges; a face that is not the owner's is an `Access` error. `free_edges` are the
  edges of a sheet that its faces use once, counting coedges; a body and a wireframe have none.
- A face's surface is bounded by `Surface::second_bounds`, which bounds `|S_uu|`, `|S_uv|` and
  `|S_vv|` over a box. Where `½·M·R²` is within the chord tolerance, a side or triangle is taken as
  within it without sampling (M is the bounds; R is half a side, or the radius of the smallest
  circle round a triangle, in parameters). The bounds of a surface whose bounds are costly
  (`Surface::costly_bounds`) are kept over cells of a power-of-two grid: each box asked about is
  covered by at most four cells at least as large as it, each computed once.
- `EdgePlans::plan(part, members, edges, tolerance)` plans each of `edges` once (level 3a), an edge
  named twice included: it takes the plan the part keeps for the tolerance and the edge's range, or
  else the parameters the edge's curve plans, both ends included. `Planned::made` holds the plans it
  made, each edge once; planning keeps none of them on the part. `plan_all` plans every edge of
  `members`. The plans' vertices are `members.vertices`, and each vertex and edge has its own
  tolerance. An edge or a vertex the part does not have is an `Access` error.
  `from_plans(part, members, plans)` takes the plans it is given as they are.
- `mesh_face(scope, face, plans, ...)` meshes one face from its loops and its edges' points alone
  (level 3b). It reads no other face. Where it needs a point on one of its edges beyond the edge's
  own, it adds an extra point `(edge, t)`, placed on the edge's curve, and lists it in `extras()`; a
  point it asked for that none of its chords along the edge could take is not listed. A face meshed
  alone can have gaps against its neighbours where they added extra points. Where its loops cross in
  its parameters, each crossing chord takes extra points at the feet on its edge of the other loop's
  points beside it. A point within `1e-9` of its chord's length of its foot, and within the larger
  of `least` and the edges' tolerances, is one point of the mesh with the foot; a foot that near an
  end of the chord, or a point that near an end with no foot inside the chord, is one point with
  that end, as where two loops touch at a point of both that is no vertex. Two chords from one point
  that leave it the same way, the sine of the angle between them in the face's parameters under
  `1e-9`, as the chords of two circles touching inside each other and sampled at the same angles do,
  cross.
- `stitch_partial(scope, plans, faces, least, tolerance, track)` joins the face meshes (level 3c).
  Each edge's extra points from all its faces are sorted by `t` and merged where they are within the
  edge's own tolerance, or `least` where that is larger, in space with no planned point between,
  keeping the smallest `t`. Points a face found to be one point are one point of the mesh. Each face
  takes the merged points it lacks by splitting the chords they lie on; where a split would fold a
  triangle, the triangles beside the chord are triangulated again with the point on the boundary,
  unless the point is outside the face beyond the chord's ends, or its sides to the chord's ends
  would cross the face's boundary, leave a vertex of the face outside it, or need more than 16
  triangles or ones with a vertex inside them. A point a face cannot take is left out of the face,
  which keeps the chord across it, and listed in `Stitched::not_joined` as a `NotJoined` naming the
  face, the edge, its parameter on the edge and why; `NotJoined::error` is the `Stitch` error for
  it. Joining itself cannot fail. With `track`, the stitching has its `Provenance`, and its mesh is
  the same as without. Two sides of one face between the same two points of the mesh, as from two
  places of an apex, are kept. Last, a triangle whose facet, with its corners at their places in the
  mesh, faces against its surface's normal at a corner is turned back by flipping one of its sides
  where both triangles that makes face with the surface and the new side does not join two points
  other faces use, else by moving a corner that is the face's own point to the middle of those
  joined to it, where no triangle round it then faces against it; a face no flip or move turns back
  keeps the triangle.
- `mesh_scope(scope, plans, least, tolerance, track)` is the last two in order, with the plans
  given, and returns a `BodyMesh`, with the `Provenance` where `track` is true. A face that cannot
  be meshed is left without triangles and listed in `failed` with its error, after the faces the
  scope could not read, each in key order; the rest are joined by `join_partial`, and the points not
  joined listed in `not_joined`; any other face left with no triangles, other than one of no width,
  follows in `failed` as `Omitted`. `over_tolerance` lists the faces left with sides over the
  tolerance, which refinement could not split, and how many; `issues` lists what `rule.issues` finds
  on the mesh, by the owner's kind (below). `made` counts the faces it meshed, each once. The same
  scope gives the same mesh on every run. `BodyMesh::whole` is `Ok` where every face has triangles
  but those of no width, every point is joined and no issue is listed; else, in this order, the
  first entry of `failed` that is not `Omitted`, the first point not joined, the first `Omitted`
  face, or `Invalid` with the issues. Refinement does not split an inside side at a point within a
  millionth of the side's length of a corner across it: it flips the side to that corner where the
  face's rule takes the other diagonal, and otherwise leaves the side. Where either diagonal of a
  quad leaves a sliver, a triangle whose area in parameters, doubled, is at most a millionth of its
  longest side squared, the rule takes the diagonal whose flatter triangle is less flat, so that a
  face narrower than that still flips its long sides across. A corner is near a side's middle where,
  in parameters, its foot on the side is on the side's middle half and it is at most a twentieth of
  the side's length from it. Of a quad's two diagonals, the face's rule does not keep one with a
  corner near its middle where the other has none, so that refinement does not split a side next to
  a corner and then each new side next to the last point. This applies to inside sides only. Nor
  does it split a side at a point outside the face, by its loops in any period: it leaves the side.
  A chord of an edge on the face's boundary is split where the surface along the straight line
  between its ends in the face's parameters strays from it by more than the chord tolerance, as near
  a pole, or where the surface's normal turns between its ends by more than the angle and it is
  longer than the chord tolerance, as along a straight edge of a twisted surface. Once refinement
  needs no more splits, each chord of an edge on the face's boundary that it could not split, as the
  edge's point would fold a triangle, and whose facets still stray over the tolerance, takes the
  point by triangulating the triangles beside it again, as stitching does, unless a corner of the
  triangle beside it is on a run along a pole; refinement then goes on. Each chord is tried so once.
  A split helps where it takes the side's halves, where the side is over the tolerance, or else the
  four triangles round the new point, down to at most nine tenths of the excess of the side or of
  the two triangles it replaces. Refinement makes at most five splits in a row that do not help on
  the way to a point, counted from the ends of the side it splits, and leaves the side where a split
  would be the sixth. Where a face of no width is left without triangles, only the faces of no
  width, those with an edge beside them and those that failed are meshed again; the rest keep their
  first meshes. A face is of no width where its loops pass at most two vertices and its edges'
  middles are within the chord of each other on any try, before or after its edges are sampled more
  finely to try it again.
- `join_partial(scope, plans, faces, least, tolerance, track)` is `stitch_partial`, after which each
  face that could not take points its neighbours added is meshed again with them from the start, and
  the faces are stitched again where that leaves fewer points out. It returns the stitching with the
  faces it joined.
- Each point along an edge in a face's boundary is the copy in its parameters nearest the point
  before it, so a loop of one closed edge stays on one copy however far round it reaches.
- A coedge's point in the face's parameters is the pcurve's at `t` moved by at most the larger
  distance between the pcurve's ends and the covertices, so that the loop closes exactly at them.
- Two places of one vertex, or of one point of an edge, are one point of the parameters only where
  they are within its own tolerance, or `least` where that is larger, in space.
  `FaceMesh::is_proven` says whether every side and triangle was found within the chord by a proven
  bound. `FaceMesh::error` bounds how far the face's facets can be from its surface once joined: the
  chord tolerance (none where no chord was asked for or sides were left over it), plus the most a
  point of its boundary, as the body's vertex or a point on the edge's curve, is from the surface at
  its parameters, plus how far stitching can move its extra and pole points in merging them. It is
  estimated, as the boundary is measured only at the face's own points.

## The mesh

- Faces meeting along an edge share every point along it.
- `Mesh::issues()` lists what keeps a mesh from being a closed surface: points that are not finite,
  triangles naming missing or repeated points, triangles collapsed onto a line in space, sides used
  other than once each way, and points round which the triangles form more than one fan.
  `open_edges` alone cannot see a side used twice each way.
- An owner's issues are by its kind. A body is expected closed: every side not used once each way is
  an issue, so an open body's boundary is listed. A sheet may use a side once where it runs along
  one of its free edges, that is, where its two points are next to each other in that edge's points
  of the mesh in order along it (its ends, its planned points and the extra points faces added); any
  other side used once, as one across a face between two points of one free edge, is an issue. A
  wireframe has no faces, so its mesh has no triangles and no issues; it holds the wireframe's
  vertices and its edges' planned points. Stitching gives this as a `SideRule` with the mesh
  (`Stitched::rule`, `BodyMesh::rule`): `SideRule::issues(mesh)` is `Mesh::issues` without each side
  used once that the rule allows. `SideRule::with_points_joined(one)` is the rule for a copy of the
  mesh in which point `i` has become point `one[i]`, leaving out a side whose two ends become one.
- Every corner of a face's triangles is on its surface. The middle of each side, taken in
  parameters, is within the chord tolerance of the surface, proven by `½·M·R²` or sampled; each
  triangle is within it by `½·M·R²`, or by its centroid and the peak of the quadratic through its
  corners and its sides' middles.
- Triangles face the same way as their faces' normals; each corner's normal is its surface's unit
  normal there, against it where the face runs against its surface. A corner with none, as at a
  pole, takes the facet's, or where the facet has no area the surface's at the triangle's middle.
- A point at a pole or an apex within the vertex's own tolerance of a body vertex, or `least` where
  that is larger, is that vertex; other pole points within `least` of each other are one point.
- Triangulated faces are passed through. Their points that their domains matched to body vertices or
  to their edges' corners, or that are exactly another point of the mesh, become those points. Each
  triangle is split at the points of the mesh its neighbours put along its sides: a fan from the
  opposite corner where one side has any, and from a new point at its centre where more do. Where
  several edges join a side's ends, the side takes the points of the edge whose points stray least
  from it. So a mesh face beside an analytic one leaves no T-junction, and an edge split for
  `max_length` leaves no point unused.

## Provenance

- `stitch_partial` and `mesh_scope` give a `Provenance` where `track` is true; their meshes are the
  same as without it.
- `Provenance` names the part's records by their keys: `VertexKey`, `EdgeKey` and `FaceKey`.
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

## Parts

A request meshes one body, sheet or wireframe of a `part::Part`: its faces read once as a
`MeshScope`, with its edge points (level 3a) and face meshes (level 3b) kept on the part.

- A request reads each face once, by its key. A face's loops come from its domain (level 2). An
  edge's point in a face's parameters comes from the coedge's pcurve (`UvSource::Pcurve`) or from
  projecting the edge's point onto the surface (`UvSource::Lower`). A point of a face's parameters
  is inside it unless `geometry::locate` on its domain, within a rounding of the size of its
  parameters, puts each copy of the point by whole periods in the window of the face's loops
  outside. A copy on an edge of the window has a copy on the other edge too, as a point on the seam
  of a face that wraps a whole period does. A face with no domain in its parameters holds every
  point.
- Every error is a `MeshError`. An error reading the part, planning its edges or reading what is
  kept on it is `MeshError::Access`, the access error itself.
- A request meshes one owner: a body, a sheet or a wireframe, given as an `Owner` or a key of one.
  `mesh(part, owner, tolerance, uv)` reads each of the owner's faces' domains once and plans its
  edges once, meshes each face on its own, in parallel, and joins them by `join_partial`, mesh faces
  among them; points merge within each vertex's and edge's own tolerance, and at least the base
  tolerance; the result is the same on every run, and `open_edges` lists any edge left unpaired. It
  makes no request for any other owner of the part, and keeps nothing for one.
- A request returns `Err` only where the part cannot be read or planned: an ended edit, an owner or
  face the part does not have, or a face whose query cannot be opened. Otherwise it returns a
  `BodyMesh`, whatever gaps the mesh has. It leaves each face whose domain cannot be read (it has
  none, or it names an edge or a vertex bound to no record), or that cannot be meshed, without
  triangles and lists it in `failed` with its error: those whose domain cannot be read first, then
  those that cannot be meshed, each in key order, then any other face left with no triangles as
  `Omitted`. It leaves each point a face cannot take out of that face and lists it in `not_joined`.
  `issues` lists what keeps the mesh from being the surface the owner's kind expects, by `rule`, as
  under "The mesh": a body's mesh is expected closed, so an open body's boundary is an issue; a
  sheet's may be open along its free edges only.
- `BodyMesh::whole` is the check for a consumer that needs the mesh whole: `Ok` where the three
  lists are empty, else the first face whose domain cannot be read or that cannot be meshed, else
  the first point not joined, else the first face left with no triangles, else `Invalid` with the
  issues. For a body, whole means closed. `deviation` is `None` where `failed` or `not_joined` is
  not empty; a mesh whose only fault is its issues keeps its deviation and record.
- `mesh` gives the mesh in the part's frame, and lists its issues on the placed points, so a
  triangle that collapses only once placed is an issue there. `mesh_local` gives it in the owner's
  own frame, for display with a separate placement, with its issues listed on those points.
- `join_owners(results, tolerance)` joins meshes already made, in order, into a `PartMesh`, with
  `Mesh::extend`: each mesh's points and triangles after the last's, its issues moved by the points
  and triangles before it and then sorted, stably, by kind in the order `Mesh::issues` lists them,
  and its rule moved by the points before it and joined to the others'. The deviation is `None`
  where any is, else the largest; with no mesh, zero for a chord above zero. It returns the first
  error it reads, or `PointLimit` where the points would pass `u32::MAX`, and reads no result after
  it.
- An edge's points are kept as parameters along its curve (`Part::edge_plans`), not as points in the
  body's frame, and a kept plan is used only for the same range and tolerance. A request plans its
  edges with `EdgePlans::plan` before it meshes any face, and keeps the plans it made for an owner
  only where it keeps that owner's face meshes. A moved body transfers completed plans; cold and
  late plans compute independently. An edit that changes only an edge's placement keeps its plans. A
  move drops every face mesh.
- A kept face mesh is reused only when its embedded face key, tolerance and UV source match the
  request. A colour edit keeps the same face key and mesh. When a mesh transfers to a new face key,
  it is rebound to the face's current edges and vertices through `geometry::BoundaryReplacements`,
  which pairs the coedges of the boundary the mesh was made with and the current one in order. Where
  the boundaries have different numbers of coedges, a record would be replaced by two or two by one,
  or the mesh names a record with no replacement, the mesh is not used: the face is meshed again and
  the new mesh is kept where the request keeps what it made. A mesh that holds a vertex outside its
  face's boundary, as where a point at a pole or apex took another face's vertex, is always meshed
  again when its face key changes.
- `base_tolerance(part, owner)` uses one hundredth of the diagonal of that owner's local box and an
  angle of half a radian, whatever its placement. The minimum diagonal is one micrometre, and an
  owner with no box uses a one-millimetre diagonal.
- Each edge and face keeps two results (`part::Kept`): the base result, at its owner's base
  tolerance, and the refined result, which a request at any other tolerance replaces. A request at
  either tolerance reuses them, lent to stitching without being copied, and `BodyMesh::made` counts
  the faces meshed instead. Where a face of no width is left without triangles, the faces of no
  width, those beside them and those that failed are meshed again, and the others are joined as they
  were made or found kept; `made` counts each face meshed for the request once. A face that
  `join_partial` meshes again with its neighbours' points is not kept, as that mesh depends on the
  faces beside it, nor counted in `made`; it is meshed again on each request. Every result is made
  from the domains and the edges' points for its own tolerance, so it is the same whatever was asked
  before, on any number of threads and with the faces in any order. A request that keeps nothing for
  an owner leaves both its results as they were; requests from several threads each get their own.
  An edit drops them as it drops any derived data, so raising a vertex's tolerance meshes only the
  faces at it again. `mesh_faces(part, owner, faces, tolerance, uv)` meshes and keeps just those
  faces of the owner, planning only their edges, and returns `FacesMeshed`: how many it meshed, and
  the faces it could not read or mesh, in key order, each with its error. Where any is listed it
  keeps nothing. A face that is not the owner's is `MeshError::Access`.
- `edge_lines(part, owner, tolerance)` gives each edge of the owner with its points in the part's
  frame, at the parameters a request at `tolerance` plans for it; `edge_lines_local` gives them in
  the owner's own frame. They read no face.
- A part's cache snapshot (`Part::snapshot_caches`) saves both kept results of each edge and face.
  After a restore, the mesher reuses each plan and face mesh under the same conditions as before the
  snapshot, and plans no edge again.
- `BodyMesh::deviation` is the largest of the edge plans' error, each face mesh's `FaceMesh::error`
  (the chord tolerance plus how far its boundary points are from its surface and how far merging
  moves them), and for each mesh face the largest tolerance of its edges and their vertices, or how
  far its points matched to vertices or to its edges' corners are from them where that is more, as
  its points move by up to that in being joined. It is estimated, as the faces' boundaries are
  measured only at their own points. It is `None`, unknown, where no chord was asked for (a chord of
  zero), a face was left with sides over the tolerance, or no bound was found; the faces over the
  tolerance are listed in `over_tolerance`, and `record` holds the mesh's approximation against the
  chord asked for, or against none where none was.
- A request keeps the face meshes it made or rebound and the edge plans it made for an owner where
  every face of that owner was meshed on its own, none failed and none had no width, and no point
  was left out, whatever the issues of its mesh: a face's own mesh and an edge's plan do not depend
  on whether the owner's sides close, and the joined mesh is never kept. So an open body, a sheet
  with a hole in it and a body whose joined mesh has issues are meshed once and found kept at the
  next request. Each owner of a part is kept or not on its own.
- A mesh face's own triangles are passed through, turned over where the face runs against them. The
  points its domain matched to its coedges' starts, and only those, are joined to their vertices;
  those it matched to its edges' corners are joined to the edges' points there. So the sides along a
  sheet's free edge share its planned points, also where a patch point is not exactly its corner,
  and give no issue beyond the sheet's own free sides.
- `mesh_local_with_provenance(part, owner, tolerance, uv)` gives the `BodyMesh` that `mesh_local`
  gives, which is unchanged, with its `Provenance`, which names the part's `VertexKey`, `EdgeKey`
  and `FaceKey`: where each point and each triangle's corner parameters came from, as under
  "Provenance", including `dropped`, the triangles of surface faces left out of the mesh because two
  of their corners are one point, as at an apex. It keeps the same results `mesh` keeps.
