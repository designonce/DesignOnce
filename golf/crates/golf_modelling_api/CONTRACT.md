# golf_modelling_api contract

## Migrating analysis and selections

In Python and Golf JS, keep a typed handle and pass its part when reading geometry. Use
`part.resolve(handles)` to expand splits, deduplicate merged successors in input order and drop
deletions. A fork needs explicit resolution. Unknown lineage remains an error.

| Previous call                            | Current API                                                                                |
| ---------------------------------------- | ------------------------------------------------------------------------------------------ |
| `face.id()`, `faces.ids()`               | Compare handles directly. For labels within one history use `stable_id()`, `stable_ids()`. |
| `part.part_key()`                        | `part.revision_id()`                                                                       |
| `part.face(text)`                        | For exact debugging only, `part.debug_face_by_record_key(VolatileRecordKey.parse(text))`.  |
| `mesh.faces()[i]`                        | `mesh.face(i)`, or index `mesh.unique_faces()` with `mesh.triangle_face_indices()`.        |
| `region.sources()`                       | Get `v = region.part_with_sources()` once. Use `v.sources()` with `v.part()`.              |
| `Inspection`                             | `part.measure(selections)`, `assembly.measure(...)` or `measure(selections, options)`.     |
| Highlight record strings                 | Pass face and edge handles to `run.show(part, highlight=...)`. Resolve on forks first.     |
| `GolfError.entities`, `issue.entities()` | Optional handles aligned with `debug_record_keys` or `debug_record_keys()`.                |
| `MeshIssue.faces()`, `edges()`           | Optional handles alongside `debug_face_keys()` and `debug_edge_keys()`.                    |
| Geometry edits returning nothing         | Use the returned `Changes` or the operation result's `changes()`.                          |
| Extruded regions, converted solid        | Read `extrude(...).regions()` and `into_solid(...).body()`.                                |
| Parallel transfer ID arrays              | `entity_rows` pairs each literal file ID with the imported handle.                         |

Distances, contacts and matches carry face handles in operand order. A region source row belongs to
the generated part and names the contributing handles on each input. Exact regions have no mesh
attribution. Repeated materialisations have distinct histories.

## Values and errors

- A part owns its kernel part. Topology edits update it in place and return tracked results. A
  failed edit leaves the last accepted geometry usable. Call `fork()` to edit a second part
  independently. Select faces and edges from the fork. A saved group keeps its original geometry
  when the source part advances. `Part::from_part` takes ownership of a committed part.
- Every operation that can fail returns `Result<T, ModelError>`. A `ModelError` has a kind, the
  operation's name and a message. Its `entities`, `debug_record_keys` and `operand_indices` have one
  slot per diagnostic record. A rejected selection can include the handle the caller supplied, even
  on `WrongPart`. Otherwise only proven inputs supply handles. Unknown sources and provisional
  geometry preserve their exact keys without borrowing identities from the target.
- A kernel error that a case is not supported, from the operation or from the geometry or surfacing
  under it, is `Unsupported`; invalid input to them is `InvalidArgument`; anything else is `Failed`.
  An open region on the first tool has operand index 1, even if the target has the same key.
- A result that would leave a body open is an `Opened` error, naming the entities the operation was
  given. Its `opened` holds the whole result as an independent part, with each such body turned into
  sheets and the operation's record, and those sheets' handles, read from that part. The part
  operated on is unchanged. Every other error's `opened` is `None`.
- An `EntityId` names one volatile record, such as `Face(3v1)`. The diagnostic methods
  `debug_record_key` and `debug_record_keys` give the keys at selection time. Use
  `Part::debug_entity_by_record_key` only on the revision that issued the record.
- A handle's `stable_entity_id` is its identity in its part's history: the history's key, the kind
  and a number, written as `Face#3@` and the key. An edit that continues the entity, such as a move,
  a mirror or a colour change, keeps it where it may change the `EntityId`; a split or merge gives
  the pieces new ones. A fork, and each editable load of a saved part, is a history of its own; a
  read of a saved group or assembly keeps the saved version's history. The text reads back as a
  `StableEntityId`. `Part::entity_by_stable_id` gives the entity such an id names where the part's
  history gave it out or was loaded from one that did, resolving edits since then: `WrongPart` for
  another history or an independent fork, `NotFound` where an edit removed it, `Ambiguous` where one
  split it, `Untracked` where an edit could not follow it. `places_entity` says whether a placement
  of the part, of its product or of chosen bodies, draws the entity. `Part::flatten_tracking`
  shortens the record of what each identity became; every handle resolves as before, and the part's
  version and ids do not change.
- A `ModellingMark` is a handle like a `ModellingFace`'s, with its own key and tracked identity. An
  edit that keeps a mark, or moves it with its face, keeps the handle's mark; an edit that cuts it
  leads the handle to its pieces. Another mark of the face being cut or added does not change what
  the handle names. `ModellingFace::marks` lists a face's marks in the face's order.

## Feature details

- `Part::features(chord, angle)` searches the current product of the part, including its sheets.
  `Part::features_with_occlusion(chord, angle, false)` skips the region occlusion mesh and search.
  Hole entry and exit rays still run. The search leaves the part unchanged. Each row owns its
  measurements and typed handles. Holes sort by axis origin (x, y, z) and walls by increasing
  thickness. Ties keep detection order. A diagnostic keeps its key even without a live handle.
- `FeatureRow::saved` stores measurements and ordered role positions with the handles, without
  geometry. `FeatureRow::from_saved` reads detached roles or binds them to a matching restore.
  Version 3 stores each distinct saved handle once per table. Positions preserve repeated roles,
  including two roles that now resolve to one face. Rebuild older reports. Equality compares
  measurements and ordered issuing identities across loads. It excludes transient bindings and
  possible thread guesses. Check capture freshness separately.
- Both mesh settings must be positive and finite. `chord` is in millimetres and `angle` is in
  degrees. An invalid setting gives `InvalidArgument` for operation `features`.
- `status` reports coverage of the requested checks. `occlusion_status` reports coverage of the
  region occlusion check. An empty product completes the search with empty findings and skips
  visibility meshing. An explicitly skipped occlusion check has status `Disabled`.
- A failed product selection returns a `Failed` report with a product-stage diagnostic. A failed
  visibility mesh preserves the results of independent checks and marks the occlusion check
  `Failed`. `Partial` records incomplete coverage and preserves the supported findings. No face
  without triangles can be reported occluded. A missing approach direction makes the occlusion check
  `Failed` because a claim of occlusion depends on every approach.
- `FeatureDetails` carries the settings, coverage, feature records and diagnostics through
  serialization. `preparation_skipped` has the entity diagnostics from product preparation stages in
  stage order, while `stage_failures` gives reasons that have no single entity. `skipped` holds the
  machined analysis diagnostics. Diagnostics retain the source error text.
- A hole's axis runs from its entry into it. Its depth excludes a cone tip; its sections run from
  the entry, including counterbores and countersinks. `HoleSection` records all seven section kinds;
  fields absent from a variant are `None`. Each section's `start` is measured from the entry along
  the axis, and its `length` includes the extent of a cone tip or countersink. An undercut's length
  equals its depth. `tip_angle_radians` and `half_angle_radians` retain radians, unlike modelling
  constructors' angles. Section faces include a flat base's fillet faces. An indeterminate entry or
  exit ray is `None` and leaves independently supported bore measurements in the report. `thread` is
  the cosmetic thread on the hole's faces, as `threads` lists it, and `possible_thread` the possible
  thread on them, as `Part::possible_threads` lists it, if any. Saved feature details leave
  `possible_thread` out. A `Hole` is faces `thread` takes: its narrowest cylinder step, the steps
  within the join tolerance of its diameter. Bind a saved hole to its restored part before passing
  the hole to `Part::thread`.
- `threads` holds modelled threads and the threads the part records (`ThreadKind::Cosmetic`), which
  golf_features' contract describes. A cosmetic thread's `cosmetic` is its handle. A thread of
  helicoid faces, as `sweep_helical` makes, reports its side, hand, pitch, starts, flank angle,
  taper, length and pitch diameter, read from its surfaces, and `designation` names the listed
  `golf_threads` thread, with its starts and hand, whose form, pitch, taper and diameters agree with
  it, in that crate's canonical spelling. A thread of two cylinder chains and two other flanks, as
  imported files often have, reports its side, length and zero taper; its pitch and what follows
  from it are `None`. A helicoid thread's axis starts at the end of its flanks where the diameters
  are least, and its diameters are there. A pocket names its region, its floors and upward
  direction; its `faces` are that region's faces in `Groups`. `fillets` holds connected fillet
  chains (`Fillet`: `faces`, `min_radius`, `max_radius` and `convex`) from `Machined::fillets`.
  `chamfers` holds single-face and multi-face chamfer bands (`Chamfer`: `faces` and `width`) from
  `Machined::chamfers`. `blends` holds connected blend groups (`Blend`: `fillets`, `chamfers`,
  `others`, and `faces`) from `Machined::blends`, covering every fillet chain and chamfer once so
  callers can pass `blend.faces` to `remove_faces`; a group is a candidate selection rather than a
  promise that removal succeeds (S-blends with no step wall and half cylinders are expected
  refusals, and a group can miss a face that removal needs, which the refusal then names). Occluded
  groups use `FeatureFaces` records. Sharp corners name vertices, faces and edges.
- Thin walls use the strict `0.01 < thickness < 2` mm interval, share no vertex, and exclude faces
  both belonging to one thread. The nearest-point search has a 200-step limit; a found distance can
  be too long. Each wall's two points correspond to its two faces in source order.
- Empty lists do not certify manufacturing safety. `AssemblyFeatures`, sheet-metal and mould
  analysis remain in the Rust kernel, not this modelling adapter or its bindings.

## Placement

- `Location::rotation(x, y, z)` turns about x, then about the turned y, then about the turned z, in
  degrees, as build123d's `Rot` does. `a * b` moves by `b`, then by `a`.
- An `Axis` and a `Plane` have unit directions; a zero direction, or a plane's x direction along its
  normal, is refused. A plane's y direction is its normal across its x direction.
- The named planes face as build123d's do: `Plane::XZ` (`FRONT`) faces −y, `Plane::YZ` (`RIGHT`)
  faces +x with x along +y.
- `Plane::moved` takes a location in world coordinates; `Plane::moved_local` one in the plane's own,
  as build123d's `Plane * Location` does.

## Sketches

- `SketchCurve::arc_between(start, end, centre, clockwise)` turns in the given direction, including
  sweeps over 180 degrees. Non-finite or coincident points and radii that differ beyond the rounding
  of the input coordinates give `InvalidArgument`.
- A sketch is closed loops of lines, arcs, circles and splines on a plane, held as `golf_sketch`
  wires. A point is inside it where an odd number of its loops are around it: a loop inside another
  is a hole, one inside a hole an island. `curves` gives them back loop by loop.
- The shapes (`rectangle`, `rounded_rectangle`, `circle`, `regular_polygon`, `slot`, `slot_overall`,
  `trapezoid`) are about the origin of the XY plane; `polygon` keeps its corners where they are.
  Sizes that are not positive and finite are refused.
- `Sketch::text` draws one left-to-right Latin line from the XY origin. The positive finite height
  sets the capital height in millimetres. If the font omits this metric, Golf uses the height of H.
  Each character uses its advance, including spaces. Golf applies simple horizontal `kern` pairs.
  Lines and quadratic or cubic Bézier curves enclose the letters and their holes. Overlapping
  letters fuse. A missing family or glyph gives `NotFound`. Invalid outlines, blank text and line
  breaks give `InvalidArgument`.
- `area` is exact, to rounding, for lines, arcs and polynomial splines, as `golf_sketch` gives it;
  `bounds` is exact for lines and arcs and found to rounding for splines. `aligned` moves a sketch
  in its plane by its box, axis by axis.
- `from_curves` joins curves whose ends are within a millionth of a millimetre into loops, in any
  order and either way round, as `golf_sketch::wires` joins them; curves that do not close, curves
  of no length, and loops that cross or touch themselves or each other, but where curves that follow
  one another meet at their shared end, are refused. `polygon` leaves out a corner within the join
  distance of the one before it, or of the first where it is the last, and refuses fewer than three
  corners left and sides that cross.
- An operation on a sketch with no curves, or with curves the kernel cannot join, is an
  `InvalidArgument`.
