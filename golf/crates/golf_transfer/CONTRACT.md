# \<!-- Copyright (C) 2026 Admix Pty. Ltd. contract

- A file is a whole model (`File::Model`), a split model index (`File::Index`), one part of a split
  model (`File::Part`), or a change (`File::Change`).
- `File::Index` holds the model's warnings, display, assembly tree, script uses and layout, with
  `parts` replaced by `[sha256, size]` rows (`PartRef`) in row order; the same SHA-256 may appear in
  several rows. Each leaf and script use names its part row by `PartRevision::file_local(row + 1)`.
- `File::Part` holds one `Part` with `ownership.part` set to `PartRevision::file_local(1)` and an
  optional `slots` row matching `Model::script_slots`. A part file's encoded bytes depend only on
  the part and the mesh options, for one writer version. No field inside `Part` holds a `PartKey`,
  `OccurrenceId` or build id.
- Views may append one identity row per definition to the model or index. Each row contains the
  original part revision and seven arrays of 16-digit lowercase hexadecimal tracking numbers in
  body, vertex, edge, face, mark, thread and face note order. Each array follows its record table,
  flattening marks in face-group order. Each number occurs once per kind and definition. A shared
  part file carries no identity row. Placement references come from the assembly tree.
- `split` turns a `Model` into an `Index` and its distinct encoded `File::Part` files in first-seen
  row order. `join` rebuilds a `Model` from an `Index` and part file bytes by SHA-256, copying a
  shared part per row, setting `ownership.part = PartRevision::file_local(row + 1)`, rebuilding
  `script_slots` in row order, and refusing a missing part, a SHA-256 or size mismatch, a non-part
  file, or mixed `slots` presence with `Error::Split`.
- `Model::from_assembly(&assembly, &Options)` writes the parts, the node tree with placements and
  colours, and each part once however many leaves use it. A part has tables of curves, surfaces,
  vertices, edges and faces, and an ownership table: its bodies, then its sheets and wireframes
  (`sheets_and_wireframes`), each with the shells it owns. A body has a closed bounding face shell
  and can have void shells; a sheet owns one face shell and a wireframe one wire or point shell.
  Each curve and surface is written once however many edges and faces use it. Edges and faces have
  their own placements.
- Every record has its key as `Id { index, version }`. `Id::text` gives the text scripts and
  `inspect` use, such as `Face(3v1)`.
- With `Options::meshes`, each face has its own triangles, normals and points (`f32`, in the part's
  frame, not shared with other faces), and each edge has a line through the points meshing plans for
  it. A face whose points all have one normal, such as a flat face, has that normal once. A face
  that does not mesh has no mesh, and the model's `warnings` name it.
- Each face with marks has a row in its part's `marks`: the face, and each mark, in the face's
  order, with its id (its key), its pcurve in the face's surface parameters with origin 0, its
  increasing range and its tolerance. `IdMap::marks` gives the rebuilt marks of each mark id, and a
  restored pickle gives each mark the identity it was saved with. With `Options::meshes`, each mark
  also has a line through points at that tolerance, in the face's frame as an edge line is.
- A part's `threads`, its tenth field, has a row for each thread the part records on a cylinder and
  does not model: its id (its key), its faces, its spec (a listed designation, or the ISO form's
  diameter, pitch, starts, hand and class, each with any allowance), its side, its frame in the
  part's frame, the cylinder's radius, its band along the frame's z with whether each end follows
  the cylinder's end, how each end was asked to end, and its phase. Reading rebuilds the kernel's
  thread from these, gives it those faces, and `IdMap::threads` gives the rebuilt thread of each id;
  a restored pickle gives each thread the identity it was saved with. For viewers, which have no
  thread tables, the row also has the designation with its class, the hand, starts and pitch, the
  band where it is now (an end that follows the cylinder at the end of its faces along the axis),
  and the major and minor diameters on its side. Reading does not use them.
- After `threads`, a part's `face_notes` has a row for each text the file the part was read from
  gave about some of its faces: its id (its key), its faces, its kind (`callout` or `name`) and its
  text; `IdMap::face_notes` gives the rebuilt note of each id, and a restored pickle gives each note
  the identity it was saved with. `program`, the last field, is the program that wrote that file, or
  null. A note on no face, or on a face outside the part's shells, is
  `RecordError::FaceNoteOutsideShells`.
