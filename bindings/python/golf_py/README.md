# golf_py

The modelling API (`golf::modelling_api`) in Python, through PyO3: the classes and functions
`bindings/golf_bind` writes from its descriptions, and `golf_py.compat`. `golf_bind`'s README has
the rules for how values are passed; the API's
[CONTRACT.md](../../../golf/crates/golf_modelling_api/CONTRACT.md) holds here too.

## Contract

- Points and vectors are tuples, lengths are in millimetres and angles in degrees. Use handles to
  select entities. Resolve saved handles on the definition being edited.
- Topology edits update the receiver and return tracked results. All aliases see a successful edit.
  Use `part.fork()` to start an independent branch.
- `fuse`, `cut` and `intersect` take one tool. Use `fuse_all` or `cut_all` for a list of tools.
  `Part.union`, `Part.difference` and `Part.intersection` return independent results. Sketches
  support `+`, `-` and `&`. `Location * Location` is `Location.mul`.
- `faces()`, `edges()` and `vertices()` give selections (`FaceList`, `EdgeList`, `VertexList`) with
  the API's selectors. Pass the part first to geometry reads and selectors, including callback
  filters such as `edges.filter_by(part, lambda e: e.length(part) > 5)`. For built-in filters,
  `parallel_to`, `parallel_to_plane` and `of_kind` make a `Filter`, `sort_along` and `group_along`
  sort and group along an axis, and `+` and `-` give a selection's union and difference with
  another. Faces, edges and vertices are equal, and hash alike, when they are the same entity of the
  same part.
- An error of the API is raised as the subclass of `GolfError` of its kind, with `kind`, `operation`
  and `entities` (optional handles), `debug_record_keys` and `operand_indices`:
  `InvalidArgumentError` and `WrongPartError` are also `ValueError`s, `UnsupportedError` a
  `NotImplementedError`, `FailedError` a `RuntimeError`, `NotFoundError` a `LookupError` and
  `IoError` an `OSError`. An `OpenedError`, a `FailedError`, says the result would have left a body
  open: its `part` is that result, with each such body turned into sheets, and its `sheets` are
  those sheets of it; the part operated on is unchanged.
- `part.sheets()` and `part.wireframes()` give `Sheet` and `Wireframe` handles beside
  `part.bodies()`. `Body.into_sheet(part)` turns a body into sheets in its part, and
  `Sheet.from_faces(part, faces)` gives a new part with copies of faces as sheets.
- `import_step`, `export_step` and `import_stl` take and give bytes, and `import_step_file`,
  `export_step_file` and `import_stl_file` read and write files by path; `step_text` gives a STEP
  file's text.
- `import_cad_file(path)` reads Parasolid (`.x_t`, `.x_b`, `.xmt_txt`, `.xmt_bin`), SolidWorks parts
  (`.sldprt`) and assemblies (`.sldasm`), Solid Edge parts (`.par`, `.psm`), and NX parts (`.prt`)
  with golf's reader. NX `.prt` files are identified by their header. Assemblies read component
  files from their folder. Import warnings report omitted faces or components and configuration
  fallback. Use the separate STEP and STL imports for those formats.
- `import_cad_file(path)` also accepts self-contained CADIR v11 files ending in `.cadir.json`. Use
  `import_cadir_file(path)` for any filename or `import_cadir(data)` for bytes (up to 256 MiB). All
  three return a `StepImport`. Check `warnings()` and `is_complete()` for omissions from the
  supplied model. Check for losses during conversion separately. Golf reads no neighbouring files
  for CADIR.
- Colours are tuples of red, green, blue and opacity, each from 0 to 1, the opacity `None` where
  none was given; a colour is given as 3 or 4 numbers, or such a tuple.
- An argument with a default takes it only where it is left out: `None` is not the default.
- Every value is a method, `part.name()` and `box.min()` as much as `part.volume()`. Only named
  values, such as `Axis.Z`, are class attributes.
- `repr` of a handle gives its complete `stable_id()`. A `FaceList`, `EdgeList` or `VertexList`
  gives `FaceList([#1, #2], history=…)` for one history and every complete stable ID for several.
  The text is for reading only: compare handles with `==` and look them up with `stable_id()`.
- `Part.debug_record()` gives a `Record` of the edit that made the revision, for diagnostics. Its
  `made_keys()`, `changed_keys()` and `removed_keys()` are record keys of the output or input
  revision only; follow entities across edits with `Changes` or the operation's result.
  `Record.sources()` gives `RecordSource`s, each with `entity()`, the full source version as
  `part()`, and `from_entity()`. `Part.revision_id()` gives the corresponding identity for an input
  part: its build, part and version as hex fields joined by dots. `Part.part_stream()` gives the
  build and part, which edits keep. Each call of a `Mesh`'s `points()`, `triangles()`,
  `unique_faces()`, `triangle_face_indices()` or `open_edges()` makes a new list.