- `moved` moves the sketch's plane in world coordinates. `placed_on(plane)` puts the sketch on
  `plane` where it is on the XY plane.
- `fuse`, `cut` and `intersect` combine sketches on one plane, facing either way, as
  `golf_sketch::combine` combines regions: curves may cross, touch or run along each other. A result
  that would leave a part no wider than the join distance is refused; sketches on different planes
  are refused.
- `fillet_corners` rounds each corner of a sketch's loops, as `golf_sketch::fillet_corners` does, at
  the join distance: a radius too large for the curves beside a corner, or whose arc crosses another
  loop or leaves a hole outside its outline, is an `InvalidArgument`.
- `offset` grows a sketch by a distance, or shrinks it where the distance is negative, as
  `golf_sketch::offset` does: a sketch that shrinks to nothing is an `InvalidArgument`, and one with
  splines `Unsupported`. `offset_with` takes `Corners::Round` (as `offset`) or `Corners::Extend`, as
  `golf_sketch::offset_with` does.
- `outline` is the band a width wide along a sketch's loops: `OutlineSide::Inside` the sketch cut by
  itself shrunk by the width, `Outside` the sketch grown by the width cut by itself, and `Both` the
  sketch grown cut by the sketch shrunk, both moved as `offset_with` moves them. Where the sketch
  shrinks to nothing, the band inside is the whole sketch; a width that is not positive is an
  `InvalidArgument`.
- `split` keeps the part of a sketch on one side of a line in its plane, its left for `Keep::Above`
  and its right for `Keep::Below`, as `intersect` with a rectangle on that side reaching past the
  sketch. `Keep::Both`, a line with no direction, and a side with nothing on it are refused.
- `fuse_all` and `cut_all` fuse or cut several sketches in turn; `placed_at` fuses copies moved to
  each location, given in the sketch's plane's coordinates.

## Sketches and chains a part keeps

- `Part::add_sketch` and `add_chain` add a `Sketch` or `Chain` to a part as a profile, which no body
  holds: the part's product, mass, mesh and exports leave it out. `Part::empty` is a part with
  nothing in it. `sketches` and `chains` list them in key order. Their handles, `ModellingSketch`
  and `ModellingChain`, have stable IDs and separate diagnostic record keys.
- An `edit` replaces the profile in place: it keeps its key and id, so every handle to it reads the
  edit. Where the change fails the part is unchanged. `copy` and `copy_to` add a copy with an id of
  its own; `remove` takes it out, and its handles resolve to nothing.
- A part keeps its profiles through moves, mirrors, scaling, forks and pickles; a fork of some of
  its owners keeps none.
- `make` adds the bodies and sheets a builder makes from the profile to the part; the profile stays.
  `extrude` adds a body for each region. The `Extrusion` result carries one `Changes` and a list of
  region bodies in region order, with their faces from the extrusion: the start faces on the
  sketch's plane, the end faces at the distance along its normal, and the walls the curves swept.
- `extrude_add` and `extrude_cut` fuse the extrusion to, or cut it from, one target body in one
  edit, and return the bodies made with their faces from the extrusion; other bodies do not change.
  A region of `extrude_add` that would make a body apart from the target, and a region of
  `extrude_cut` that would remove no material, is an `InvalidArgument` naming the region by its
  index; the part is then unchanged.

## Edit results

- In-place Booleans, edge treatments, offsets, shells, thickening, healing, face removal,
  projection, drafting, splitting, drilling and explicit owner or profile removal return tracked
  `Changes` directly or together with operation-specific selections.
- `Changes::created` contains current entities with no same-kind predecessor on the input part.
  `modified` contains current entities continuing affected input entities, including split and merge
  successors. `continuations` pairs each affected input handle with its proven successors.
- `removed` names input entities that resolve to an empty collection on the edited part.
  `unresolved` names input entities whose successors the edit could not establish. Neither
  collection borrows entities from the tools. Each `EntitySet` groups the handles by kind.
- `Part::debug_record` is a diagnostic view of the edit that made a revision. Its `made_keys` and
  `changed_keys` are record keys of the output revision, and `removed_keys` of the input revision. A
  removed key can have a tracked successor under another key. Follow entities with `Changes` or the
  operation's result, never with these keys.
- A failed edit leaves the part unchanged. A no-op gives empty `Changes`. Later edits do not change
  the earlier result. Whole-part transforms and metadata setters retain their unit return.
- Extrusion, construction, imprint, cookie cuts and conversions carry one `Changes` for the whole
  operation. Their role-specific selections point at the committed result. A Boolean's tool faces
  and intersection edges come from the recorded operands. A drilling result groups surviving tool
  faces in input location order. A split by a plane reports both known sides.
- An edit result owns only handles and value collections. Pickling it alone adds no geometry
  definitions. A handle saved with a matching worker definition can bind to that definition on
  restoration. Historical predecessors retain their original record keys and identities after either
  pickle path. Detached and explicitly forked definitions require explicit resolution.

## Parts

- `cuboid`, `cylinder`, `cone`, `sphere` and `torus` are centred on the origin, the round ones about
  the z axis. `align` moves a part by the box round every owner, in its product or not.
- `num_solids` counts the part's solids: its shells that face out, a void inside one not counted.
  `num_sheets` and `num_wireframes` count its sheets and wireframes. `solids` gives each as a part
  of its own, with the voids inside it and the ids it had; a part of one solid still gives an
  independent output stream. `num_faces`, `num_edges` and `num_vertices` count the rest.
- `volume`, `area` and `centre` come from one integration over the faces, done once for each part. A
  part with an edge not used twice has an area but no volume or centre. `converged` says whether
  every face's integrals agreed before halving ran out or stopped lowering their errors.
  `bounding_box` refines each side of each face's box to the furthest point found. The first
  closedness check counts coedge occurrences for each edge. Volume and centre require exactly two
  uses per used edge. Diff reports edges with an odd count. Reads of the same Part reuse both
  counts. Area can be read before checking closedness.
- Each build issues fresh histories. A continuing edit can replace a record without changing the
  tracking ID. Use `debug_face_by_record_key` only on the exact source revision. A missing record
  gives `NotFound`. An unrelated part may reuse the key for a different face.
- Python's `pickle.dumps(part)` saves the geometry and the populated mass, closedness and bounding
  box caches. It also saves the retained edge plans and face meshes, and what each entity's identity
  became through the part's edits. An unmeshed part can be saved directly. `pickle.loads(data)`
  restores an independent editable part with a new operation history, as a fork of the version
  saved. Each load restores its own part. `Group::from_pickle_bytes` and
  `AssemblyModel::from_pickle_bytes` restore each part as the version saved itself: the same key,
  every record at the key it had, the same identities and forks, read-only. Reads of the same bytes,
  in one process or several, and the part saved, name the same records by the same keys and ids.
  `fork_loaded` gives an editable copy of such a read, on which the saved handles and stable ids
  still name their entities. An edit of such a read fails and says to edit `part.fork()` and resolve
  saved handles on the copy. A handle saved with `saved` and read back with
  `from_saved_in(bytes, restored)` is the restored part's own handle where it names one entity of
  it: it equals the handle the restored part gives. Otherwise it is the saved handle, bound to the
  restored part. It is used directly only on that part, not on the part it was saved from. On
  another part restored from the same save, `resolve` falls back to the saved identity. A saved
  handle keeps the identity it was first given out as, so a handle saved, loaded and saved again
  still resolves in a fork of the first part. `from_saved(bytes)` binds to no part: only `resolve`
  uses it, with the same first identity, and its `history` is `None`.
- Python handles and groups of handles store identity only. Plain Python pickle restores detached
  handles. Use `handle.resolve(part)` to get current handles. A Golf build binds saved handles to
  matching definitions explicitly returned in the model, including placement targets. A handle with
  no matching definition stays detached. The Rust handle's `saved_history()` identifies the last
  binding (initially the issuer), while `history()` returns `None` for a detached handle. Returning
  that exact part with the handle in the same process allows the next load to bind them together. A
  fork or a separate input load has a different history and requires explicit resolution. Python
  copies of immutable handles preserve their binding. Use this cache with the build that wrote it.
  Older formats are refused.
- `Part::from_part` wraps an already accepted kernel part without another publication or rekey. It
  takes ownership of the supplied part and its cache.
- A part owns its kernel part. Named geometry edits update the part in place and return tracked
  results. A failed edit leaves the last accepted geometry and its handles usable. Fork a part to
  edit an independent branch. A snapshot keeps the original state and shares its geometry and cached
  values.
- `fuse`, `cut`, `intersect`, `exclusive_or`, `pieces`, `fuse_all`, `cut_all`, `union`,
  `difference`, `intersection`, `difference_at` and `intersection_at` keep a result whose only issue
  is that shells touch, cross or have the wrong containment, as where a void touches the outside of
  its solid: `validate` lists those as `ShellContainment` and `is_valid` is false. Other operations
  that change the geometry, such as `fillet` and `chamfer`, refuse such a result.
- `union(parts)`, `difference(first, tools)` and `intersection(first, second)` return an independent
  result. Exact diff and overlap regions have unnamed parts. Boolean tools keep the domains computed
  during the operation.
- `set_name` changes the display name and advances the part version. All entity keys stay valid.
- `record` gives what an accepted operation did: entities made, changed and removed, and each made
  or changed entity's sources qualified by their complete source part key. `set_face_colour` records
  the changed face with its existing id. Both `set_colour` and `set_name` give an empty entity
  report. An identity move changes nothing: the part keeps its version and record. A part wrapped
  without an operation report gives `None`.
- Entities of another part than the one operated on are `WrongPart`. An input the kernel does not
  handle is `Unsupported`, naming the entities given.
- `mirror_by` reflects a part in a plane and advances its stream with replacement record keys; like
  a moved part, it has no operation record. Each handle follows its record's reflection. A part with
  mesh faces is `Unsupported`.
- `scaled` gives a new part, the part scaled about the origin, whose entities come from the part's.
  It keeps the part's product: the chosen owners, an empty choice, or the automatic product. A part
  with a surface or curve the kernel cannot scale with its parameters is `Unsupported`.
- `heal` joins faces and edges and takes out seams, as `golf_ops::heal` does.
- `remove_faces` takes out the feature the faces make, as `golf_ops::remove_faces` does.
- `split_face(face, sketch)` splits the face along the placed sketch's curves where they are inside
  it, as `golf_ops::split_faces` does. Each curve must lie on the face's surface within the base
  tolerance (`InvalidArgument` otherwise); a sketch's closed loops may run outside the face. A part
  of a curve that bounds no piece, as one that ends inside the face, becomes a mark of the piece it
  lies in. `split_face` returns `Imprinted` with its edges, faces, marks and changes. The face's
  marks are cut with the curves, a part that bounds a piece becoming an edge. A cut that ends near
  the face's boundary or near another cut without meeting it is `Unsupported`.
- `imprint(other)` cuts the part's faces where `other`'s faces cross them and along `other`'s edges
  on them, as `golf_ops::imprint` does, and returns `Imprinted`: the new edges and the pieces of the
  faces cut, as entities of the edited part. `heal` joins the pieces again. Either part may hold
  sheets; a wire in either is `Unsupported`. A cut that ends inside a face, as where a sheet's edge
  stops part way across it, is a mark of that face, and `Imprinted::marks` lists the marks made.
- `project(sketch)` splits the part's faces where the placed sketch's curves, projected along the
  normal of the sketch's plane either way, land on them first (`golf_ops::project_onto_faces`), and
  keeps every piece, as `split_faces` does: a sheet stays one sheet and a solid stays closed. The
  lines reach across the part's bounding box. A projection that lands on no face is
  `InvalidArgument`; a part of one that ends inside a face is a mark of it. Other directions and
  curves in space are `golf_ops` only.
- `shell` hollows solids inside their faces and `shell_outward` walls them outside their faces, as
  `golf_ops::shell` and `golf_ops::shell_outward` do; sheets stay as they are.
- A part's `offset` rounds the edges it opens and `offset_sharp` extends the faces until they meet,
  as `golf_ops::offset` and `golf_ops::offset_sharp` do; `shell_outward_sharp` walls a solid with
  its sharp outward offset, as `golf_ops::shell_outward_sharp` does.
- `chamfer_two_distances` bevels `first` along its reference face and `second` along each edge's
  other face; two different distances with no reference face, or an edge not of it, are invalid.
