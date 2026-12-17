# Keeping a selection across edits

Keep the handle in a features dataclass alongside the part. A handle stores tracking identity only.
Supply the definition to read geometry, for example `face.area(part)`. Keep measurements separately
if you need the values from before an edit.

```python
original = list(features.mounting_faces)
current = part.resolve(original)
areas = [face.area(part) for face in current]
```

- Python equality and set membership compare the handle's identity in its history. In JavaScript use
  `a.equals(b)`. To compare current faces, resolve both on the same definition. Two handles may now
  lead to the same face. Two deleted faces have no current face to compare.
- `part.resolve(handles)` and `selection.resolve(part)` expand splits, keep the first occurrence of
  each merged result and omit deletions. Keep the originals and resolve each separately if grouping
  matters. An unrelated definition raises `WrongPartError`. Missing provenance raises
  `UntrackedError`. Resolve explicitly on forks and independently loaded copies.
- Use `stable_id()` and `stable_ids()` for labels scoped to a history. A placement has its own
  occurrence reference. Two instances can share all of their definition's face handles.
- Pass faces and edges to `run.show(part, highlight=[face])`. To mark a vertex, highlight its edges.

For an ID from `golf pick` or `golf inspect`, use `part.face_by_id(selection["id"])`,
`part.edge_by_id` or `part.vertex_by_id`. For a placed entity pass the whole selection to
`assembly.resolve_selection(selection)` to get the placement and the handle.

## Pick one placement

Use a whole `selection` from a pick or targeted inspection. For a bulk result from a saved model,
combine a stable ID with the `selection_context` on that placement. For example, given a
`golf features` result for a plate with a hole, select its first bore face.

```python
import json
import subprocess

def inspect_bore(result):
    face_id = result["holes"][0]["faces"][0]
    selection = {**result["selection_context"], "id": face_id}
    ref = json.dumps(selection)
    subprocess.run(["golf", "inspect", result["part"], "--model", selection["model"],
                    "--id", ref], check=True)
    return selection
```

For contacts, pair each face with the same position in `selection_contexts`. Never borrow a
neighbour's context. The fingerprint, definition and both occurrence paths travel with the ID. Rerun
the query after rebuilding. A Cinema page display ID belongs only to that loaded scene.

## Debugging one revision

`part.revision_id()` names an exact version. Record keys are volatile. A mirror can change a key
while the face keeps its tracking identity. Two parts can have the same key for unrelated faces.

```python
key = face.debug_record_key()
print(part.revision_id(), key.text())
assert part.debug_face_by_record_key(key) == face  # same revision as selection
```

Only `golf inspect plate --model plate --debug-record-key 'Face(3v1)'` accepts a raw key. Use the
exact part and revision that produced it. Check the returned selection before reuse. Use
`VolatileRecordKey.parse(text)` only when the source of an exact record is known, such as
`debug_record` in an inspection of this revision. Never hard-code the text to recover a feature in
another build. `GolfError.entities`, `debug_record_keys` and `operand_indices` line up. A missing
handle means the diagnostic cannot safely identify a tracked input. A discarded candidate may have
reused the same numbers. Read the message and leave that entry unresolved.

A report keeps the history in which its handles were issued. After an editable load, a fresh handle
can print a different history for the same face. Resolve both on the intended part and compare the
resulting handles.
