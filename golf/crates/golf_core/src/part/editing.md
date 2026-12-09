# Writing checked operations

Use `Part::edit` to advance an owned part. It moves the warm cache through the operation and
installs the successor on success. Use `Operation::construction` to start a new part.

## Constructing a part

```rust
use golf_core::part::{ChangeMap, Part, Operation, OperationError};
use golf_spaces::Point3;

fn make_point() -> Result<(Part, ChangeMap), OperationError> {
    let mut operation = Operation::construction()?;
    let mut batch = operation.batch()?;
    let point = batch.add_vertex(Point3::ZERO, 1e-7)?;
    let shell = batch.add_shell_contents(golf_core::part::ShellContents::Point(point))?;
    batch.add_body(shell, Vec::new(), None)?;
    let result = batch.materialize()?;
    let point_key = result.vertex(point)?;
    let position = operation.part()?.vertex(point_key)?.point_local();
    assert_eq!(position, Point3::ZERO);
    operation.commit()
}
# make_point().expect("the point construction accepts");
```

Create all records needed by a batch using its typed references. An edge takes references to its
curve and endpoints; a face takes its surface and coedges; a shell takes its faces. A reference from
another batch fails even when its numerical draft index happens to match.

Register a surface or free curve once and reuse its `Arc` when its record should be shared.
Registration deduplicates that allocation both within a batch and against unchanged stored records;
equal geometry in a different allocation remains a different record. Supported-curve registration
also checks the support record, shape, pcurve allocation and depth. Adding a curve on a replacement
surface does not implicitly migrate an old supported curve; handle the old record explicitly.

## Editing and querying

1. Call `accepted.edit(|operation| ...)` on the mutable part.
2. Open a batch and bind existing keys with `vertex`, `curve`, `surface`, `edge`, `face` or `shell`.
   Submit commands using the resulting references. Each command must have valid inputs when
   submitted; later commands cannot repair an earlier command error.
3. Call `materialize`. Read the resulting replacement/removal mapping to update keys kept by the
   operation. Resolve newly created references with that batch's result.
4. Borrow `operation.part()` for queries. When those borrows end, start another batch on the same
   working tables. Bind its current keys again; do not pass references from an earlier batch.
5. Return from the closure. On success, `edit` installs the accepted part and returns the closure's
   result and the composed revision map. An error or panic revokes the candidates. The caller can
   retry from the original model. An earlier command failure also prevents acceptance.

Use `Part::edit_with_report` to install the accepted part and receive its provenance and revision
map. To keep an operation open, pass an owned `Part` to `Operation::new`. Commit the operation to
receive the edited part. Fork a retained version to edit it separately, with a new history.

A materialized query can supply inputs to a later batch without retaining a part snapshot:

```rust
use golf_core::part::{Part, Operation, OperationError, Reason, VertexKey};
use golf_spaces::Point3;

fn move_after_query(input: Part, vertex: VertexKey) -> Result<Part, OperationError> {
    let mut operation = Operation::new(input)?;
    let mut batch = operation.batch()?;
    let vertex = batch.vertex(vertex)?;
    batch.raise_vertex_tolerance(vertex, 1e-5, Reason::Gap)?;
    let vertex = batch.materialize()?.vertex(vertex)?;
    let position = operation.part()?.vertex(vertex)?.point_local();
    let mut batch = operation.batch()?;
    let vertex = batch.vertex(vertex)?;
    batch.set_vertex_point(vertex, position + Point3::X)?;
    batch.materialize()?;
    Ok(operation.commit()?.0)
}
# let mut construction = Operation::construction().expect("a stream is available");
# let mut batch = construction.batch().expect("construction can be staged");
# let vertex = batch.add_vertex(Point3::ZERO, 1e-7).expect("the point is finite");
# let shell = batch.add_shell_contents(golf_core::part::ShellContents::Point(vertex)).expect("point shell");
# batch.add_body(shell, Vec::new(), None).expect("point body");
# let vertex = batch.materialize().expect("the point is valid").vertex(vertex).expect("the point was installed");
# let input = construction.commit().expect("the point accepts").0;
# let moved = move_after_query(input, vertex).expect("both edit phases accept");
# assert_eq!(moved.vertices().next().expect("the moved point exists").1.point_local(), Point3::X);
```

Queries never flush pending commands. Materialization checks the complete graph: a surviving edge
cannot refer to a removed vertex, a face cannot refer to a removed edge, and a shell cannot refer to
a removed face. Explicitly replace or remove dependents in the same batch. Structural checks do not
require a closed solid; operations that require one must perform their acceptance checks before
committing.

`Part::face`, `edge`, `shell` and `vertex_query` give the geometric and topology queries of a part;
`Part::view` gives the `PartView` that `geometry`'s functions take. Keep numerical results after the
query borrow ends. A query identity belongs to the exact candidate version; use the explicit batch
mappings when carrying record keys to later phases.