- A part's sketches and chains are not in a transfer file, which shows bodies. A saved pickle keeps
  them in its private snapshot (`PartGeometrySnapshot::profiles`), each with its key, plane and
  curves. `PartGeometrySnapshot::restore` gives the version captured itself, read-only: the same
  key, every vertex, edge, face, body, sheet, wireframe, mark, profile, thread and note at the key
  it had, the same empty slots, identities and forks. `Part::to_part_with_keys` rebuilds a part with
  every record at the key its id names, and refuses one that does not get it with
  `RecordError::TopologyKey`. `IdMap::profiles` maps each saved key to its restored one.
- `Model::read_assembly` and `Part::to_part` rebuild parts with the same geometry, topology,
  tolerances, colours, marks and threads, check them with `Part::validate` (and
  `Part::validate_marks` where they have marks), and give an `IdMap` from each file id to all
  rebuilt keys. A curve or surface has its own depth; a curve on a surface keeps the depth the file
  gives it. `to_part` returns an owned part. Leaves rebuilt by `read_assembly` share each part that
  the file lists once. Two records with one id are an error.
- A part change can append the target definition and seven tracking tables in ascending record key
  order (index, then version). A saved view matches the source revision before the unedited origin.
  It reorders the target numbers to match the resulting records and retains file-local ownership. A
  missing or incompatible target table requires refresh. Native changes can omit the table for
  snapshots that have yet to commit tracking.
- `PartChange::between(before, after)` gives the records of `before` that `after`, a later edit of
  the same part, does not have, and the records `after` adds. A replacement geometry record has a
  new key, so it is removed under its old id and added under its new one. References from added
  records to records the model has are by `Id`. `Model::apply` applies a change. Ids only match
  within one part's edit history: a part built again from a script has unrelated keys.
- `Model::apply` leaves the model unchanged on any error. A part change from a version the model
  does not have, or from a view export's row (`PartRevision::is_file_local`), is
  `ChangeError::WrongBase`. A part change that alters which owners make up the product of a part the
  model's tree places body by body (a model without script uses), other than by what the product's
  owners became, is `ChangeError::RefreshRequired`, at any step of a change, judged against the tree
  as the earlier steps left it. Both ask for the full model.
- A change has a `marks` row for each face whose marks it changes, by id for an existing face, with
  all the face's marks; a row with no marks clears them. A removed face's marks go with it.
- A change has a `threads` row for each thread it adds or changes, with all its fields, a face that
  is not new by id; the row replaces the thread with its id. `Removed::threads` lists the ids of the
  threads it removes. A thread whose face the changed part does not hold is
  `ChangeError::ThreadsMissingFace`. Face notes change the same way, with `Removed::face_notes` and
  `ChangeError::FaceNotesMissingFace`; a change carries the part's current program.
- A change carries the current part colour, including a cleared colour. It gives a new colour or a
  clear for each recoloured face under its existing id. Both replay and the viewer keep its mesh.
- Part export requires a committed source. A pending or revoked candidate returns an error.
- Part-only changes store ordered successor steps. Replay derives the final bodies from those steps
  and checks each body against the target part. Each split allocates leaf ids in key order.
- Assembly changes carry the actual leaf ids and can advance selected uses of a part. Every removed
  assembly leaf retains its replacement list. Only a creation step issues a new leaf id. Script and
  assembly leaf ids use separate files.
- Script exports record each use of a whole part, including empty parts. Each use records its part
  version, parent, child index, local transform, optional name and colour. The assembly layout
  stores ordered references to shared part and assembly definitions, including empty assemblies.
  Readers check the expanded layout against the occurrence tree. An authored occurrence change
  identifies both its source and target layouts. Replay validates the target before replacing the
  source. A mismatched source requires a full model refresh. A native occurrence change requires a
  model without an assembly layout or a script-use table.
- A saved model snapshot can carry `script_slots`, after `script_uses`, with the slot generations
  needed to restore vertex, edge and face ids. It has one row per part, and a model with slots must
  have script uses. Each row holds three arrays of vacant slot generations, in vertex, edge and face
  order and ascending slot index; occupied slots use the ids in the topology rows.
  `Part::to_part_with_slots` restores them. A viewer can skip this field. A part change clears it.
  An authored assembly change keeps it if the part versions and their order do not change.