- `chamfer_offsets` bevels by a face `first` from its reference face and `second` from each edge's
  other face, measured along the faces' normals, as `golf_ops::chamfer_offsets` does: on edges
  between faces of any kind that `fillet` rounds, with chains and corners of two or three; the same
  distances are invalid as for `chamfer_two_distances`.
- Colours are kept on the part and on each face: a face shows its own colour, or else the part's.
- `mesh` gives triangles within the chord tolerance of the faces, plus how far the faces' boundaries
  are off them, each triangle's index into `unique_faces`, the sides of triangles that leave it
  open, and what keeps it from being a closed surface (`MeshIssue`: a side not used once each way, a
  point whose triangles form more than one fan, a collapsed or bad triangle, a point that is not
  finite; and, for a mesh closed by its indices, two points that are one in single precision, as STL
  and GLB files hold them, zero and minus zero being one, where the mesh with them joined, less the
  triangles that become lines, has an issue by the same rules), each with the faces whose triangles
  it is in and, but for a bad triangle or a point that is not finite, where it is. The issues are
  those the mesher lists for each body and sheet, by its kind: a body's mesh is expected closed, so
  every side of it used once is an issue; a sheet's side used once is not an issue where its two
  points are next to each other along one of the sheet's free edges (the edges its faces use once),
  as it is the sheet's boundary, and is still in `open_edges`. A side used once across a sheet's
  face is an issue, though both its ends are on one free edge.
- `mesh` meshes what it can. A face that cannot be meshed has no triangles and is a `FaceNotMeshed`
  issue naming it and why; a point a face cannot take from the faces beside it is left out of it and
  is a `PointNotJoined` issue naming the face and the edge, at the point. These come first in
  `issues`, followed by the issues of the triangles. `mesh` fails only where no mesh can be made at
  all. `closed_mesh` gives `mesh`'s mesh where it has no issues and no `open_edges`, as
  `Mesh::single_precision` gives it (points that are one in single precision joined, and triangles
  that become lines left out), and otherwise fails with `Failed`, counting the issues by kind, as
  `Mesh::counted_issues` does, and naming their faces and edges, or, where only sheets' free edges
  leave it open, naming the open sheets of the product.
- A body's or sheet's handle `mesh(part, chord, angle)` meshes that owner alone in the part's frame,
  whether or not it is in the product, as `Part::mesh` does. Its issues, single precision included,
  are those of that mesh alone, as in a file written from it: two owners whose points are one in
  single precision are an issue of the product's mesh and of neither owner's. The handle's
  `closed_mesh(part, chord, angle)` is `closed_mesh` of that mesh; for an open sheet it names the
  sheet by its id in `part`. Both take a handle that resolves to one owner of `part`, as other
  operations on one entity do. A wireframe's handle has neither.
- A body's, sheet's or wireframe's handle `isolated(part)` gives a new part of that owner alone,
  with its key and identity: its product is the owner, explicit where `part`'s is and otherwise
  automatic.
- `validate` gives each disagreement between the part's records as an `Issue` with a kind, a message
  naming the entities by id, and the entities. A mark that leaves its face, meets the face's loops
  or another of its marks other than at its ends, or runs along an edge is an `IssueKind::Mark`.
- Marks are curves on faces that bound nothing (`ModellingMark`, named by its face and its place in
  the face's marks). `add_mark(face, chain)` and `add_mark_sketch(face, sketch)` add the parts of
  the curves inside the face as marks, as `golf_ops::add_mark` does, and return them: a curve is
  split where it crosses the face's loops or other marks, which are split there too, and parts
  outside the face or along its edges or marks are left out; a chain or sketch with no part inside
  the face is `InvalidArgument`. `Part::marks` and `ModellingFace::marks` list them; a mark gives
  its face, `point_at` by share of its parameter, `ends`, `is_closed` and `id`. An edge that a
  split, imprint or slice makes from a mark names the mark's id among its record's `sources`. A mark
  is in no loop: the face's area, the part's mass, meshes, edges and contacts do not include it.
- Every operation that edits a part carries its marks onto the faces it makes, as `golf_ops::settle`
  does: a face kept on its surface keeps the parts of its marks inside it, so a fillet or chamfer
  clips the marks of a face it trims, and a Boolean, split, shell, thicken or sew gives each face
  the marks of the face it came from, clipped to it. A move, `placed_at`, `scaled` and `mirror_by`
  move the marks with their faces. A face moved off its surface, as by `offset`, or removed, drops
  its marks, and the record's `dropped_marks` names each source face with how many of its marks the
  result does not keep whole as marks: removed, cut short, or now part of a boundary.

## Sheets and wireframes

- `sheets` and `wireframes` list a part's sheets (connected face shells, open or closed, with no
  inside) and wireframes (wires and lone points) in key order; `sheet(id)` and `wireframe(id)` find
  one, or are `NotFound`. Their handles check the part they are given as face handles do.
- A sheet gives its faces in its shell's order, its edges and vertices each once in key order, its
  area (the sum of its faces'), the box round its faces, whether it is closed (each edge of its
  faces used twice), its placement and its own colour. A wireframe gives the same but faces, area
  and closure; its box is round its edges or its point.
- `move_by` moves one sheet or wireframe in its part and returns its revised handle, which the old
  handle equals.
- `ModellingBody::into_sheet` turns a body into sheets in its part, as `golf_ops::into_sheet` does,
  and returns their handles. It always succeeds on a body of the part.
- `ModellingBody::remove` takes a body, with its faces, edges and vertices, out of its part; the
  part's other owners and profiles do not change, and the body's handle resolves to nothing.
- `ModellingSheet::from_faces(part, faces)` gives a new part holding copies of the faces, all of
  `part`, as sheets: one for each set of one body's or sheet's faces that join through edges or
  vertices, with its placement and colour (`golf_ops::apply_sheets_from_faces`). The copies keep the
  faces' ids and the part's name; `part` is unchanged. The new part has the automatic product. A
  sheet of `part` resolves in it to the sheets made of its faces; a body resolves to nothing. No
  faces is `InvalidArgument`.
- `Part::sew(parts, tolerance)` gives a new part of the sheets that every face of `parts` sews into,
  and `Part::sew_solid` the same with each sheet a solid, as `golf_ops::sew` and `sew_solid` do. An
  edge on one face is first split at each vertex within `tolerance` of a point inside it, so a
  face's side that meets the middle of another face's edge joins it; `sew_solid` and `into_solid`
  split as `sew` does. An open sheet makes `sew_solid` an `Opened` error.
  `ModellingSheet::into_solid(part, tolerance)` replaces the sheet with a solid in its part and
  returns the solid's handle, as `golf_ops::into_solid` does; where the sheet does not close it is
  an `Opened` error whose part is the part as it was, with that sheet, and `part` is unchanged. No
  faces, a tolerance that is not positive and finite, and more than two faces on an edge are
  `InvalidArgument`. Each takes a `Tolerance` or a number of millimetres; `Tolerance::Default` lets
  golf pick it, as `golf_ops::sew` does.
- `Part::sew_limited(parts, tolerance, vertices, edges)` is `Part::sew` as `golf_ops::sew_limited`
  limits it: two vertices join only if one is in `vertices`, two edges only if one is in `edges`,
  and what joins a listed one is listed from then on. Only an edge in `edges` is split at a vertex
  on it. Listing every vertex and edge of `parts` is `Part::sew`. A vertex or edge of none of
  `parts` is `WrongPart`.
- `ModellingSheet::trim(part, sketch, keep)` projects the placed sketch's curves onto the sheet's
  faces, as `Part::project` does, and keeps the side joined, other than across them, to the face
  nearest `keep` (`golf_ops::trim_sheet` with `TrimKeep::Containing`). It returns the one sheet
  kept, the piece containing that face: this one, revised. A projection that lands on no face, or
  leaves the sheet in one piece, is `InvalidArgument`.
- `fuse_sheets(other)`, `cut_sheets(other)` and `intersect_sheets(other)` replace the part's sheets
  with the area inside either part's sheets, inside this part's and outside `other`'s, or inside
  both, as `golf_ops::combine_sheets` makes it: one sheet of one face for each separate area, in the
  plane of the first sheet face, facing as it does. Every face of both parts' sheets must lie in one
  plane, or the call is `Unsupported`; no sheet in either part is `InvalidArgument`. Solids are kept
  as they are.
- `Part::fillet_between(first, a, second, b, radius, sides, section, arc)` gives a new part holding
  the fillet between face `a` of `first` and face `b` of `second` as sheets, each face where its
  part places it (`golf_ops::fillet_between`, with `FilletSide`, `FilletSection` and `FilletArc`:
  the ball's shorter arc, that arc mirrored about the line between the contacts, or the longer arc
  of either circle). Neither part changes. Its errors name both faces; a radius that is not
  positive, or a `Flat` section with an arc other than `Short`, is `InvalidArgument`.

## Product

- A part's product is the bodies, sheets and wireframes that make it up. Placing the whole part,
  STEP export, `mesh`, `volume`, `area`, `centre`, `converged`, `bounding_box`, `distance_to`,
  `overlap` and `diff` read only the product; the other owners, such as a cutting tool kept for
  later, stay in the part for modelling. Handles of any owner keep working, and a handle's `mesh`,
  `closed_mesh` and `isolated` read its owner whatever the product.
- An automatic product (the default) is all the part's bodies where it has any, otherwise all its
  sheets, otherwise all its wireframes, as the part is at each read.
  `set_product(bodies, sheets, wireframes)` makes it explicit: the owners those handles name now,
  then what edits make of them, as `resolve` gives it: the pieces of a split owner, one owner for
  owners merged together, and none for a removed owner. An owner an edit makes joins only when
  chosen. Empty lists make an empty product, which stays empty after edits. `set_automatic_product`
  returns to the automatic choice. Each is an edit that keeps every entity's id; a handle of another
  part is `WrongPart`, and the part is unchanged.
- `product_is_automatic`, `product_bodies`, `product_sheets` and `product_wireframes` read the
  choice. A pickle keeps it, explicit or automatic, and forks share it.
- `volume`, `centre`, `overlap` and `diff` read the product's bodies alone; `area`, `mesh`,
  `bounding_box`, `distance_to` and STEP export read all of it. A product with sheets or wireframes
  but no bodies has no `volume` or `centre` (`InvalidArgument`), overlaps nothing and cannot be
  diffed (`Unsupported`); a body outside the product never stands in for it.
- An empty product has no area and no volume (both 0), no `centre` or `bounding_box`
  (`InvalidArgument`), no `distance_to` (`InvalidArgument`), overlaps nothing, writes no product to
  STEP, and diffs as no solids: all of the other part is added or removed.
- `align`, `projection_of` and holes without a depth size themselves from every owner of the part,
  whether in the product or not.

## Faces, edges and selectors

- A part lists its faces, edges and vertices in key order. Each handle holds the part version it was
  selected from, the entity's key there and its identity in the part's history. Pass a part to read
  geometry and topology, for example `face.area(&part)`. This reads the supplied part's cache.
- Handles compare and hash by entity kind, identity and part history. `id` gives the key the handle
  was selected with.

## Tracked handles

- A body, sheet, wireframe, face, edge and vertex handle names one identity in its part's history,
  and follows it through later versions of the part. An edit that keeps a record, moves it, trims it
  or changes its surface or curve keeps its identity: a fillet keeps the faces it trims and the
  edges it shortens, and a move or mirror keeps every identity. A split gives each piece a new
  identity, and the old one leads to all of them. A merge gives the result a new identity, which
  every merged identity leads to, so that a later split shows through each of them. Made records,
  such as a fillet's round face, the walls of a thickened sheet or a solid made from a sheet, have
  new identities. Thickening a sheet's face leads to both of its skins. A removed record's identity,
  or that of an owner turned into an owner of another kind, leads to nothing.
- `resolve(part)` gives the handles of `part` that the handle's entity became: one, its pieces, or
  none. `part` is the handle's part at a later version, a fork of it made after the handle was
  selected, or a pickled copy of it restored. A fork refuses an identity its source made after the
  fork as `WrongPart`. An identity an edit could not follow is `Untracked`.
- An operation on one entity takes a handle that resolves to exactly one: `NotFound` where it
  resolves to none, and `Ambiguous`, giving the count, where it resolves to more. A failed check
  leaves the part as it was. An operation on several entities takes each handle's entities, each
  entity once, and refuses the whole edit, naming every handle that resolves to none.
