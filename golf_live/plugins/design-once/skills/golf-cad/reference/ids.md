# Entity ids

Each face, edge and vertex of a part has an id such as `Face(3v1)`: its kind, a number and a
version. The same script gives the same ids on every run, and an operation keeps the ids of the
entities it does not change, so an id found with `inspect` names the same entity in the next run of
the script, up to the operation that changes it.

- `inspect(part)` lists ids with each entity's kind and size; `inspect(part, ids=[...])` gives only
  those; `summary` counts by kind.
- `render(highlight=[ids])` draws faces and edges in orange; to show a vertex, highlight its edges.
  A part with highlighted faces is drawn see-through and the faces solid, seen from either side, so
  a face inside the part, such as a bore, shows from every view. `opaque=["housing"]` keeps the part
  named `housing` solid. An id is unique only within its part: where two drawn parts have it,
  `render` refuses it, so draw one of them with `parts`.
- In a script, `part.face(id)`, `part.edge(id)` and `part.vertex(id)` find them; a missing id raises
  `NotFoundError`.
- Validation findings name the entities they are about by id, with positions.

Prefer selecting by what an entity is (`parallel_to`, `of_kind`, `highest`) in scripts: such a
selection keeps working when sizes change. Use ids for the one face nothing else picks out.

A handle records its part and the version where you selected it. Pass the part to read geometry, as
in `face.area(part)`. A surviving face stays equal to its earlier handle and keeps its hash. A
replaced face raises `NotFoundError`. A handle from a fork or another instance raises
`WrongPartError`, even when the printed ids match. In JavaScript, key a map by `id()` within one
part. For several parts, keep a map for each part.

When a failed edit reports an id you did not supply, that id names its discarded result. Highlight
input ids in the original part. A result id can be absent there or name a different entity after a
later edit.