Replacing a surface requires explicit handling of its supported curves in the same batch. Use
`replace_surface_curve` to move a curve onto the replacement support, or `replace_free_curve` or
`remove_curve` as appropriate. Adding a separate surface leaves existing supported curves alone.

## Borrowing a face query

A face query borrows the model and its cache entry. Keep the returned domain if it must survive
cache release, materialization or destruction of the part.

```rust
fn retain_domain(part: &mut golf_core::part::Part, key: golf_core::part::FaceKey)
    -> Result<std::sync::Arc<golf_core::part::FaceDomain>, Box<dyn std::error::Error>>
{
    let domain = part.face(key)?.domain()?;
    part.release(golf_core::part::Level::FaceMesh, &[key])?;
    Ok(domain)
}
```

A live query prevents exclusive access to its part.

```compile_fail,E0502
fn release(part: &mut golf_core::part::Part, key: golf_core::part::FaceKey) {
    let face = part.face(key).expect("present face");
    part.release(golf_core::part::Level::FaceMesh, &[key]).expect("valid part");
    let _ = face.domain();
}
```

```compile_fail,E0502
fn materialize(operation: &mut golf_core::part::Operation, key: golf_core::part::FaceKey) {
    let face = operation.part().expect("working part").face(key).expect("present face");
    operation.batch().expect("open batch").materialize().expect("valid batch");
    let _ = face.domain();
}
```

```compile_fail,E0505
fn drop_part(part: golf_core::part::Part, key: golf_core::part::FaceKey) {
    let face = part.face(key).expect("present face");
    drop(part);
    let _ = face.domain();
}
```

## Read-only records

A part exposes borrowed records and keeps its tables private. Mutations go through an operation's
batch commands.

```compile_fail,E0616
fn replace_table(part: &mut golf_core::part::Part) {
    part.geometry.vertices.clear();
}
```

```compile_fail,E0594
fn change_point(part: &golf_core::part::Part, key: golf_core::part::VertexKey) {
    part.vertex(key).expect("the vertex exists").point_local = golf_spaces::Point3::X;
}
```

Importers that skip malformed input can use `check_vertex`, `check_tolerance` and `check_loop`, and
`geometry::check_parameter_range`, before submitting commands. These pure validators return the same
input errors without failing an operation. Submitted command errors remain terminal.

## Failure and branching

Propagate command, query and materialization failures with `?`. Dropping the operation aborts all
its batches and revokes the candidates. A failed `Part::edit` preserves the accepted input. Ignored
command errors still prevent commit. Dropping a submitted, unmaterialized batch also prevents
commit; dropping a truly empty batch is harmless.

For alternative modelling strategies, return failure and explicitly start the other operation on the
retained accepted input. Do not catch a failed strategy and keep editing its candidate.

Use `snapshot()` to retain a read-only version of a part. Use `fork()` to start a separate edit
stream, even while an operation edits the source stream. The fork shares the records, indexes and
cache and returns a map between the two keys. A fork of a pending candidate keeps the parent's
validity until the parent commits. Aborting the parent revokes reads through the fork.

Keep the operation in its callback until the callback returns. A callback that leaves a replacement
operation fails and revokes the original candidates, including during unwinding.

## Composable helpers and cleanup

Wrap a helper's work in `operation.step(|operation| { ... })` when it borrows an outer session.
Propagate its typed errors with `?`. A failed step poisons the owner even if its caller catches the
error, and unwinding does the same. A helper uses the borrowed operation's batches and cannot accept
the outer session independently. Standalone operations own their session and commit once.

`operation.remove_unused()` is a cleanup step that inspects the materialized candidate and submits
one removal batch. It removes edges unused by faces, vertices unused by the remaining edges, curves
unused by those edges and surfaces unused by faces or the remaining curves. Unattached faces and
open/empty shells remain. Use the returned revisions to update worklists. Call it explicitly at the
appropriate operation stage; materialization never prunes implicitly.

Surface-curve commands normally derive nesting depth from their supporting surface. The explicit
`add_surface_curve_at_depth` and `replace_surface_curve_at_depth` commands preserve a supplied depth
when registering or transforming existing geometry. Depth participates in registration identity and
must not exceed the geometry nesting limit. These commands still require explicit support handling
when a surface is replaced.

`Operation::move_by` materializes a rigid move as a checked batch. It replaces changed points, edge
placements and face placements, then propagates shell replacements. The returned revision map
converts saved keys. Identity movement keeps the same keys and part version. Completed
parameter-space domain values and edge plans transfer; world-space values recompute and domain
bindings resolve to replacement handles. Domain IDs can precede the current keys: use the bound
domain when resolving them.

`Operation::mirror_by` reflects the complete current candidate, explicitly reconstructing every
retained supported curve on its reflected surface and mapping each pcurve. It reverses face loops
and clears domain/mesh values conservatively. Reflection removes unused curves and surfaces while
retaining other orphan records. `accepted.mirrored(&mirror)` provides the same atomic wrapper as
`moved`. Unsupported geometry fails the entire operation, including earlier query phases.