- A handle is used directly only on its own part's history, or on the restored part it was loaded
  with: on a fork or another editable load it is `WrongPart`, and `resolve(fork)` gives the fork's
  handles. Read-only reads of one save are the saved version, so its handles are used on each.
- Selectors that read geometry, including callback filters, take the part first. Set operations, ids
  and reversing use only the handles.
- `ModellingEdge::uses` counts the coedges of the edge. A closed part uses an edge twice, including
  both uses of a seam by one face. `is_boundary` is true for an edge one face uses once, as along a
  sheet's opening, and false for a seam; `is_free` is true for an edge no face uses, as in a wire.
- `ModellingEdge::moments` gives the edge's `CurveMoments` over its range in the part's frame
  (`golf_core::geometry::SpaceCurveRef::moments` at `MEASURE_AGREEMENT`): its length and the
  integrals by arc length of its point and of the products of its coordinates, the mass properties
  of a wire of unit mass per unit length. Times `2πr`, or `πr²`, they are the centre line's moments
  with all of a tube's surface, or a rod's material, taken to be on the centre line: the length then
  gives the exact area or volume, but the second moments leave out the section's own inertia
  (`πr⁴/4` per unit length about the centre line, for a rod) and, where the edge bends, the shift of
  the section's centroid. `converged` is false where an integrated curve's rules did not agree. Face
  distance and face or edge coaxiality can take a second part for a handle selected from a different
  part.
