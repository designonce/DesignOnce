# golf_js

The modelling API (`golf::modelling_api`) in JavaScript, through wasm-bindgen: the classes and
functions `bindings/golf_bind` writes from its descriptions. Its README has the rules for how values
are passed; the API's [CONTRACT.md](../../../golf/crates/golf_modelling_api/CONTRACT.md) holds here
too.

| Target           | What                                                                                                                      |
| ---------------- | ------------------------------------------------------------------------------------------------------------------------- |
| `:golf_js-node`  | the package for Node: `golf_js.js`, its WebAssembly module and its `.d.ts`                                                |
| `:golf_js-web`   | the package for browsers, as an ES module                                                                                 |
| `:test-fixtures` | the comparison fixtures in Node (`test/fixtures.mjs`), against the reference results in `golf/comparisons/reference.json` |

## Contract

- Points and vectors are arrays of numbers; several points are one flat array. Lengths are in
  millimetres and angles in degrees. Files are bytes. Entity selections are handles.
- golf_js reads STEP (`import_step`) and STL (`import_stl`) bytes. It has no other CAD import:
  golf_py's `import_cad_file` reads CADIR v11, Parasolid, SolidWorks, Solid Edge and NX files from a
  path.
- Topology edits change the receiver and return tracked results. Call `part.fork()` before the edit
  to keep two independently editable parts. A failed edit leaves the part usable.
- Use `fuse`, `cut` or `intersect` for one tool, and `fuse_all` or `cut_all` for several.
  `Part.union`, `Part.difference` and `Part.intersection` return independent results. `a.mul(b)`
  moves location `b` by `a`.
- Pass several parts in a `PartList`. Its `push` stores the current state. Its `get(i)` and
  `to_array()` return independent forks. `fork_parts()`, `solids()` and `placed_at()` return
  JavaScript arrays. Sketch, curve, location and selection lists also support `push`.
- Pass the part to read a handle or filter a selection, as in `edge.length(part)`. Face distance and
  coaxiality take an optional last argument for the other part. For a JavaScript map use the
  handle's `stable_id()` within one history. Use `equals` for equality. A fork can have the same
  printed ids. `toString()` of a handle gives its complete `stable_id()`. A face, edge or vertex
  list gives `FaceList([#1, #2], history=…)` for one history and every complete stable ID for
  several. The text is for reading only: never parse it to compare or find handles.
- Named axes, planes and other values are static properties: `Axis.Z`, `Plane.XY`, `SortBy.AREA`.
- An error of the API is thrown as an `Error` named `GolfError`, with `kind`, `operation` and
  `entities` (optional handles), `debug_record_keys` and `operand_indices`. One of kind `Opened`, a
  result that would leave a body open, also has `part`, that result with each open body turned into
  sheets, and `sheets`, an array of those `Sheet`s; the part operated on is unchanged.
- `part.bodies()`, `part.sheets()` and `part.wireframes()` give a `BodyList`, `SheetList` and
  `WireframeList` of handles (`length`, `get(i)`, `to_array()`).
  `part.set_product(bodies, sheets, wireframes)` takes those lists to choose the owners that make up
  the part, and `set_automatic_product()` returns to all bodies, else sheets, else wireframes.
  `part.with_only_bodies(bodies)` gives a read-only copy with only what those bodies became.
  `body.into_sheet(part)` turns a body into sheets in its part, and `Sheet.from_faces(part, faces)`
  gives a new part with copies of faces as sheets. `Part.sew(parts, tolerance)` sews every face of
  the parts into sheets and `Part.sew_solid` into solids; `sheet.into_solid(part, tolerance)` makes
  a sheet a solid. Where a result does not close, the error is of kind `Opened`.
  `part.thicken(distance)` makes each sheet a solid between it and its faces moved along their
  normals, and `part.offset(distance)` moves each sheet and keeps it a sheet; at a crease both round
  the moved faces where they move apart and trim them where they move into each other.
  `Part.fillet_between(first, a, second, b, radius, side_a, side_b, section, arc)` gives a new part
  holding the fillet between face `a` of `first` and face `b` of `second` as sheets. The sides
  default to `FilletSide.Front`, the section to `FilletSection.Circle` and the arc to
  `FilletArc.Short`; `FilletArc.Mirror` reflects the arc about the line between the contacts,
  `FilletArc.Complement` takes the longer arc, and `FilletArc.MirrorComplement` both.
- Colours are arrays of red, green, blue and, where one was given, opacity, each from 0 to 1;
  `undefined` is no colour.
- Every value is a method, `part.name()` and `box.min()` as much as `part.volume()`. Only named
  values and a list's `length` are properties.
- `Part.debug_record()` gives a `Record` of the edit that made the revision, for diagnostics. Its
  `made_keys()`, `changed_keys()` and `removed_keys()` are record keys of the output or input
  revision only; follow entities across edits with `Changes` or the operation's result.
  `Record.sources()` gives `RecordSource`s, each with `entity()`, the full source version as
  `part()`, and `from_entity()`. `Part.revision_id()` gives the corresponding identity for an input
  part: its build, part and version as hex fields joined by dots. `Part.part_stream()` gives the
  build and part, which edits keep.
- `part.features()` gives holes and thin walls from the part, with their faces and measurements.
- golf_js draws no images: drawing on the CPU in WebAssembly blocks the page. It has no `Renderer`,
  `Rendered` or `Run.render`; Python has them. A page shows parts with Cinema JS.
  `session.check_run(run, events)` checks a run without a preview, and
  `session.handle(request, events)` answers every request but `render`, which gets a `bad_request`
  reply.
