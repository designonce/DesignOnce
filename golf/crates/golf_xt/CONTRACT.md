# golf_xt contract

- `XtFile::parse` reads text (flag `T`), neutral binary (`PS\0\0`) and bare binary (`B`, either byte
  order) data, after the text keyword header when there is one. It succeeds only when every node up
  to the terminator was read; data that is not XT, a header that cannot be read and a node sequence
  that cannot be followed are errors. `XtFile::parse_partial` keeps the nodes read before such a
  break and gives the break in `stopped`.
- Node types are defined by the base schema `SCH_13006` (`SCH_13006`), changed by the schema a file
  embeds at the first node of each type: fields copied, deleted, inserted and appended, and types
  the base lacks described in full, which read like any other with the file's field names. A file
  that embeds no schema is read with the crate's definitions for its schema number where it has
  them, otherwise with `SCH_13006` and an `UnknownSchema` issue.
- Each node holds one value per transmitted field of its type, in order: a scalar for element count
  0, an `Array` of the node's variable length for count 1 and of n for count n. Values are the
  numbers in the file: an unset integer is `NULL_INT`, an unset real `NULL_REAL`, and a text `?`
  vector three `NULL_REAL`s, so text and binary read the same. The typed readers (`Value::as_int`,
  `as_real`, `NodeRef::int`, `real` and others) give `None` for an unset value. A pointer is a node
  index, 0 for null; `XtFile::node` and `NodeRef::target` give `None` for an index no node has,
  which the format reads as null.
- Text: line breaks, carriage returns and the spaces that end each line are not part of the data, so
  a number or string split across lines reads whole. In files from Parasolid 12.1 on, `\\`, `\n`,
  `\r` and `\0` are a backslash, LF, CR and NUL, and `\9` nine spaces; a backslash before anything
  else is kept with an `UnknownEscape` issue.
- When the header gives a user field size, that many integers after every node are its `user_field`.
- In a deltas file, the byte after each pointer of a node type the reference documents is kept in
  `pointer_flags`, and an hvec is read in full: its position is the value, and its other eight
  numbers are kept in `hvec_rest`. The file's nodes are those of its first section, up to the first
  terminator. `XtFile::deltas` gives every section: nodes up to a terminator (`added`), then, except
  in the last section, a list of node indices and types ended by a null index (`removed`), an
  integer (`changed_count`) and nodes up to a terminator (`changed`). The section ends where the
  data does after either terminator. A section that cannot be read is a `DeltasBreak` issue, with
  the sections before it kept.
- A second node with an index already used is left out (`DuplicateIndex`); bytes after the
  terminator are a `TrailingData` issue.
- `XtFile::check_pointers` lists the pointers that reach no node and those that reach a node of a
  type their class does not allow.
- Any input, however damaged, gives a value or an error without a panic; no allocation is larger
  than the input allows, and reading does not recurse.

## The model

- Every node of a topological or geometric type becomes an entity, whether or not a body reaches it.
  A node of a type the model does not know that a curve or surface pointer reaches is an `Unknown`
  curve or surface. A missing, unset or wrongly typed field the entity needs leaves it out, and one
  it can do without leaves that part `None`; either is an `Issue` with its kind. Every chain and
  ring is followed with a guard: one that revisits a node ends there with a `Cycle` issue. Building
  never panics and never recurses on links read from the file.
- `parts` are the root body or assembly, the entries of a root part list, or a partition WORLD's
  bodies and assemblies; `partition` gives the WORLD's chains.
- An edge's end vertex is its positive fins' vertex, its start its negative fins'; a ring edge has
  neither. A loop of one fin without an edge is an isolated vertex. A fin without a loop is a dummy
  fin, kept in `Edge::fins` and left out of `edge_fins` and `edge_faces`.
- Curves and surfaces evaluate with the reference's parametrisations, with two changes real files
  require: a cone is `P + v A + (X cos u + Y sin u)(r + v tan a)`, and a blend's `v` is 0 on its
  second supporting surface and 1 on its first when the spine's sense is positive, the other way
  when negative. Normals are the natural normal `du x dv` times the surface's sense; at a pole or
  apex, its limit. A trimmed curve's parameter is its basis curve's; `curve_direction` is the sense
  an edge on a curve runs with, through trimmed curves to their basis. B-curves and B-surfaces
  evaluate by de Boor's algorithm from homogeneous control points (weights multiplied in), the
  surface's vertex `(i, j)` at `i n_v + j`. An intersection evaluates at a chart point to that
  point, and between chart points to the point on both surfaces in the plane through the chord's
  point at that fraction, orthogonal to the chord, as the July 2022 reference defines it. A
  terminator limit lies beyond the chart's end: the domain reaches it, at the parameter the chart's
  rule gives with the terminator as the next point, and between the chart's end and the terminator
  the curve lies on one surface and two planes, as the reference defines it. A blend evaluates as a
  ball of radius `|range|` centred on its spine touching both supports; where the ball touches both
  at one point (a spine ending at a terminator), every `v` gives that point, `dv` is zero and the
  normal is the limit of the normals beside it. An offset extends its base linearly along the
  tangents at nonperiodic boundaries and uses the normal at the boundary. Foreign geometry, blend
  boundary surfaces and unknown types give `EvalError::Unsupported`.
- `curve_project` and `surface_project` give a nearest point. Analytic projections use closed forms.
  Other projections use Gauss-Newton steps from a hint, from samples or from control points. Offset
  projections can reach the linear extension beyond the reported domain.
- `check` measures, in metres, vertices against their edges' curves and their faces' surfaces, edge
  samples against the surfaces of the faces on each side, fin curves of tolerant edges against each
  other, and intersection chart points against both surfaces, each held to the entity's tolerance or
  else the file's precision. It counts open loops and edges whose fins their body type forbids, and
  integrates each face's area and each closed solid's volume over the face loops; a face whose loops
  do not run with the face on their left has negative area, and a solid whose normals point inwards
  negative volume.