- A face gives its surface's kind (sweeps and offsets among them), area, centre, outward normal,
  plane (flat faces only), radius (cylinders and spheres), axis (cylinders, cones, tori and surfaces
  of revolution, its origin where the centre of the face's bounding box is nearest), edges and
  vertices. An edge gives its curve's kind, length, ends, points and tangents by share of its
  parameter, radius and axis (circles, the axis through the centre, the edge anticlockwise about
  it), faces and vertices. An edge built on a surface is named by what it is there: a straight
  pcurve on a plane is a line, one round the axis of a cylinder, cone, sphere, torus or surface of
  revolution is a circle with its radius, and one along a sweep whose frame carries its point round
  a circle or circular helix (a Frenet frame along a helix, as a thread's) is that circle or a
  helix.
- `ModellingFace::closest_point` and `normal_at` take a face whose domain cannot be made as all of
  its surface. `CurveKind` and `SurfaceKind` are `golf_core::geometry`'s.
- A face's `extent_along` an axis is the lowest and highest positions of its points along it from
  its origin (`golf_core::geometry::extent_along`), or a range that holds them where the search on a
  NURBS face is crowded. `angular_range` is how far round its axis, in degrees, a face of a
  cylinder, cone, sphere, torus or surface of revolution turns, 360 where it goes all the way round.
  `curvature` says which way the face bends against its outward normal at its tolerance: `Flat`,
  `Convex` (a boss or ball), `Concave` (a bore or an inside fillet), `Saddle` or `Varies`
  (`golf_core::geometry::curvature`).
- Two faces are `is_coaxial` where they turn about one axis within the larger of their tolerances
  over the box round both, a sphere about its centre on the other's axis or at the other sphere's
  centre; two edges where they are circles whose axes keep within the larger of their tolerances of
  each other, along each from either circle's centre out by the larger radius. Other faces and edges
  are not coaxial.
- A face's `centre` is integrated over its area. Selectors place a face, and `plane` takes its
  origin, at the centre of its bounding box, so they integrate nothing; a plane's origin is the
  point of the plane nearest that centre. `normal` is at a point inside the face.
- `edges.between(part, faces_a, faces_b)` keeps edges with two distinct incident faces, one from
  each set. It resolves all inputs on the part, expands splits and returns each matching edge once
  in selection order. It rejects deleted, untracked and foreign handles.
- `filter_by` keeps, in order, the shapes a `Filter` matches: flat faces whose normal, or straight
  edges whose direction, is along an axis either way; flat faces, or lines, circles and ellipses,
  parallel to a plane; or a surface or curve kind. `filter_out` keeps the rest. `filter_by_position`
  keeps the shapes placed from one value to another along an axis, both included, sorted along it.
- `sort_by` sorts by position along an axis, length, area, radius or distance from the origin,
  lowest first, keeping the order of equal shapes; shapes with no radius are left out of a sort by
  radius, and a measure a shape cannot have is refused. `group_by` groups shapes whose values agree
  to six decimal places. `highest` and `lowest` give the group furthest along an axis either way.
  `union` gives one selection's shapes, then the other's that are not among them, each once;
  `difference` gives one selection's shapes that are not among the other's, in order.
- `filter_with` keeps, in order, the shapes a function keeps; the function's first error is
  returned, and it is not called again.
- `closest_point` gives the point of a face nearest a point: on its surface, or on its edges where
  the nearest point of the surface is outside the face. Where more than one point of the surface is
  nearest, as for a point on a cylinder's axis, it is the one nearest a point inside the face.
  `normal_at` is the normal there.

## Matching faces

- `Part::match_faces(other, tolerance)` sorts every face of both parts, which must be in the same
  place, as `golf_ops::Mapping::fill_within` relates them: faces on one surface, within `tolerance`
  or the larger of their own tolerances, whose boxes overlap, are the same. Faces joined through the
  surfaces they share are one `FaceMatch`: one face each side is `Identical` where each edge of
  either runs all along an edge of the other and a point inside the first is inside the second,
  `Reshaped` where they face the same way otherwise, and `Flipped` where they face opposite ways;
  one face of the first part and several of the second is `Split`, the other way round `Merged`, and
  several each side `Regrouped`. A face on no surface of the other part is `Removed` from the first
  or `Added` in the second. Groups come in the order of the first part's faces, then the first
  part's faces alone, then the second's. The tolerance is a `Tolerance` or a number of millimetres;
  `Tolerance::Default` is `BASE_TOLERANCE`, or the rounding of both parts' largest coordinate where
  that is larger. Zero, a negative tolerance and one that is not finite are `InvalidArgument`.

## Comparing entities

- `Part::compare_entities(after, options)` says which faces, edges and vertices of this part and
  `after` correspond. Faces correspond where they lie on one surface, face the same way and share
  positive area; edges where they lie on one curve and share positive length, either way along it;
  vertices where they are at one position. Contact along a boundary alone is no match. Neither part
  changes.
- `CompareOptions::transform` maps points of `after` into this part's frame. `None` fits a rigid
  alignment; `Location::IDENTITY` compares the parts where they are. `EntityMatches::transform` is
  the transform used. Where several alignments fit equally well, or the best is free to move,
  fitting uses the first ranked: `ambiguous()` is true and `issues()` has one `AmbiguousAlignment`.
  Fitting uses vertices and analytic curves and surfaces by default. Set `include_freeform` to
  include freeform geometry when fitting. Both modes compare all geometry in scope. A given
  transform is never refitted and never ambiguous. Where fitting finds no usable alignment,
  including where a part has nothing to compare, the error is `Alignment`, never matches at the
  identity.
- `CompareOptions::tolerance` is how far apart two records may be and still coincide, for fitting
  and for the comparison: `Tolerance::Default` is 1e-6 mm, or the rounding of both parts' largest
  coordinate where that is larger.
- Each part's product is compared: the faces, edges and vertices of its owners. `all_owners`
  compares every body, sheet and wireframe of both parts. A handle that names only records outside
  those compared is `InvalidArgument`; one that names some inside uses those.
- `forward_faces`, `forward_edges` and `forward_vertices` take handles of the first part and give
  the second part's matches; `reverse_faces`, `reverse_edges` and `reverse_vertices` the other way.
  A lookup gives the union of its handles' matches, each once in key order. A handle names what its
  identity led to when the parts were compared, so a handle selected before and edited since looks
  up the same. A handle of a record removed by then gives nothing. A result is the handle the other
  part gave out when compared, also after later edits of either part: `resolve(part)` follows it to
  what it became. A loaded handle looks up what it was selected as, even where the load gave it the
  one piece an edit since left: two handles that compare equal after a load can still name different
  records compared, and each looks up its own. Handles selected on a part restored from a save of a
  compared part look up as that part's own, also after later saves and loads. `from_saved_in`
  refuses with `WrongPart` a part restored from a save older than the version compared.
- A handle of the other part, of a fork, or of a separately loaded copy is `WrongPart`. A handle
  given out after the comparison, such as a piece of a later split, is `InvalidArgument`. A handle
  whose record an edit could not follow is `Untracked`. Lookup errors keep the supplied handles in
  `entities`, including their original histories. Only `debug_record_keys` exposes the corresponding
  volatile record identifiers.
- Where the comparison could not decide whether two records match, a lookup of either is
  `IncompleteMatch`, naming its handles that could gain a match, rather than a partial result. A
  lookup whose other matches already include the undecided partner answers. This holds also for a
  record that could not be read, whose possible counterparts are each undecided. `issues()` lists
  each side's undecided records by reason, one `MatchIssue` for each side, whose selections hold
  that side's records; comparison-wide diagnostics are on side `Both` with empty selections.
  `complete()` is true where no record is undecided. Lookups of decided records still answer.
- `unmatched_before()` and `unmatched_after()` list each side's faces, edges and vertices compared,
  searched completely and matching nothing, in key order. A record that matches something may still
  have changed.
- An `EntityMatches` holds no part and no geometry: each side's identities when compared, the
  matches and the diagnostics. `saved()` writes it. `from_saved(bytes)` reads it back with neither
  side bound: lookups take and give handles read back without a part.
  `from_saved_in(bytes, before, after)` binds each side given a part restored from that side's part;
  a side given none stays detached, and `saved_histories()` keeps its last binding for the next
  save. A part that was not restored from its side's part is `WrongPart`. Reading back compares and
  fits nothing again.

## Distances and contacts

- These are `golf_clearance`'s, with typed face handles, its warnings written out as text and its
  errors as `ModelError`s.
- `MeshedFaces` keeps the part version it measured. The mesh and its part share one snapshot. A
  distance query on two live parts borrows both parts and can reuse their cached geometry.
- `MeshedFaces` is a part's product, or some of its faces, with a mesh of it; it holds the part as
  `Part::product_part` gives it, so the clearance queries see no other owner. `distance` finds the
  nearest triangles of two, and, for each pair of faces whose triangles are near enough to hold the
  nearest points, a local minimum of the faces' distance near them, settling where faces touch at a
  tangent too; it gives the least. A projection that fails is an error. Of pairs as near as each
  other, it names the faces whose normals lie most along the line between the points.
  `Part::distance_to` and `ModellingFace::distance_to` mesh the parts at a hundredth of the diagonal
  of their boxes.
- `contacts` gives the state of two parts, their nearest points, what they enclose together, each
  pair of their faces within a distance of each other on their faces or whose shapes overlap, and a
  warning for each pair of faces measured on the meshes, left out, or whose nearest points did not
  settle. `contacts_within` gives `None` where the parts are apart by more than that distance.
- Nearest points have settled where moving either across its face, where it is not on the face's
  boundary, could bring them nearer by no more than the faces' touching distance, as far as the line
  between them leans from the face's normal there allows.
- Faces touch within the larger of their tolerances and a millionth of a millimetre. Two parts
  overlap where their intersection encloses volume and its box, where it has one, is thicker than
  that; where a piece of one is inside the other with no faces crossing; where a pair of faces lies
  across each other with a gap below it, even where the intersection failed; or where faces cross
  and the intersection failed or was not found. The intersection is found where the meshes cross or
  faces cross; where it encloses nothing, faces found to cross are `Other`. Where it fails, the
  meshes' intersection gives an `Estimate`: a Boolean of the parts' meshes at `Part::overlap`'s
  default chord, else of the meshes given (`MeshedFaces::estimate_overlap`), with its volume, its
  box, and its uncertainty, each of its triangles' area times the deviation of the face it came
  from, none for a flat face or a face of triangles; the parts overlap where the volume is more than
  the uncertainty and the box is thicker than the touching distance. Parts are `Unclear` where the
  intersection fails and the estimate does not show an overlap, or where their nearest points did
  not settle, and otherwise touch or are apart.
- `Part::overlap` reads both parts and changes neither. It gives a `Clash`: what two parts enclose
  together as solids, largest first, by the exact intersection where it passes `validate`, else by a
  Boolean of the parts' meshes at `chord`, by default 3e-5 of the larger box diagonal, from 0.001 to
  0.05, with the volume's uncertainty as an `Estimate` gives it. A mesh solid's `sources` gives the
  face of either part each of its faces lies on. Solids of the meshes' intersection no thicker on
  average than 1e-9, as where faces lie on each other, are left out, and a result of only those is
  no overlap.
- A `Clash` lists `thread_fits` apart from its regions. Two recorded threads fit where one is on a
  shaft and the other in a hole, they have one form, basic major diameter, pitch, number of starts
  and hand (classes and allowances may differ), and their axes are within `BASE_TOLERANCE` of each
  other over the length both threads run. Their plain cylinders, the shaft's at the major diameter
  and the hole's at the minor, enclose up to the thread's depth together. Each `ThreadFit` names the
  first part's thread and the second's, in the order of the first part's threads and then the
  second's, with what the parts enclose together between the two cylinders over that length. The
  exact intersection is cut where that length ends, so what is past it stays a clash region. Of the
  meshes' intersection, a solid is a thread fit only where all of it is within half the cylinders'
  gap of them over that length, give or take the chord; the clash's `uncertainty` is then of its
  regions alone. A pair that does not fit, such as M6 in M8, M6x0.75 in M6, or axes apart, is a
  clash as before. A `ThreadFit` also names the two parts, where they have names.
- `threads_fitting_several_parts(parts)`, for parts in one frame, lists each external thread that
  fits, as `overlap` says, threads of two or more of the other parts: a bolt that cannot clamp them.
  Its `message` is the warning a build's reply and `golf contacts` give.
- Faces lie across each other where nearest points, settled from points near both, are inside both
  faces, further than their tolerances from their boundaries, and as far apart as the faces' gap or
  distance. The points tried are, for pairs of triangles near each other, the middle of the part of
  one that the other covers, seen along its normal, or else its middle. Faces that do not lie across
  each other are `Edge`: they meet or come nearest only at a boundary of one.
- Faces that lie across each other are `Coaxial` cylinders, with a radial gap where one faces out
  and the other in; `Facing` flat faces in parallel planes, with the gap along the first's normal; a
  `CylinderAlongPlane` facing out with its axis parallel to a flat face; `Crossing`, meeting where
  their normals differ by more than a thousandth of a radian; or `Other`. A gap below zero is an
  overlap. Where the parts' meshes or intersection were measured, a shape gap below zero deeper than
  the meshes' deviation is not one, and those faces are `Other`: the face is the far side of a body
  too thin to reach the other part, as a plate's upper face is for a rod under it. Faces of each
  part that bound the parts' intersection, and are not near each other, are listed where their
  shapes give a gap below zero: how deep one face lies inside the other part.

## Construction

- `extrude` sweeps every region of a sketch, with its holes, along the plane's normal, or against it
  for a negative distance; `extrude_both_ways` goes the distance either way; `extrude_along` takes a
  direction, which may lean from the normal: every point moves the same way, so the far end is the
  sketch moved the distance along the direction, and a direction in the sketch's plane is
  `InvalidArgument`. Regions apart are fused into one part.
- `face` makes a sheet for each region of a sketch: the face of the sketch's plane the region
  bounds, with a hole for each of its holes and an edge for each curve, its normal the plane's. The
  sheets are gathered into one part, not fused, and the part has no solid.
- `extrude_tapered` extrudes, then turns the sides about where they meet the sketch's plane by the
  angle, as `golf_ops::draft` turns faces: in, so that the part narrows away from the sketch, where
  the angle is positive, and out where it is negative. Holes widen where the outside narrows. A
  spline's side is the drafted extrusion `golf_ops::draft` makes, carried on past its ends where a
  corner opens. A loop of one spline is cut into two halves first, so it has two sides that meet
  along lines. A spline whose curvature jumps is `Unsupported`. A taper that takes sides past each
  other is refused.
- `extrude_tapered_rounded` is `extrude_tapered` with each corner that the sides move apart at
  filled by a cone about the sketch's normal with its apex at the corner
  (`golf_ops::extrude_tapered_rounded`), so that each section across the normal is the sketch grown,
  or shrunk, with round corners. Where no corner opens it is `extrude_tapered`. Sides that close in
  at a corner meet along a line, or a conic where one is an arc, or a fitted curve where one is a
  spline's.
- `revolve` turns a sketch about an axis in its plane by a positive angle in degrees, all the way
  round for 360 or more; an axis off the plane, or one the sketch lies on both sides of, is refused.
- `sweep_helical(axis, pitch, height)` turns a sketch about an axis in its plane while it advances
  along the axis by `pitch` each turn, until it has advanced `height`; a negative pitch is
  left-handed. `sweep_helical_tapered` adds an angle in degrees by which each point moves in towards
  the axis as it advances (out where negative). A line along the axis sweeps a cylinder face (a cone
  face along the taper), every edge a sketch vertex sweeps is an exact helix (`CurveKind::Helix`),
  the other faces are helicoids (`SurfaceKind::Helicoid`), and the end faces are the sketch and its
  copy turned and moved. Nothing depends on a helix's radius, start or frame. An axis off the plane
  or with the sketch on both sides, a pitch that is zero or not finite, a height that is not
  positive and finite, a sketch as long along the axis as the pitch or longer (the turns would
  overlap), and a taper that brings the sketch to the axis before the height are `InvalidArgument`;
  a sketch that touches the axis is `Unsupported`. `Sketch::sweep_helical_open` and
  `Chain::sweep_helical_open` make the sides alone, as the other open forms do.
- `revolve_about` puts the sketch on the plane through an axis anywhere, as it is on the XY plane,
  with its x out from the axis towards the part of a start direction across it and its y along the
  axis, then revolves it about the axis. A start along the axis is refused.
- A `Path` is lines, arcs, helices, tapered helices and splines end to end. `then` joins any two
  paths, merging runs of lines and arcs; the operations that use the path check that each piece
  starts where the one before ends.
- `Path::helix_placed` takes its radius, its pitch (the rise each turn) and its height, and a
  `Location` that moves it from its standard position: about the z axis, starting at
  `(radius, 0, 0)` and turning anticlockwise about +z as it rises. A negative pitch makes it
  left-handed: it rises by the pitch's size each turn, turning clockwise. `Path::helix_about` puts
  it about an `Axis`, starting from the axis's origin towards a direction, which must not be along
  the axis. A radius or height that is not positive and finite, or a pitch that is zero or not
  finite, is refused.
- `Path::helix_tapered_placed`, `Path::helix_tapered_about` and `Path::helix_tapered` take a start
  and an end radius in place of the radius, and are otherwise `helix_placed`, `helix_about` and
  `helix`. The distance from the axis changes linearly with the angle, from the start radius at the
  start to the end radius at the end, so the helix lies on a cone (`golf_core::geometry::Spiral`).
  Equal radii give the same path as the helix of that radius; radii that differ at all give a
  tapered one. Both radii must be positive and finite.
- `Path::helix(pitch, height, radius, centre, direction)` is build123d's `Helix`: about the axis
  through the centre, rising along the direction, or falling against it for a negative height. It
  starts where build123d's does. That start has no component along the axis where the direction is
  smallest, y being chosen over x and x over z where they tie. Of the other two axes, along the one
  where the direction is larger the start is minus the direction along the other, and along the
  other it is the direction along the larger; where they tie, the later axis counts as larger.
- `Path::spline` and `SketchCurve::spline` are build123d's `Spline(*points, tangents=...)`, in 3D
  and in a sketch's plane, to rounding; see "Splines" below. `Path::spline_from` takes a
  `SplineBuilder`.
- `sweep` turns the sketch about the path's start so that its plane is across the path there, then
  carries each piece of the path in the frame its kind has: along lines and arcs keeping the plane
  of each arc; along a helix keeping the sketch's angle to the helix's axis (the analytic Frenet
  frame, `SweepFrame::analytic`), so that each point of the sketch follows an exact helix; along a
  tapered helix in a Frenet frame (`golf_surfacing::frenet_frame`); along a spline in a frame that
  turns as little as it can (`golf_surfacing::rotation_minimizing_frame`). `sweep_with` and
  `sweep_open_with` carry every helix, tapered helix and spline piece in the frame they are given:
  `FrameMode::RotationMinimizing` turns as little as it can, and `FrameMode::Frenet` follows the
  path's Frenet frame, as build123d's `is_frenet` does. A Frenet frame along a spline is
  `InvalidArgument` unless the path is proven to bend all along it, with no point of the sketch
  moving round the path faster than along it (`golf_surfacing::frenet_frame`); the error names the
  stretch where the path may straighten and points to the default frame. Helices of either kind
  always take a Frenet frame. For a circle about the path either frame is the one that turns as
  little as it can, which carries it alike. Along a helix of either kind or a spline the sketch's
  plane passes through the path's start; its regions, with holes, concave loops and curves of any
  kind, are carried by `golf_ops::sweep_framed`, which makes a side that stays in one plane a plane.
  Along paths joined by `then` with a helix or a spline among them, the same holds, and each piece
  carries the sketch on from where the one before leaves it, in its own frame, the pieces fused
  (`golf_ops::sweep` with `SweepPiece`s); the pieces must run on without a corner.
- `sweep_translated` moves the sketch along a path of lines, arcs, splines and helices without
  turning it, from where it is drawn (`golf_ops::sweep_translated`): the volume is the sketch's area
  times the path's rise along its normal. A helix or a tapered helix may turn about an axis that
  leans from the normal. A path that does not keep rising, or keep falling, along the normal at
  every point is `InvalidArgument`. `sweep_translated_open` makes its faces without the sketch at
  the path's ends (`golf_ops::sweep_translated_open`): sheets, one for each loop of each region and
  one for each open chain, gathered and not fused, so they have no volume and their area is the
  solid's less two of the sketch's. `Chain::sweep_translated_open` sweeps a chain the same way.
- `Part::fillet_varying(edges, start_radius, end_radius)` rounds each edge with a radius that
  changes linearly from `start_radius` at the first of the edge's `ends` to `end_radius` at the
  other (`golf_ops::fillet_linear`). Equal radii round the edges as `Part::fillet` does; with
  different radii each edge, at vertices no other edge given shares, is a line between two planes,
  or an arc in a plane beside a cylinder or cone about its axis ending on planes square to it, each
  section square to the arc the arc of its radius there; other edges are `Unsupported`.
- `Part::fillet_law(edges, knots, radii)` rounds each edge with a radius that follows a B-spline of
  degree 1 to 3 along it (`golf_ops::fillet_law`): `radii` over the clamped `knots`, the first knot
  at the first of the edge's `ends` and the last at the other, in proportion to length. Malformed
  knots or a control radius that is not positive is `InvalidArgument`. Equal radii round the edges
  as `Part::fillet` does; otherwise each edge is a line between two planes whose vertices no other
  edge given shares, or the edges are chains of lines and arcs on a plane that meet tangentially, as
  `Part::fillet` takes them, whose open ends are on planes square to them. Along a chain each
  section square to an edge is the arc of the law's radius there, one face along each edge, and two
  edges meet on the section they share, joined by a plane face between their two sections where
  their radii differ there; along an arc the radius is within a solver's share of the tolerance of
  the law's. Along a line alone a smooth law makes one face along the edge, exact; a knot where the
  law's slope rises makes a band of the ball there between two faces. Where the slope drops at a
  knot between two linear stretches, their cones or cylinders meet in a crease, a plane curve; a
  drop where either stretch is curved, or whose crease would run past a stretch beside it, is
  `Unsupported`. A law that bends too sharply for its balls, or whose radius would reach zero where
  the fillet runs on to meet an end face, is refused.
- `Part::chamfer_law(edges, knots, distances)` bevels each edge back along each face by a distance
  that follows a B-spline law, taken as `Part::fillet_law` takes its radii
  (`golf_ops::chamfer_law`): one exact ruled face along the edge for each stretch where the law's
  slope does not jump, meeting the next along a line; along a chain `Part::fillet_law` takes, each
  section square to an edge is the line between the points its distances back. A varying chamfer's
  end faces must be square to its edge.
- `Part::loft` joins sketches of one region each, in order, matching their outlines at equal shares
  of their lengths (`LoftMatching::Length`) or curve to curve (`LoftMatching::Curves`), which needs
  sketches of as many curves. The regions may have holes, as many in each, each matched with the
  hole of the next region that lies where it does, as `Part::skin` matches them, in whatever order
  the regions list them. `Part::loft_with` takes a `LoftPath` too: `Smooth`, `loft`'s, or `Ruled`,
  ruled from each sketch to the next with edges round the sketches between.
- `Part::skin` joins `PathLoop`s, closed loops of paths in space each taken either way along, as
  `loft_with` joins sketches: a section's paths may close several loops, the largest the outer one
  and the rest holes, and a section may be one open run, which gives a sheet. Each hole is matched
  with the hole of the next section nearest it, by the centres of their bounding boxes' offsets from
  their outer loops', over the diagonals of those boxes, where that hole is nearest it in turn and
  no other is as near either; holes that cannot be matched so are `Invalid`. Capped, each end is a
  plane where its paths lie in one, and otherwise an exact NURBS surface: the ruled surface between
  two paths, or a Coons patch of one path's quarters, of three paths, or of more with the paths
  between the four sharpest corners as its sides. A cap whose surface may fold is unsupported.
  `Path::nurbs` makes a path of a clamped NURBS curve from its degree, control points, weights and
  knots.
- `Sketch::extrude_open`, `revolve_open`, `sweep_open` and `sweep_open_with`, and `Part::loft_open`,
  take the arguments of the capped forms and refuse what they refuse, but make sheets and no solid:
  the capped solid's faces other than its caps, as `golf_ops`' open builders make them. A region's
  holes give sheets of their own. Regions apart are gathered into one part, not fused. A whole
  revolution, or a sweep along a closed path, gives a region closed sheets, which stay sheets.
- A `Chain` is curves on a plane joined end to end into one open chain, which bounds no area, made
  with `Chain::from_curves` or `Chain::polyline`. Curves that close a loop, make more than one
  chain, or cross or touch away from their joins are refused. `Chain::extrude_open`, `revolve_open`,
  `sweep_open` and `sweep_open_with`, and `Part::loft_open_chains`, sweep chains into one sheet each
  as the open forms sweep a sketch; a chain is never capped. The edges a chain's ends sweep bound
  its sheet, also all the way round, unless the end is on the axis of a revolution.
- `Chain::offset` moves a chain a distance to its left, seen from the side its plane's normal points
  to, or to its right where the distance is negative; `Chain::offset_both` moves it both ways at
  once and refuses a distance that is not positive. It is `golf_sketch::offset_wires` at the join
  distance: `Sides::Left` for `offset` (golf_sketch moves a positive distance to the right) and
  `Sides::Both` for `offset_both`. A stretch of a piece left that a moved curve or corner fill
  (`golf_sketch::raw_offsets`) runs along the other way, within the join distance, bounds nothing
  and is left out. The pieces left join end to start, as `golf_sketch::offset_chains` joins them,
  into the `ChainOffset`'s chains, which run the chain's way, and its loops, a `Sketch` of one loop
  each, whose curves run the chain's way; nothing left is no chains and no loops. A chain or loop so
  joined that touches itself is split at the touch: where two of its curves that do not follow one
  another meet with parallel tangents, or where its two passes through a point they meet at, each
  with two arms out of it, do not cross, to the rounding of the arms' directions. The part between
  its passes through the touch is a loop, and the rest keeps its ends, or is a loop where it is
  closed, the part holding its start first. One that still crosses itself or meets itself along a
  stretch is an `InvalidArgument`. A distance that is not finite is an `InvalidArgument`.
- `trim_offsets` is `golf_sketch::trim_offsets` at the join distance on curves in a plane's
  coordinates, none naming an original, against every curve of the chains given; the parts come back
  as sketch curves that run the way their curves do. Chains on different planes are an
  `InvalidArgument`.
- `Location::grid` and `Location::polar` place locations as build123d's `GridLocations` and
  `PolarLocations` do. `Part::placed_at` copies a part to each, in world coordinates, and
  `Sketch::placed_at` a sketch, in its plane's coordinates.

## Splines

- A `SplineBuilder` makes a `golf_core::nurbs::Spline` through points, in 2D or 3D. It starts cubic,
  with chord-length parameters, knots at the parameters and free ends. Points are added with or
  without parameters: with them for every point or for none.
- Without given parameters, the first point is at zero and each step is one (`Spacing::Uniform`),
  the distance between the points (`ChordLength`) or its square root (`Centripetal`).
- `Knots::AtParameters` puts a knot at each parameter between the first and last, which needs one
  end derivative fewer than the degree: two for a cubic. `Knots::Averaged` places them as
  `Spline::interpolate` does, for any number of end derivatives.
- Each end is `Free`, takes a `Derivative` with respect to the parameters, or is `Estimated`: the
  derivative of the polynomial through the points nearest it, one more than the degree, at their
  parameters.
- Fewer than two points, a point within the join distance of the one before, parameters that do not
  increase, values that are not finite, and settings that do not fix one curve are refused as
  `InvalidArgument`.
- build123d's spline, which `Path::spline` and `SketchCurve::spline` give, has chord-length
  parameters from zero. Without tangents, it is the line through two points, the parabola through
  three, and through four or more the cubic with knots at the parameters whose end derivatives are
  those of the cubics through the first four and the last four points. With tangents, it is that
  cubic for any number of points, with each end derivative along its tangent; a tangent's length is
  ignored. The derivative's length is set so that the sum of the sizes of its components equals that
  sum for the slope, at that end's parameter, of the polynomial through the first three points, or
  the line through two. A tangent of no length is refused.

## Holes and splits

- `hole`, `counter_bore_hole` and `counter_sink_hole` cut a hole at each location, along its -z: as
  deep as asked, or through the whole part. As build123d's do, each is also open above its location
  as far as it goes below. A counterbore widens the hole to a radius for a depth, which may be
  deeper than the hole; a countersink widens it by a cone from a radius at the location, its sides
  an angle apart, down to the cone's tip even past the hole's floor. A bore or sink no wider than
  the hole is refused.
- For a drill point, pass `HoleOptions` in place of the depth. The positive depth in millimetres
  ends at the cylinder. A point of included angle `tip_angle` extends another
  `radius / tan(tip_angle / 2)` millimetres. The angle in degrees must be strictly between 0 and
  180\. A point without a depth gives `InvalidArgument`. A recess must leave a cylinder and must not
  extend past the drill point.
- Each `DrilledHole` has the tool's surviving `faces`, its `bore_faces` at the drill radius and an
  `entry_rim` at the entry end of that cylinder. A missing circular rim gives `None`. A tool that
  misses the part keeps its place with empty face lists and no rim.
- `exclusive_or(other)` keeps what is inside exactly one of the parts: this part less `other` and
  `other` less this part, each a solid of its own in the one part, not combined where they touch.
- `pieces(other)` returns `Pieces`: a new `part` of this part less `other`, what they share, and
  `other` less this part, each a solid of its own that shares no records with the others
  (`golf_ops::pieces`); `pieces`, each solid's body in that order with whether it lies in this part
  (`in_target`) and in `other` (`in_tool`), empty ones left out; and `shared`, each pair of faces of
  two solids on one surface, facing opposite ways, over the same area. Neither input changes. Where
  `other` holds only sheets, `pieces` are this part's solids cut by them as `split_by` cuts them,
  each with `in_target` only, `shared` the two faces on each part of the sheets inside a solid, and
  `sheets` the parts of `other`'s sheets outside this part, as sheets of `part`; what `split_by`
  refuses is `Unsupported`. Otherwise `sheets` is empty. A sheet, wire or point in this part, a wire
  or point in `other`, and sheets beside solids in `other` are `Unsupported`.
- `cookie_cut(tool, op)` keeps the part's faces that the Boolean `op` (`Combine::Fuse`, `Cut` or
  `Intersect`) with `tool` keeps, cut where `tool`'s faces cross them, without `tool`'s faces, as
  sheets in place of the part's solids (`golf_ops::cookie_cut`). `CookieCut` returns the sheets and
  changes. No part of a face of `tool` is kept, where the Boolean joins it with one of the part's
  faces too. Where the Boolean keeps none of the part's faces, the part is left empty. The part
  keeps its product choice: an automatic product is every sheet, and an explicit one holds what its
  owners became, which for a chosen body is nothing. What the Booleans refuse is refused.
- `extrude_entities(faces, edges, vertices, direction, distance)` and
  `revolve_entities(faces, edges, vertices, axis, angle)` return `Pieces` from
  `golf_ops::sweep_entities`: a new `part` of this part with each face swept into a solid, each edge
  into a sheet and each vertex into a wireframe line or arc, beside it; a sweep that stays in a
  plane gives the sheet of the area it covers, a line, or a point. `pieces` lists the solids, each
  face's solid a piece of its own, split against the others' and this part's as `pieces(other)`
  splits two parts, with `in_target` for those inside this part and `in_tool` for those inside a
  face's solid, and `shared` the pairs of their faces on each other. `sheets` holds handles to the
  sheets made by the sweep, excluding retained input sheets. The angle is in degrees, anticlockwise
  looking against the axis. The part does not change. A selection of another part is `WrongPart`;
  the kernel's refusals keep their kinds: faces must be planar, and their edges lines, arcs of
  circles or ellipses, or splines, and an arc across an axis through its centre, turned more than
  180 degrees, is `Unsupported`. A helix edge sweeps exactly where it is extruded (an extrusion of
  its projection, or its cylinder along its axis) or revolved about its own axis (its cylinder), as
  are the corner edges of a sketch swept along a helix by a Frenet frame. An edge of any other kind,
  and a helix revolved about another axis, sweeps a spline fitted within its tolerance.
- `split` keeps the part's solids above or below a plane, above being the side its normal points to:
  each solid whole, or none of it, where the plane does not cross it. `Keep::Both` keeps both, each
  side a solid of its own in the one part. It slices by a sheet on the plane, as
  `golf_ops::slice_by_surface` does, and its solids are what intersecting them with a box on that
  side gives. A plane that only touches a solid, or lies along one of its faces, leaves it whole
  there.
- `split_by(tool, keep)` slices the part's solids by `tool`'s sheets, as `golf_ops::slice` does,
  keeping the side `keep` says, above being the side the sheets' faces point to, or both. Sheets
  that stop inside a solid, only touch it or lie along one of its faces, solids or wires in `tool`,
  and a tool that cuts no solid, are `Unsupported`. With `Above` or `Below`, a solid between two
  sheets that face the same way, which is on both sides of the tool, is `Unsupported` as well;
  `Both` needs no sides and takes it. A solid the sheets do not cut, beside ones they do, takes the
  side of the tool face whose surface, extended past the face's edges, is nearest it.
- `split` and `split_by` leave the part's sheets and wires as they are, whatever `keep` says.

## Threads

`tests/threads.rs` checks these against the standards' profiles.

- `ThreadSpec` names a thread: a standard one from its designation (`named("M6x1-6g")`, `metric`,
  `metric_coarse`, `unified`, `trapezoidal`, `iso_form`), with `golf_threads`' tables and checks, or
  a groove of the caller's own (`custom`): a chain from depth 0 to depth 0, never above it and
  narrower along the axis than the pitch. `with_starts`, `left_handed`, `with_class` and
  `with_allowance` change it; a size, pitch, class or start count its standard does not have is
  `InvalidArgument`. Anything that takes a spec also takes a designation.
- `thread(faces, spec)` and `thread_with(faces, spec, options)` record a standard thread on the
  cylinder (or for a taper thread the cone) the faces make, of one radius about one axis and
  neighbouring each other, outside a shaft or inside a hole as the faces' material is; `faces` may
  also be a found `Hole`. Their errors name the operation `thread`. A custom groove is refused;
  `cut_thread(faces, spec, options)` cuts one at once and refuses a standard thread. The cylinder's
  diameter must be the thread's: for an external thread from its class's smallest major diameter
  (grade 6, `2A` or class B with no class) to the basic major diameter, for an internal one from the
  basic minor diameter to its class's largest minor diameter, either within the faces' tolerance and
  half the last digit of the diameter as printed with at least two decimals (4.917 for M6's 4.917468
  is within 0.0005); a Whitworth form's round crest may also be cut flat halfway down it. A cylinder
  beyond the class's crest is turned or bored to it first. A custom groove closes on the cylinder.
- A taper thread (`R`, `Rc`, NPT) goes on a cone of its standard's taper, 1 in 16 on the diameter,
  within the faces' tolerance and the printed rounding over their length; a parallel thread on a
  cone and a taper thread on a cylinder are `InvalidArgument`. Its gauge plane is the gauge length
  from an external thread's small end and at an internal thread's wide end, and there the cone's
  diameter must be from the crest cut flat to the crest's (the major outside, the minor inside),
  within a turn's growth of the taper and the same allowance. The groove is the standard's profile
  at the gauge plane, its flanks square to the axis, each groove moved out from the axis as the cone
  widens (`Sketch::sweep_helical_tapered`); its crest and root are cones of the taper. The record's
  frame points to the cone's wide end whichever end the thread starts from, and its radius is the
  cone's in the frame's xy plane. `threaded_rod` makes a cone with its small end at the bottom and
  the crest radius at the gauge plane, the gauge length up. A cut with a tool that records a taper
  thread leaves no mating thread, and two taper threads make no thread fit.
- `ThreadSpec::with_taper(angle)` puts a custom groove on a cone `angle` degrees from the axis,
  narrowing from the start end where positive; `cut_thread` refuses one on a cylinder or on a cone
  of another angle or way. Its outline is turned by the angle, so that it closes along the cone.
- A recorded thread (`ModellingThread`, from `threads()`) changes nothing in the part's faces,
  volume or mass. It keeps its spec, side, axis, band along the axis and the ends asked for, and
  follows its cylinder's faces through later edits: a Boolean, split, mirror (which keeps its hand),
  placement or move keeps it on the faces left on that cylinder; an edit that leaves none, or that
  offsets or scales the part, drops it, and the edit's `Record::dropped_threads` names it. `spec`,
  `side`, `faces`, `axis`, `band` and `length` read it; `band` and `length` are clipped to the faces
  left.
- A cut (`cut`, `cut_all`, `difference_at`) with a tool that records a thread leaves the thread that
  mates with it. Over the thread's band the tool cuts at the mating thread's plain-cylinder diameter
  on the same axis: a shaft's thread leaves a hole at the internal thread's minor diameter, a hole's
  thread a boss at the external thread's major diameter. Outside the band the tool cuts as it is, so
  a bolt threaded part way leaves a stepped hole. The faces there record the mating thread: the same
  size, pitch, hand, starts, axis, band and phase, on the other side, with no ends asked for, and
  the class of the other side that pairs with the tool's (`6g` and `6H`, `2A` and `2B`; none for
  none). The tool placed back is a thread fit. `Record::made_threads` names each such thread with
  the tool's thread. `overlap` and `diff` compare the parts' space and cut no mating threads.
