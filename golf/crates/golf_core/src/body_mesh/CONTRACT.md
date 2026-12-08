# golf_core::body_mesh contract

The tests in `golf_core/tests/` whose names start with `body_mesh_` check this contract.

- `BodySource` presents a body's vertices, edges and faces by their keys. A face's loops come from
  its domain (level 2). An edge's point in a face's parameters comes from the coedge's pcurve
  (`UvSource::Pcurve`) or from projecting the edge's point onto the surface (`UvSource::Lower`). It
  says the body is closed where it has faces, every edge is used by two coedges, and every face
  without loops is closed on its own: a surface face bounded by period cuts and poles alone, such as
  a whole torus, or a mesh face whose triangles have no boundary. A point of a face's parameters is
  inside it unless `geometry::locate` on its domain, within a rounding of the size of its
  parameters, puts each copy of the point by whole periods in the window of the face's loops
  outside. A copy on an edge of the window has a copy on the other edge too, as a point on the seam
  of a face that wraps a whole period does. A face with no domain in its parameters holds every
  point. `BodySource::new` reuses the edge points kept on the body and keeps none it plans.
- `mesh(body, tolerance, uv)` computes every face's domain in parallel and fails, naming the face,
  where one has none. It plans the edges once, meshes each face on its own, in parallel, and joins
  them by `mesh::join_partial`, mesh faces among them; points merge within each vertex's and edge's
  own tolerance, and at least the base tolerance; the result is the same on every run, and
  `open_edges` lists any edge left unpaired.
- `mesh_partial(body, tolerance, uv)` leaves each face with no domain, or that cannot be meshed,
  without triangles and lists it in `BodyMesh::failed` with its error (those with no domain first,
  then the rest, each in key order, then any other face left with no triangles as `Omitted`); it
  leaves each point a face cannot take out of that face and lists it in `not_joined`. Where `mesh`
  succeeds it gives the same mesh, and both lists are empty. Its `deviation` is `None` where either
  list is not. It keeps what it made only where `mesh` would have succeeded.
- An edge's points are kept as parameters along its curve (`Part::edge_parameters`), not as points
  in the body's frame, and a kept plan is used only for the same range and tolerance. A moved body
  transfers completed plans; cold and late plans compute independently. An edit that changes only an
  edge's placement keeps its plans. A move drops every face mesh.
- A kept face mesh is reused only when its embedded face key, tolerance and UV source match the
  request. A colour edit keeps the same face key and mesh. When a mesh transfers to a new face key,
  stitching uses its current edge and vertex keys.
- Bodies, sheets and wireframes are meshed alike: the functions that take one take any `Owner` (or a
  `BodyKey`), and the whole-part functions mesh each of them.
- `body_base_tolerance(part, owner)` uses one hundredth of the diagonal of that owner's local box
  and an angle of half a radian. The minimum diagonal is one micrometre. `base_tolerance(part)`
  returns the smallest such chord and its angle. An empty part uses a one-millimetre diagonal.
  `base_mesh(part, uv)` uses each owner's own base tolerance. `mesh(part, tolerance, uv)` applies
  the supplied tolerance to every owner. Each mesh uses the part frame.
- Edge points and face meshes have two cache slots per record. One holds its base result. A request
  at any other tolerance replaces the refined result. A request at either tolerance reuses them,
  lent to stitching without being copied, and `BodyMesh::made` counts the faces meshed instead. A
  face that `mesh::join_partial` meshes again with its neighbours' points is not kept, as that mesh
  depends on the faces beside it, nor counted in `made`; it is meshed again on each request. Every
  result is made from the domains and the edges' points for its own tolerance, so it is the same
  whatever was asked before, on any number of threads and with the faces in any order. `mesh` keeps
  the faces it made and the edge points it planned only once the joined mesh has passed its checks,
  so a failed request keeps both results as they were; requests from several threads each get their
  own. An edit drops them as it drops any derived data, so raising a vertex's tolerance meshes only
  the faces at it again. `mesh_faces(body, faces, tolerance, uv)` meshes and keeps just those faces,
  planning only their edges, and says how many it meshed; where any of them fails, it keeps nothing.
- A part snapshot saves both populated tolerance slots for each edge and face. After a restore, the
  mesher can reuse each plan and triangulation under the same conditions as before the snapshot.
- `BodyMesh::deviation` is the largest of the edge plans' error, each face mesh's
  `mesh::FaceMesh::error` (the chord tolerance plus how far its boundary points are from its surface
  and how far merging moves them), and for each mesh face the largest tolerance of its edges and
  their vertices, or how far its points matched to vertices are from them where that is more, as its
  points move by up to that in being joined. It is estimated, as the faces' boundaries are measured
  only at their own points. It is `None`, unknown, where no chord was asked for (a chord of zero), a
  face was left with sides over the tolerance, or no bound was found; the faces over the tolerance
  are listed in `over_tolerance`, and `record` holds the mesh's approximation against the chord
  asked for, or against none where none was.
- Both the mesh joined from kept face meshes and the whole-body fallback pass `mesh::accept`.
- A mesh face's own triangles are passed through, turned over where the face runs against them, and
  the points its domain matched to its coedges' starts, and only those, joined to their vertices.
- `mesh_with_provenance(body, tolerance, uv)` gives the `BodyMesh` that `mesh` gives, which is
  unchanged, with the body's `BodyProvenance` (`mesh::Provenance` over `VertexKey`, `EdgeKey` and
  `FaceKey`): where each point and each triangle's corner parameters came from, as in the `mesh`
  module's contract, including `dropped`, the triangles of surface faces left out of the mesh
  because two of their corners are one point, as at an apex. A mesh by the whole-body fallback has
  the lists `mesh::mesh_with_provenance` gives. It keeps the same results `mesh` keeps.
- `mesh_partial_with_provenance(body, tolerance, uv)` gives the `BodyMesh` that `mesh_partial`
  gives, with its `BodyProvenance`.