- `render(parts, *, views=None, size=(800, 600), sheet=None, highlight=(), faint=(), hidden=(), frame=None, frame_box=None, show_hidden_edges=False, section=None, section_ghost=False, show_features=(), renderer=None, path=None)`
  draws one part, a list, or a named dictionary as a PNG `Image`. `Part.render` does not exist.
  Without views or display options, it draws iso. With `sheet=True` and no views, it draws top,
  front, right and iso; with the default sheet setting and no views, it still draws only iso.
  Multiple views, including the default section views, tile by default. `sheet=False` accepts one
  resolved view only. `Image.save(path)` writes the PNG. `Image` also has `png`, `views`, `renderer`
  `warnings` and `resolved_render`. The latter gives the effective section planes, views, frame and
  highlighted entities by stable ID, grouped by drawn part. Images are drawn on the CPU by
  `Renderer.cpu()`; `Renderer.unavailable()` draws none. The first call takes `cpu` or `none` from
  `GOLF_RENDERER`, then `GOLF_LIVE_RENDERER`, else `cpu`. `set_default_renderer` overrides it.
  `Image.renderer` is `{"name": "golf_render"}`.
- `Part.features()` gives holes and thin walls from that part. Pass the returned `Hole` or
  `ThinWall` objects to `render(..., show_features=[...])`, not versioned feature ids. The render
  selects a section plane, view, frame and highlighted faces. Explicit views and frame take
  precedence. Explicit section planes and highlighted faces are added. The render needs the visible
  part version where the analysis ran.
- `golf_py.compat` gives build123d's names over golf_py, for scripts in build123d's algebra mode:
  `from golf_py.compat import *` in place of `from build123d import *`. It is `compat.py`, which the
  module loads when it is imported. `golf/comparisons/` checks it against build123d. A failed edit
  leaves the part usable at its previous version. Use `part.fork()` before an edit to keep an
  independent branch. Select faces and edges from that branch. In `golf_py.compat`, `part.copy()` is
  another spelling of `part.fork()`. The standalone functions `mirror`, `fillet`, `fillet_cut`,
  `chamfer`, `offset` and `draft` edit and return the input part or the part that owns the
  selection. The operators `a + b`, `a - b`, `a & b` and `location * part` fork internally. Both
  inputs and the result remain independently editable. `fillet` uses blending. Request `fillet_cut`
  explicitly for a cutting fillet. `Helix(..., cone_angle)` is a tapered helix, as build123d's: the
  radius grows by `tan(cone_angle)` for each unit of height, and each turn rises
  `pitch * cos(cone_angle)`.

To keep both halves of a symmetric part, copy the half before mirroring it. The default mirror plane
is XZ.

```python
from golf_py.compat import Box, Pos

half = Pos(0, 5, 0) * Box(10, 10, 10)
whole = half + half.copy().mirror()
```

For a transfer delta, save the old state with `before = part.fork()` before editing the part. After
the edit, `golf_py.transfer_change(before, part)` compares the saved state with the edited part. For
an independent Boolean result, use `after = Part.difference(before, [tool])`. Then call
`golf_py.transfer_change(before, after)`.

Built as a `rust_python_extension` on `golf_bind`. `golf/comparisons/build_golf_py.sh` builds it in
release and copies it to `bindings/python/golf_py.so`.

## Engineering simulations

The extension includes `Simulation`, `SimulationSettings`, `SimulationBody`, `SimulationJoint`,
`SimulationMotor`, and `SimulationInsertion`. Use them for CAD assembly checks and joint motion
tests. Reports provide assertions, recorded poses, and CinemaJS recording export. See the
[simulation guide](../../../golf_simulation/README.md#python) and its runnable Python example.

## System models

`golf_py.system` (`golf_py/system.py`, loaded with golf_py) builds a model of signals, states,
clocks, events and a physical network in Python, with a unit string on each declaration, and
compiles it with `golf_simulation::system`. `System.compile()` gives a `Model`; a `Run` of it
advances in native code, and Python is not called during a step. The native classes are
`SystemModel` and `SystemRun`; they take and give structured values as JSON text. A call does not
release the interpreter, so a host that must stay responsive advances in bounded chunks, as
`Experiment` does. The examples are in `golf_simulation/examples/system/`.