- A `ThreadEdit` holds the whole edit's `changes` and ordered `groups`. Each `ThreadGroup` holds
  handles only. `thread` and `thread_with` give one group, `tapped_hole` one per location. Each
  gives the new `thread` and any `drill_faces` and `chamfer_faces`. Recording and chamfering commit
  together. Losing a new annotation fails the edit. `threaded_rod` returns the part.
- `cut_thread` gives one group. `model_threads` and `bore_clearance` give one per input thread in
  input order, processing repeats once. Each input must resolve to one annotation. A cylinder split
  across faces can still carry one annotation. If a handle resolves to several annotations, pass the
  resolved handles explicitly. Modelling all uses the part's thread order. These groups have no new
  annotation. They give the groove's `flanks`, `major_faces`, `minor_faces` and `run_out`, plus
  `chamfer_faces` for a custom cut with chamfered ends, or the bore's `clearance_faces`. Unused
  roles are empty.
- `Changes::dropped_threads` lists the edited part's threads an edit dropped, as handles of the part
  before it, and `BooleanEdit::threads_made` the threads a cut made to mate with a tool's.
- `ThreadSpec::clearance_diameter(fit)` is the clearance hole by `ClearanceFit` (`Fine`, `Medium`,
  `Coarse`, `ExtraCoarse`): ISO 273's for a metric thread, and JIS B 1001's class 4 (mainly for
  cast-in holes, M4 to M39 except M7) for `ExtraCoarse`; ASME B18.2.8's close, normal or loose hole
  for a unified one, which refuses `ExtraCoarse`. Other threads and unlisted sizes are refused, the
  latter naming the standard and the nearest sizes it lists. `tap_drill_diameter` is the thread's
  tap drill.
