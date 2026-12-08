# golf_core::geometry

Curves, surfaces, pcurves and face domains, and the records of a part's vertices, edges, faces and
shells with the queries on them.

Every curve and surface is in a standard position about the origin, placed by an isometry. A curve
runs from `u = 0` to its span; parameters are scaled so a unit is about a millimetre (`Umm`,
`UVmm`), except a cone's `u` where its radius at `v = 0` is zero, which is its angle in radians.

This module has the records and the keys that name them. The `part` module's `Part` keeps the
records in tables, gives them their keys, keeps the indexes of which records use which, and edits
and publishes them. This module's queries read a part, or a part's records moved to another frame,
through `part::PartView`; `geometry` and `part` refer to each other inside `golf_core`.

## Where code goes

### Groups

Each method is in one group, decided by the most it reads. A method goes in the lowest group that
gives it everything it reads.

| Group    | Types                                                                  | Reads                                                                                                                                   | Results are in        | Module                    |
| -------- | ---------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------- | --------------------- | ------------------------- |
| Geometry | `Curve<V>`, `Surface`, their kinds                                     | the value and what it holds                                                                                                             | its standard position | `curve/`, `surface/`      |
| Placed   | `Placed<G>`, `SpaceCurve`, `SpaceCurveRef`, `Pcurve`, `CompositeCurve` | geometry and an isometry                                                                                                                | the part's frame      | `placed/`                 |
| Record   | `Vertex`, `Edge`, `Face`, `Shell`, `StoredCurve`                       | the record and the records it holds handles to (face: surface, edges, vertices; shell: faces); or, in a topic module, records passed in | the part's frame      | `records/`, `relation.rs` |
| Part     | `Query<T>`, `FaceQuery`                                                | a `part::PartView`: which records are incident, neighbours, shells                                                                      |                       | `entity_view/`            |

### Where a method goes

1. A type's methods are in that type's module. A type with many methods has a directory, and its
   files split the methods by topic (`curve/plan.rs`, `surface/hierarchy.rs`). To find a method,
   open the type's module. To add one, use the file for its topic, or add a file there.
2. Work over several types (`meet/`, `domain/`, `pcurve/`, `relation.rs`, `rays.rs`,
   `inspection.rs`, `mirror.rs`) is constructors, functions and private types in a topic module.
   Each takes only what it reads, e.g. `measure(surface, isometry, same_sense, domain, agree)` or
   `Dihedral::compute(edge, faces, eps)`. The method that keeps the result, or that reads the inputs
   from a record or a part, is in the type's module and calls it.
3. No forwarding methods. A method that makes one call on a value another method gives (the face's
   surface, the edge's curve) and uses nothing else from its own type is removed. Callers write
   `face.surface().geometry.kind()`, which shows which group the answer comes from. A method that
   adds its own type's data (an edge's range, a face's `same_sense` or tolerance) is not forwarding.
   Owned and borrowed forms of the same type may share an API, with the owned form delegating to the
   borrowed implementation, as `SpaceCurve` delegates to `SpaceCurveRef`.
4. Handles and queries carry almost no methods. Both deref to the record, so the record's methods
   work through them. `Handle<T>` has only `new` and its fields `key` and `pointer`: records hold
   their children as handles, and the part stores them, so a handle never holds a part. `Query<T>`
   has only what needs the part: finding and checking the record (`new`, `attach`, `identity`,
   `bind`, `all`, `handle`) and the part methods. A method that needs only the record goes on the
   record.
5. A query method finds the records it needs in the part view and passes them to a constructor or a
   function that takes only those records. The work is there, so it can be found in one place and
   used without a part. The query method itself is a few lines: the lookups and the call. Methods
   whose work is only the lookups (incident faces, neighbours, shells) stay on the query.
6. A private type does not reuse the name of a public type in the module.
7. Errors: one error type for each module that returns errors, named after the module's type
   (`FaceError`, `ShellError`). A method returns an error type from its own group or a lower one,
   never from a higher one. `error.rs` holds the errors that several modules return.

### What a value may be cached by

A computation can be cached by the keys of all records it reads and the values of its other
arguments. For example, a computation on two faces uses both face keys; one on an edge and an
integer uses the edge key and that integer. A slotmap key already contains its version; records need
no separate revision counter.

Publishing a changed vertex gives new keys to its dependent edges, their faces and their shells. A
face key therefore identifies the face and its retained edges and vertices; a shell key also
identifies the faces it holds. Results that read only those records can be cached by those keys.
Keys are unique along a non-branching sequence of edits.

Use keys in the context of their owning part. Queries that read the part also need the part view
they read: an edge key alone does not identify the other faces incident to that edge. Geometry and
placed values can keep results on the immutable value. Records can keep results on the record, with
those results dropped when their inputs change.

### Type names, by role

| Role                          | Pattern   | Examples                                                                                    |
| ----------------------------- | --------- | ------------------------------------------------------------------------------------------- |
| Geometry                      | bare name | `Curve`, `Surface`, `Circle`, `Plane`                                                       |
| Record                        | bare name | `Vertex`, `Edge`, `Face`, `Shell`, `Surface`; `StoredCurve` because `Curve` is the geometry |
| Key                           | `XKey`    | `FaceKey` = `Key<Face>`                                                                     |
| Key and shared record         | `XHandle` | `FaceHandle` = `Handle<Face>`                                                               |
| Record and part view          | `XQuery`  | `EdgeQuery` = `Query<'a, Edge>`, `FaceQuery`                                                |
| Borrowed form of a value      | `XRef`    | `PlacedRef`, `PlacedOwnerRef`, `SpaceCurveRef`                                              |
| A number that names something | `XId`     | `EdgeId`, `VertexId`                                                                        |
| A face domain's parts         | `DomainX` | `DomainLoop`, `DomainCoedge`, `DomainCovertex`, `DomainEdge`                                |
| Error                         | `XError`  | `FaceError`, `DomainError`, `RelationError`                                                 |
| Kind enum                     | `XKind`   | `CurveKind`, `SurfaceKind`, `ShellKind`                                                     |

A generic type with its parameter filled in, such as `Coedge<EdgeHandle>`, is written out rather
than given an alias of its own.

### Method names

- A plain name takes the type's own parameter: `point(u)`, `tangent(u)`, `normal(uv)`,
  `dihedral(t)`.
- `_at` alone takes a point in space: `normal_at(point)`, `outward_normal_at(point)`.
- `_at_<word>` names any other argument: `_at_share` for a fraction of a range
  (`point_at_share(share)`), `_at_middle`, `_at_depth`.
- `_along` takes a direction: `extent_along(direction)`. (A fraction is not called `_along`, since
  that name is already used for directions.)
- A face's normals are always outward: `Face::normal(uv)` evaluates the surface, and
  `Face::surface_normal_at(point)` projects onto its surface, ignoring trim loops. The modelling
  API's `ModellingFace::normal_at(point)` uses the nearest point within the trimmed face. A placed
  surface has no sense of its own: `Placed::normal` and `normal_at` give the surface's normal, and
  `outward_normal` and `outward_normal_at` take `same_sense`.
- A constructor that does the work of a computation, from records passed in, is `compute`:
  `Dihedral::compute(edge, faces, eps)`.
