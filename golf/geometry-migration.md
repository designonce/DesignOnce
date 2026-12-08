# Geometry API migration

Geometry records are named `Vertex`, `Edge`, `Face` and `Shell`. Record-local queries live on those
records; queries that need the part are methods of the part's queries. Geometry, placed geometry and
record methods live in their types' modules.

## Identity and selections

Record revisions, `Identity::revision`, `Selection::revision`, `Part::composition_revision` and
`Face::inputs()` are removed. Use the keys of all input records and the values of other arguments
for cache identity. Publish edits before checking record identity: publication replaces keys for
changed records and their dependent parents.

`ViewError`, `AccessError::Changed` and `DiagnosticKind::StaleSelection` are removed. A selection
whose key has been replaced reports `MissingEntity`, and binding a retired identity reports
`AccessError::Missing`. Python's `InspectionDiagnosticKind.StaleSelection` is also removed.

## Reading a part

- The `Reference` and `RecordCollection` traits, `NoReference`, `PlacedReference`, `CachedHandle`
  and `LocalCache` are removed; a part is read through `Part` or its `PartView`, and a part in
  another frame through `PlacedPart`.
- `EdgeView::new(e, part)?` and the other `XView` constructors become `part.edge(e)?`,
  `part.face(f)?`, `part.shell(s)?` and `part.vertex_query(v)?`, which return a borrowed `Query`
  (`FaceQuery` for a face). Views that kept an `Arc<Part>`, and `Part::resolve_*`, are removed: keep
  a `Handle` to hold a record, or a `(PartKey, key)` pair to name one across versions.
- Reads return `AccessError`; `Missing` carries the part key and the entity, and `NotProvided` is
  `Detached`. `OperationError::Missing` and `PartError::Access` are removed; an edit reports a
  failed read as `OperationError::Access`.
- `PartId`, `PartState` and `Part::id` are removed: use `PartKey` and `Part::key`. `CurveKey` is
  `Key<StoredCurve>`.
- `EntityIdentity` is `Identity<Entity>`; its field `entity` is `key`, and identities order by part
  then key.

## Queries

- `Face::surface_normal_at(point)` gives the outward normal after projecting onto the underlying
  surface, ignoring trim loops. It replaces `outward_normal_at`; the old trimmed-face
  `Face::normal_at` name is removed. For a normal on the trimmed face, use `nearest(point)` followed
  by `normal(uv)`. `ModellingFace::normal_at` retains its trimmed-face behavior.
- `Placed::normal_at` takes its point by value, as `outward_normal_at` does.
- `FaceQueryError` is `FaceError`. Feature errors use `Face` and `SpaceCurve` variants.
- `SurfaceRow::point_and_derivatives_with` takes a prepared `RowU` instead of using the `_at`
  suffix.
- Record setters that only assigned public fields are removed. Assign `Face::colour`,
  `Face::maximum`, `Edge::ends` and `Edge::maximum` directly when constructing standalone records.
  For records in a part, use `Edit` so dependency updates and publication are tracked.

A face colour edit retains numerical caches. After publication, `golf_core::body_mesh` rebuilds any
cached mesh that embeds the face's previous key.