- `tapped_hole` accepts the same drill point as `hole`. Only the cylinder from that location's tool
  takes the thread, even when another cylinder shares its axis and radius.
- `bore_clearance(threads, size)` opens internal threads to clearance holes in one edit: for each,
  every internal cylinder on its axis narrower than the hole, the whole run of them along the axis
  and on past open ends, is bored to the hole, and the record is dropped and listed in
  `Changes::dropped_threads`. `size` is a `ClearanceFit` or a diameter, which must be larger than
  the major diameter and is refused for threads of more than one size. External threads are refused.
- `model_threads(threads)` cuts the grooves of the threads given, or of all of them for an empty
  slice, and removes their records, in one edit: an error leaves the part as it was, and an error of
  one thread names it. Consumed records appear in `changes.removed.threads`. Each thread is cut on
  its faces as they are then, from the band, ends and phase recorded. Where the faces left are
  several pieces, each piece is cut over its part of the band. A piece's end at an end of the band,
  or at the cylinder's end where the band ran to it, ends as asked; any other end runs on through an
  open end and stops square at one that is not. `with_threads_modelled()` gives a copy with every
  thread modelled, kept with the part until it changes.
- The groove is a helical sweep (`Sketch::sweep_helical`) of the side's maximum-material profile,
  every start in one sketch, cut from the part in one edit: an error leaves the part as it was. At
  an open end, where the faces past the end (a chamfer or fillet that does not rise above an
  external cylinder or close in below an internal one) end in planes square to the axis facing away,
  across every radius the groove reaches, the groove runs on past those faces, which cut it. At a
  pointed end of a shaft, where the only face past the end is a cone on the axis going on from the
  cylinder to a point on the axis, it runs on by default over the cone, one start only: its root on
  the cone from the groove's root at the end to the point, so that its depth falls in step with the
  cone's radius, stopping where the root is half a pitch from the axis. Elsewhere it runs out by
  default (`ThreadEnd::RunOut`), outside a shaft or inside a hole: a tapered helical sweep rising
  out of the face over the thread's last pitch, ending at its end. `ThreadEnd::Through` stops it
  square to the axis there instead. `ThreadEnd::Chamfer` chamfers an open square end at 45° to a
  tenth of a pitch past the groove's depth when the thread is recorded, and keeps an end already
  chamfered or rounded.
- Where the options give no point for a ridge to pass through, the middle of an external thread's
  ridge, and of an internal thread's groove, crosses the start end's plane along the cylinder's x
  axis. `threaded_rod(spec, length, at, ends)` makes a cylinder at the crest radius, along z and
  centred on the location as `cylinder` places it, and
  `tapped_hole(locations, spec, depth, thread_depth, entry)` a hole at the crest radius as `hole`
  does, with its thread recorded in the same edit; each puts that middle on the location's +x, so
  that a rod and a hole of one spec at one location fit.
- Refused: faces that are not one cylinder, a diameter the thread does not take, a spec of the other
  side, a start edge that is not round an end, a length beyond the cylinder or too short for its
  run-outs, a chamfer at an end that is not open and a thread deeper than its hole when the thread
  is recorded; a groove that cuts the part into more solids when it is cut (`InvalidArgument`); a
  tapped hole of a taper thread (`Unsupported`): `tapped_hole` drills cylinders.

## Possible threads