- `Record` identifies the entities an edit made, changed or removed. Boolean results carry ordered
  lists of target and tool body sources. Each source gives its part version and body key.
- `Model::display` carries optional part styles, view, sections and framing in the third field,
  after `parts` and `warnings`.
- A leaf (`Leaf::owner`), a script leaf id and a successor step name a body by its id, and a sheet
  or wireframe by `[kind, id]` (`OwnerId`).
- `Ownership::product` lists the owners that make up a part, in the order of its owners, or is
  `None` for the automatic choice: all bodies where there are any, otherwise all sheets, otherwise
  all wireframes. A part's whole records are written either way.
- A `ScriptUse` places a leaf for each of its `owners`, in the order of the part's owners, or for
  each owner of the part's product where `owners` is `None`; a list may be empty. A part change
  carries each chosen owner to what it became of its own kind, as tracking does: a body that became
  a sheet leaves the use empty. Reading refuses a product or use that names an owner the part lacks,
  or a part the file lacks, or names one twice or out of order (`RecordError::ChosenOwner`), and a
  layout placement with saved body handles (`PlacementRecord::bodies`), which only a saved model
  holds. Each saved body handle (`ChosenBody`) names the part version it was read from, its key
  there, its identity, and the part version and identity it was first given out as.
  `AssemblyLayout::validate` refuses a placement of an assembly that chooses bodies
  (`TreeError::ChosenBodiesOfAssembly`).
- A part version (`PartRevision`), where an ownership table, a leaf, a script use, a part change or
  a record source names one, is three lowercase hex strings of 48, 16 and 16 digits: the build, the
  part and the version of its `PartKey`. A reader without 64-bit integers keeps every digit. Reading
  refuses another length or upper-case digits. A view export names its parts by their row, from 1,
  with a build of all zeros (`PartRevision::file_local`); such a revision means nothing outside its
  file.
- The root and every placement carry opaque durable identities. A part occurrence is identified by
  its root and the ordered placement identities along its path. Multiple owner leaves of one placed
  part share that occurrence. An authored layout and its expanded tree agree on placement
  identities. Native and authored changes keep the same root identity.
- `File::to_bytes` writes the header `GOLFTRNS`, the little-endian `u16` version 23, and one
  MessagePack value in which each record is an array of its fields in the order the schema declares
  them, a tagged one with its string `kind` first. A mesh's points and normals and an edge line's
  points are each one byte string of little-endian `f32` values; a mesh's triangles are one byte
  string of a width byte, 2 where every index fits in 16 bits and 4 otherwise, then little-endian
  indices of that width. A reference is a table index, or an id as `[index, version]`.
- `File::from_bytes` reads version 23 only. Versions 2 to 22 give `Error::OlderVersion`, which asks
  the user to rerun the script with the current tool, and other versions `Error::Version`. It
  rejects truncated files, bytes after the end and records with fields it does not know, so a change
  to any record changes the version. `File::to_bytes` and `File::from_bytes` refuse a body whose
  bounding shell is open, a wire or a point, a model whose `script_slots` has no script uses or not
  one row per part, a `File::Part` whose `ownership.part` is not `PartRevision::file_local(1)`, and
  a `File::Index` with a malformed SHA-256 digest, conflicting sizes for one digest, or a leaf or
  script use naming a row outside `1..=parts.len()`.
- Export refuses an offset surface that needs more patches than the reader's default patch budget
  (`Error::Unsupported`). Reading refuses a revolution whose `extent_scale` is not the one its
  profile gives (`ValueError::RevolutionScale`).

```rust,ignore
use golf::transfer::{File, Model, Options};

let options = Options { meshes: Some(golf::mesh::Tolerance::new(0.1, 15f64.to_radians())) };
let model = Box::new(Model::from_assembly(&assembly, &options)?);
let bytes = File::Model { model }.to_bytes()?;
let File::Model { model } = File::from_bytes(&bytes)? else { unreachable!() };
let read = model.read_assembly()?;
let assembly = read.assembly;
let ids_by_leaf = read.maps;
```