`split_edge` and `split_face` run as guarded operation steps, each materializing one complete batch.
An edge split returns both pieces and its new vertex; every loop uses the pieces in its original
direction. A face split returns the kept and new faces, preserves their metadata, retains other
loops on the kept face, and adds the new face to each shell of the original. Their result structs
include the batch revision map. Update saved keys with that map before another query or edit. The
final commit still returns the composed map from the operation's original part.

Placed-geometry registration returns a typed curve reference and its placement. Explicit support
registration checks the exact supporting shape allocation and retains supplied depth; a free curve
or a different support fails the operation. `add_placed_edge` and `add_placed_face` register their
geometry while retaining typed references for the remainder of the batch.

`join_edges` checks that its joint belongs only to the two input edges and that both bound the same
faces. It stages the new edge, updates every affected loop, removes both inputs and the joint, then
materializes once. Its result includes the new key and batch revisions; source relationships retain
both inputs independently of those removals.

`merge_faces` requires one placed surface and sense. It chains the remaining boundary, keeps the
first face's colour, combines tolerances and maximum marks, and removes the second face from its
shells. A shared edge remains if another face uses it; vertices remain if another edge uses them.
Unused curve and surface records remain until explicit pruning. Its result supplies the kept face's
new key and batch revisions, with both faces retained as qualified origins.

On a part, `release` evicts selected meshes or edge parameter plans even during an edit. It
preserves ownership. Maintenance changes no model key, version, topology or geometry. It also works
on an idle retained version without accepting another model edit. Domains are made when their faces
are installed and are not released; `domain_failures` reports the faces whose domains failed, in key
order.

## Validation policy

Materialization maintains graph consistency through checked inputs and complete replacements.
Explicit inspection has three independent layers: `validate_structure` checks records, bindings,
loops and indexes; `validate_geometry` checks curve endpoint/vertex agreement; `validate_closure`
checks edge-use counts and directions. `validate` combines those checks in their established order.
Structural inspection reads existing cached bindings without computing domains.

Choose the acceptance checks required by the modelling operation before committing. Open models can
pass structural/geometric inspection while closure reports unpaired edges. Existing complete solid
operations retain their combined validation, changed-loop and shell orientation/sign checks.
Intermediate query phases use the checks appropriate to their current construction stage.

## Provenance and reports

Revision mappings describe designated replacements and removals. Provenance separately describes
which original inputs each final output came from; a merge can have several origins and a split can
give several outputs the same origin.

Get a checked source descriptor with `part.source(geometry::Entity::Vertex(key))`, or the
corresponding entity kind. Add it with `batch.add_source(BatchEntity::Vertex(output), source)`.
Existing-record replacements inherit their previous origins; explicit sources add to that set. New
records have no origins until noted. Use source descriptors from a materialized query phase, or
committed read-only operands. A source from another unfinished operation is rejected.

`operation.report()` inspects the current materialized candidate. It lists final made/changed
records under its output part key, removed original records under its input part key, and source
identities with their own part keys. Sources trace through earlier candidates to original inputs,
including when a record's provenance changes without changing its geometry key. Reports retain no
source part stores and perform no geometric computation.

Use `commit_report` to receive the accepted part and its report. The report owns the revision
mapping. Use `commit_with_report` when the caller needs a separate copy of the mapping as well.

Reports keep tolerance events in command order across batches and record kinds. Use
`raise_vertex_tolerance`, `raise_edge_tolerance` or `raise_face_tolerance` with a modelling
`Reason`; these preserve the current maximum mark and ignore valid requests below the current
tolerance. Invalid requests still fail the operation. Primitive `set_*_tolerance` commands
explicitly replace the value/mark and record a change without a modelling reason.

An event names its installed candidate record. If the batch removes an existing record, its event
names that record in the previous candidate. This historical qualification survives later removals.
An addition discarded before materialization has no installed key and contributes no event.

## Importing and read-only placement

Import parsers may retain their own input points and curves while staging a batch. They never read
pending records. A parser can omit an unsupported input before submitting commands; a failed command
still aborts the whole operation. Apply pruning, tolerance repair and structural checks through the
same operation before returning an accepted part.

For read-only classification use `part::PlacedPart`: its frame is query data, its view cannot edit,
and it does not copy the input's cache. Retained memo bindings must name the records in that query
frame. `golf_ops::query_boolean` constructs temporary geometry for a synchronous Boolean query and
shares the inputs' cached values.

Materialization gives every replaced record its final key for that candidate. Domain numerical IDs
may belong to an earlier retained parameter computation: resolve them through `bound_domain`, never
cast them directly to current record keys.

Cleanup algorithms use `operation.command_targets()` when their scope is records explicitly created
or replaced by commands. Dependency rebuilds also appear in reports and revision mappings, but do
not by themselves request geometric cleanup. Command targets are mapped to current keys across
batches and removed when their records are removed.