- `Part::possible_threads` searches every owner, including construction geometry outside the
  product. It lists the part's plain cylinders that may be threads: faces of one radius about one
  axis, neighbouring each other, that turn at least 270° round it in all and that `thread` takes, on
  no recorded thread and in no thread `golf_features::modelled_threads` finds. Each `PossibleThread`
  has its faces, side, axis (from the faces' lowest end along it), diameter, length and guesses; one
  with no guess is left out. Possible threads come strongest guess first, then in the order of their
  first faces.
- A guess (`ThreadGuess`) is a listed thread with a `ThreadGuessStrength` and its `ThreadReason`s,
  each a `ThreadReasonKind` and a line of text. Guesses from the size alone are of metric and
  unified threads whose cosmetic diameters (golf_threads' `Spec::cosmetic_diameters`, within the
  allowance `thread` gives) take the cylinder. Two diameters are the same size within that
  allowance. Inside a hole: `MinorDiameter` (the basic minor diameter) is `Likely`; `TapDrill` (the
  thread's tap drill) is `Possible`, and `Likely` where the part's program is SolidWorks, FreeCAD,
  Creo or Pro/ENGINEER or the hole ends in a `DrillPoint` (a cone closing it, 118° to 120° across).
  On a shaft, `MajorDiameter` is `Possible`. A `ChamferedEnd` (a 45° cone at an end, narrowing a
  shaft or widening a hole, half to twice the thread's depth across) makes a guess its size makes
  `Possible` `Likely`, and so does Solid Edge's thread colour on every face (`ThreadColour`).
- What the file said: each designation in a `Callout` note on the faces, and the one designation of
  a `Name` note, is `Strong` where `thread` takes it, with the note's class and, for a callout, the
  depth after `↧` or before `DEEP` as the guess's `length`; otherwise `Possible`, its text saying
  why. A part name (`source().name`) with one designation that fits is `Strong`. A guess takes its
  strongest reason, a file's or its size's.
- A hole the size of an ISO 273 clearance hole for an ISO 261 first choice size, or of an ASME
  B18.2.8 clearance hole, within half its last printed digit (0.0005 inch), that is no listed
  thread's tap drill (`ClearanceSize`), loses the guesses only its size made possible, and the
  others its size made likely become possible; each keeps the clearance reason. JIS B 1001 class 4
  holes are no such evidence: they are for cast-in holes, and some are listed threads' tap drills
  (M6's 7.8 is M9's, M12's 15 M16x1's).
- Guesses come strongest first, then coarse pitches before fine, metric before unified, and in
  listed order, size guesses before those only the file gave.
- `possible_threads_placed` checks only the placement's chosen bodies or, without a selection, its
  product. Empty placements have empty results and supply no mating evidence. Face handles belong to
  the original definition. Python and JS return one report per placement with `occurrence_ref` and
  `threads`. The search uses each part's own coordinates for the results and adds `MatingPart`
  (`Strong`) to a hole of one part and a shaft of another whose axes agree within the larger of
  their tolerances, that share some length along it, for each thread whose cosmetic diameters take
  both.
- `ModellingFace::notes` gives the face notes on a face; `Part::source` the part's name and the
  program its STEP file names. A thread recorded on a possible thread's faces leaves it out of the
  next call.

## Differences

- `difference_at(location, other, other_location)` and `intersection_at(...)` return independent
  exact Boolean results at the supplied placements. They read their inputs and change neither.
- `diff(other, options)` gives what is in this part and not `other` (`removed`), in `other` and not
  this part (`added`), and in both (`common`), each as its solids, largest first. Each region has a
  closed mesh, anticlockwise about its outside, its volume, centre and box, and `part()`.
  `is_same()` is true where no region is removed or added and none was left out as `ignored`. Diff
  reads both parts and changes neither. `totals()` sums the existing region volumes for `added`,
  `removed` and `common` in mm³; `net` is added minus removed. Empty lists sum to zero.
- `DiffMethod::Exact` takes `cut` both ways and `intersect`. It fails where one fails or panics,
  where a result fails `validate`, where a result's mesh has an issue other than triangles with
  corners on one line, or where the removed and common volumes are not the first part's, or the
  added and common volumes the second's, each within 1e-6 of that part's volume and within the
  combined estimated errors plus rounding. A non-finite error fails this check. Where the common
  volume is about zero and the parts' boxes meet, it also fails where a point of either part's mesh
  is inside the other's mesh by more than its deviation. Its regions' measures are the solids' own,
  and `part()` gives the solid.
- `DiffMethod::Mesh` takes `golf_facets::boolean` of the parts' meshes. Independent material bodies
  whose triangles properly cross are grouped by source-body labels and fused by clipping their
  triangles, retaining source faces. Each body's inward cavity shells remain with its outer shell.
  Edge-only contacts are separated into closed fans. Failed clipping or missing source labels is an
  error, not a reason to delete whole triangles. Contained material is absorbed by the containing
  material, never reclassified as a cavity of another body. Disjoint and touching bodies use the
  ordinary mesh repair below.
- The mesh method retries proper crossings of analytic faces at half the chord, at most twice. Each
  attempt rebuilds both operands. Source-side values use the larger of the base tolerance and the
  pair's largest edge tolerance. A crossing between faces of one body is refused without retry if
  either face is a fixed mesh, or a complete non-touching source section has a midpoint or quarter
  point strictly inside both face domains at their own tolerances. Straddling the supporting surface
  without that trimmed-domain evidence requests refinement, not terminal refusal. Otherwise a
  complete source section or coincident source surfaces accept contact without retry; distance to a
  returned touching section does not limit acceptance. A crossing with no complete section, failed
  surface projection, or within one analytic face can request refinement. Other meshing and Boolean
  failures are not retried. Exhaustion names the attempted chords and source faces. `chord` is a
  maximum, and `Diff.chord` and `deviation` report the successful attempt. Refinement is
  demonstrated for crossings between shells of one body; no single-shell coarse-to-fine fixture has
  established that guarantee.
- Source checks use original faces, shells and operands through operand preparation, before matched
  surface groups are applied. Refusals name the source faces, shells and operands. Offset and
  restored meshes are not checked against sources. Triangles made by mesh repair retain the group
  along their first side but are not checked against source faces. Fusion preserves these rules for
  crossings within a source body and refuses unresolved crossings between different bodies. Auto
  retains the mesh refusal's source selections and operand indices with the exact-failure reason.
- A mesh is repaired where it is not closed or has triangles that cross: where they cross, or form
  opposite coplanar walls, and each side is used as many times each way, each triangle with the
  mesh's inside on both sides, at one of a few distances up to twice the deviation, that crosses
  another or joins one that does through such triangles, is dropped, as a wall inside the solid;
  each point of an open edge is joined to its nearest such point within the deviation where each is
  the other's nearest; triangles left with a repeated corner, and pairs over the same corners facing
  both ways, are dropped; and each loop of open edges left is filled, split where it passes a point
  twice, where it is a crack: its fill's area at most its perimeter times the deviation. Where sides
  are then still used more than once each way, as where solids touch along a line, each fan of
  triangles round a point gets a point of its own, moved 1e-6 of the box diagonal into its solid.
  Only these meshes are repaired, not the parts. A part with an edge its faces use an odd number of
  times is not closed, and an invalid argument to any method. A part whose mesh leaves out a face
  that could not be meshed, or is still open, is an error.
- The mesh Booleans' `deviation` is the larger of the two meshes' deviations, or the chord for a
  mesh that has none, each at least 1e-6 of its mesh's box diagonal. `removed` and `added` cut the
  other mesh moved outward, each point along its angle-weighted normal by twice `deviation`, or
  further where that moves one of its triangles' planes out less than a quarter of that, as at an
  edge sharper than about 30 degrees, but at most four times that, so faces the parts share leave no
  slivers, and then put the region's points on the moved mesh back: a point on one face's triangles
  to the same place on that face's triangle before it moved, and a point on several faces' onto
  their triangles' planes. Where that turns a region's triangle over or leaves it no volume, each
  point goes to the same place on its triangle before it moved, and where that does too, the region
  keeps the moved points. A region no deeper than `deviation` from the other mesh is left out and
  counted in `ignored`; a difference shallower than twice `deviation` can be missing. A removed or
  added region whose volume is not positive is left out and counted in `ignored`, and so is each
  pair of a removed and an added region whose boxes and centres are within `deviation` of each
  other, whose volumes differ by no more than `deviation` times the area of the box, and whose mesh
  vertices are each within twice `deviation` of the other's triangles: a region cannot be both
  outside and inside the second part, so such a pair comes from a moved mesh that crosses itself at
  a thin wedge both parts have. `common` is the first mesh's common with the same moved mesh, with
  its points put back the same way, so that with `removed` it makes up the first mesh. A closed
  sheet the Boolean leaves where faces lie on each other is not a region; a removed or added one is
  counted in `ignored`. A mesh region's `part()` has a face for each set of faces of the two parts
  that `match_faces` puts together within 0.01, so a face of each part on one surface is one face,
  and `sources()` gives each face with those faces of each part. If face matching fails, each source
  face keeps its own group and `face_matching_fallback` gives the reason.
- `DiffMethod::Auto`, the default, takes the exact Booleans where they pass and otherwise the mesh
  Booleans, with the original exact failure in `fallback`, unchanged by mesh refinement. The chord
  defaults to a thousandth of the larger part's box diagonal, from 0.001 to 0.25.

## Files

- `transfer_change` accepts two committed versions in forward order on one edit stream. Across
  streams it accepts an edit result paired with the exact input version named in its operation
  record.
- `export_step` writes parts as the parts of one STEP file, named by their names or else `part<i>`,
  with their colours; `import_step` reads every placed instance back as a part where it is placed.
  `StepImport.group` preserves the product tree with the same placed parts and nested assembly
  names. Text that is not a STEP file is an `Io` error. A complete `StepImport` or `AssemblyImport`
  means no source geometry was omitted; even with an empty `validate()` result, it does not
  establish that every face meshes. Check `mesh().issues()`: a `FaceNotMeshed` issue names a face
  that failed to mesh, including one whose boundary crosses itself.
- `export_step`, `export_group` and `AssemblyModel::export_step` write each part's threads as notes
  on their faces (`ThreadOutput::Cosmetic`, the default), which `import_step` reads back with their
  spec, side, faces, axis and band. Their `_with` forms take `StepOptions`; `ThreadOutput::Modelled`
  writes each part as `with_threads_modelled()` gives it, a part used several times modelled once,
  and no notes. The grooves' flanks are written as B-spline surfaces, so `features` finds a thread
  read from them with its diameters but without its pitch or designation. `import_step` also reads
  AP242 hole callouts and CATIA thread cylinders as threads (see golf_step_io's contract), and keeps
  the file's other callouts on faces, its face names and its originating program as face notes and
  the part's program.
- `import_step` takes the reader's `ReadOptions`: lengths past `max_length` and surface searches
  past `search_limit` leave geometry out with warnings, so that a file with absurd sizes reads
  quickly.
- A written STEP or transfer file has a leaf for each body, sheet and wireframe of each part, and
  each is read back as a part of its own, keeping its kind.
- `import_parasolid_file(path)` returns a `StepImport` of Parasolid (`.x_t`, `.x_b`, `.xmt_txt`,
  `.xmt_bin`), SolidWorks (`.sldprt`, `.sldasm`), Solid Edge (`.par`, `.psm`) or NX (`.prt`) files.
  It reads an assembly's components from its folder and reports omitted faces and components or
  configuration fallback in the warnings. A file it cannot read is an `Io` error. The bindings'
  `import_cad_file` calls it for these formats.
- `import_read` gives the parts and product tree of another reader's assembly as `import_step` gives
  a STEP file's.
- `export_group` writes a `Group` of parts and groups, nested to any depth, as nested assemblies
  named by the groups' names. A part is named by its name, or else `part<i>` by its place among its
  group's members.
- `RestoredGroup::write_view_transfer` and `AssemblyModel::write_view_transfer` write public
  transfers with part revision IDs local to the file; `split_view_transfer` on both writes the same
  view transfer split into an encoded `File::Index` and its distinct `File::Part` files. Restoring a
  saved assembly in another process of the same build preserves its transfer bytes, including
  occurrence identities.
- `AssemblyTransferImport::read` keeps shared part definitions and returns rows pairing each literal
  file ID with a handle in the imported definition. Multiple rows can share a file ID.
- An occurrence reference holds a root identity and the durable placement IDs along its path. Python
  assemblies keep the identities through saves, reordering and forks. A retarget keeps its placement
  ID. Resolve the occurrence and its definition-local geometry separately.
- `Part::pickle_bytes` and `Group::pickle_bytes` write private, versioned snapshots without
  compression. A snapshot keeps exact geometry, vertex, edge and face IDs, and populated query
  caches. A group snapshot keeps the member order, nested groups, labels and colours. Repeated uses
  of one part snapshot share a part again after restore. A restored display tree keeps its
  occurrence IDs on re-export and resave. The readers reject unknown versions.
- Python assemblies use `AssemblyModel` at the native boundary. Its private snapshot stores each
  part and assembly definition once and records the display roots. Placements reference their target
  by index and carry their local transform, name and colour. A placement of a part can carry the
  bodies it places in place of the part's product (`PlacementRecord::bodies`), each as
  `ModellingBody::chosen` records it, with the identity it was first given out as;
  `ModellingBody::from_chosen` reads one back with no part, as `from_saved` reads a handle, and
  `ModellingBody::from_chosen_in` reads one back as the selection it was, keeping its identity,
  bound to the placed part restored from the same snapshot, or with no part where the placed part
  was not restored from the body's part; `from_saved_selection_in` reads a body `saved` wrote the
  same way. A Python placement keeps the bodies it was given as they were given, through saves, even
  where they now resolve to several bodies, none, or one body that others also became, so that
  giving it another target, such as a fork, places what each became there. It keeps a body given
  twice once only where both have the same identity and first identity. The placement places what
  each became in the placed part, as `resolve` gives it, each body once: both pieces of a split
  body, one body for several a fuse merged, and nothing for a removed one. `Part::with_only_bodies`
  gives that geometry as a read-only copy of the part with only those bodies and the automatic
  product, keeping every entity's id. A placement of the whole part places its product:
  `Part::product_part` gives a read-only copy with only the product's owners, keeping their ids,
  made once, or the part itself where the product is every owner, and `Untracked` where a chosen
  owner cannot be followed.
- `Part::solids` and `Part::with_only_bodies` give parts with only the chosen solids, the marks of
  their faces and the automatic product, whatever product the source chose. They hold none of the
  source's sketches or chains: a sketch or chain handle resolves to nothing in them.
- `AssemblyModel::export_step` writes each set of chosen bodies of a part as its own product, once
  however many placements choose it, and as the part's own product where the bodies are its whole
  product; an empty set writes no product and no use. A product or choice that cannot be followed is
  `Untracked`. `AssemblyModel::export_transfer` writes the bodies as the use's owners, and
  `AssemblyTransferImport::read` reads them back, with each part's chosen product.
- `Group::fork_part` gives an independently editable copy of the direct part. The copy keeps the
  topology IDs and query caches of the direct part. The index does not count nested groups.
- `import_stl` reads an STL file as a part made of mesh faces, grouping triangles that meet at edges
  turning by less than the angle given.

## Measurements

- `measure` reads ordered targets and optional input slots. Each input borrows a part and supplies
  its location, optional occurrence identity, body selection and solid assertion. A datum without a
  slot uses the report's coordinate frame. `Part::measure` uses the part's product in local
  coordinates. `AssemblyModel::measure` resolves each supplied occurrence against the assembly and
  applies its selected product.
- Entity targets are tracked handles. A selection must resolve to one entity of the supplied
  definition and be included by the input's product or body subset. A removed selection reports
  `NotFound`, a split reports `Ambiguous`, and a handle from another definition reports `WrongPart`.
  Resolve a handle explicitly before using it on a fork.
- The report keeps selection properties, totals, ordered pair measurements, diagnostics and work
  counts. Two selections default to one pair unless explicit pairs are supplied. Witnesses keep
  report and local coordinates, the input slot, its optional occurrence identity and a tracked
  handle when the entity is known. Reports own no parts.
- Convenience accessors require exactly one pair and an available value of the requested field.
  Several pairs or matching fields produce `Ambiguous`. A missing value, pair or witness set
  produces `NotFound`.
- Angles and their tolerance are in degrees. Values keep full floating-point precision. Accuracy
  targets control estimation work. A spent work limit gives a partial report. Invalid settings fail.
  Measuring curves and surfaces requires no body meshes.
- `trusted_solid` asserts that the input is closed, outward and correctly nested. Other inputs can
  report an unchecked signed boundary integral.

## Assembly detail

`compare_member_entities` takes members in one frame and uses the relative transform for each pair.
Each lookup uses the original part's handles within the selected owners. An empty selection is an
error. No new alignment search runs.

`material_diff` unites the selected solids on each side, including overlaps within a member.
Removed, added and common regions use one part in the supplied frame. Volumes refer to the united
solids. A failed union fails the detail. A failed exact partition can fall back to mesh for the
whole partition. Report the method, deviation, volume balance and any skipped regions. Numerical
totals include regions that could not be packed. Source faces, where known, refer to a side and
member of the input, so repeated placements remain distinguishable. Python exposes the corresponding
source occurrence through `source.occurrence_ref`. Resolve it on the assembly named by `source.side`
and read `source.face` on that definition. The source retains no part. Placement differences and
report details use the same method, chord and angle options as `Part.diff`. A report shares one
result across equivalent uses and both views.
