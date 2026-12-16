# Compare revisions and check features

For supplied models, build and show both on the initial stage, and check the host's acknowledgement
when available, before `golf compare-assemblies`, `golf analyse`, `golf features` or a Boolean.
Choose only the checks that support the requested claim; for commands and geometry methods read
[golf-cad](../../golf-cad/SKILL.md) and its [API](../../golf-cad/reference/api.md). Report
incomplete evidence and unchecked regions or pairs. As part of the initial import, copy supplied
STEP files into the project, retaining names and provenance; use those project paths for both import
and comparison. Use the original STEP files (not flattened or re-exported parts) for assembly
identity and world movement.

## Pick the inputs

- For supplied revisions, keep separate import entries for the original assets. After the initial
  stage, check identity and coordinate frames before choosing the parts for a Boolean.
- For alternatives, bind sibling builder targets or parameter variants to one named analysis.
- For an accepted revision, capture the last publication with
  `golf snapshot bracket --as accepted-bracket`. Bind it as `before = "snapshot:accepted-bracket"`
  and bind the working target as `after`. Change the feature in the owning builder and rerun the
  analysis. A snapshot keeps the geometry and serialized state. Python consumers still resolve
  classes from the current environment. If a class rename breaks loading, use the matching source
  and runtime. With a compatible runtime, native inspection can still read the geometry.

To show a difference between models or revisions, add a named analysis with
`entry = "golf_live_worker.revisions:compare"`, ordered `inputs`, and
`params = { order = ["before", "after"], labels = ["Accepted", "Working"] }`. The ordered inputs can
contain more than two revisions; confirm their order with the user when unclear. `labels` is
optional: without it, each stop is named by its input name. Use plain names, with no letter or
number prefix. Run `golf analyse NAME` and show the renderer stage's slider; it shows actual catalog
source models at stops. No page JavaScript is required. Each pair in the report's `revision_slider`
has `skipped`: the regions golf could not draw as parts, which the slider leaves out but the totals
keep. Report a nonzero `skipped` with the pair's findings. If an artifact view fails, its prepared
still images show fixed revision stops, not the slider or changed regions. Run `golf page prepare`
again and republish after the analysis to add these images.

For an assembly, verify that `part` in `params` names the intended placed part in each revision: one
name for every revision, or a list with one name per revision in `order`. Use
`revision_report(..., select=...)` when one name is not enough, after independently establishing the
shared frame. Use separate overlays only to explain a specific finding, not instead of the slider.
For such an overlay, calculate the difference in the part's frame, apply the selected occurrence's
composed location to each region, and bind it to the report's assembly input. A missing catalog
source uses a standby original whose faces cannot be shared. See the
[runnable machine example](../../golf-cad/reference/saved-models.md) for a snapshot, named targets,
placement patterns and the full recipe.

## Choose how to find a feature

### Follow an edit with handles

Use the [plate and boss modifier](../../golf-cad/SKILL.md#example-modifier) from the CAD skill. The
modifier edits its loaded copy and returns its inherited features with the new boss handles. Keep
the original in its own target. Pass both targets to one analysis.

```python
# src/check_boss.py
"""Compares the plate's top face area before and after the boss."""

from plate import Plate
from boss import BossedPlate


def top_area(model: Plate) -> float:
    faces = model.features.top.resolve(model.part)
    return sum(face.area(model.part) for face in faces)


def analyse(before: Plate, after: BossedPlate):
    original = top_area(before)
    edited = top_area(after)
    return {"before_mm2": original, "after_mm2": edited, "covered_mm2": original - edited}
```

```toml
[tool.golf.analyses.boss-change]
entry = "check_boss:analyse"
inputs = { before = "plate", after = "small-boss" }
```

Run `golf analyse boss-change`. A split contributes every surviving piece. A removed face
contributes zero here. Report removal if the feature must exist. To follow a particular original
handle into a descendant, use `before.features.top.resolve(after.part)` with the handle saved by the
common builder. A fresh selection on a separate load can belong to a different history. Check the
inputs on `WrongPartError` and report a lost track on `UntrackedError`. Neither error triggers a new
alignment.

### Match independent STEP parts

When both revisions already name the feature you need, use the measurement recipe above. To find its
counterpart across independent histories, call
[`compare_entities`](../../golf-cad/reference/api.md#entity-correspondence) once in the analysis.
For several analyses, cache the comparison as a model. This saves another copy of each explicitly
returned part. The matches themselves carry no geometry.

Rebuilding a part from scratch can start an independent history, even with the same script. Matching
file names, entity numbers or positions in a list do not establish correspondence.

This example uses two single-part files. The original plate has one highest horizontal face in its
local frame. Check that assumption against the supplied design. For assemblies, first identify the
intended definitions and extract each into a separate target.

```python
# src/plates.py
"""Reads the original and revised plates from their STEP files."""

from dataclasses import dataclass

import golf_py as g
from golf_live_worker.cad_imports import read_step_asset


@dataclass
class PlateFeatures:
    top: g.Face


@dataclass
class Original:
    part: g.Part
    features: PlateFeatures


def read_plate(path, name):
    imported = read_step_asset(path)
    if not imported.is_complete():
        raise ValueError(imported.warnings())
    (part,) = imported.assembly.iter_unique_parts()
    part.set_name(name)
    return part


def original():
    part = read_plate("assets/before.step", "original")
    (top,) = part.faces().parallel_to(part, g.Axis.Z).highest(part, g.Axis.Z)
    return Original(part, PlateFeatures(top))


def revised():
    return read_plate("assets/after.step", "revised")
```

```python
# src/compare_plate.py
"""Matches the faces of the original plate to the revised one."""

from dataclasses import dataclass

import golf_py as g
from plates import Original


@dataclass
class PlateComparison:
    before: Original
    after: g.Part
    matches: g.EntityMatches


def build(before: Original, after: g.Part) -> PlateComparison:
    return PlateComparison(before, after, before.part.compare_entities(after))
```

```python
# src/matched_area.py
"""Reports how the original top face matched in the revised plate."""

from compare_plate import PlateComparison


def analyse(model: PlateComparison):
    matches = model.matches
    faces = matches.forward_faces(model.before.features.top)
    return {
        "ambiguous": matches.ambiguous(),
        "complete": matches.complete(),
        "issues": [issue.message() for issue in matches.issues()],
        "matched_faces": len(faces),
        "source_faces": len(matches.reverse_faces(faces)),
        "matched_area_mm2": sum(face.area(model.after) for face in faces),
    }
```

```toml
[tool.golf.models.plate-v1]
entry = "plates:original"

[tool.golf.models.plate-v2]
entry = "plates:revised"

[tool.golf.models.plate_comparison]
entry = "compare_plate:build"
inputs = { before = "plate-v1", after = "plate-v2" }

[tool.golf.analyses.matched-area]
entry = "matched_area:analyse"
inputs = { model = "plate_comparison" }
```

Run `golf analyse matched-area`. The sum includes the **whole** destination faces, including any
extension past the original footprint. Inspect ambiguous alignment before identifying a particular
hole or face. A reverse lookup can include several original faces after a merge. An uncertain lookup
raises `IncompleteMatchError`. A confirmed absence gives an empty selection.

## What changed

- For changed regions, check sections and hole axes in both revisions before naming a feature; added
  material beside a hole is not necessarily a boss. Compare measured dimensions and the earlier
  failure modes: fixed, still present or newly introduced. For a “what changed” question, classify
  the regions relevant to the request; for a full review, classify them all.
- For parts in an **independently established shared frame**, `diff(a, b)` shows material removed,
  added and common. Return the numeric volumes from `d.totals()` in the analysis summary. Call
  totals exact only when the method is exact; mesh-derived totals are estimates. Check the method,
  fallback, deviation and ignored regions; a mesh can miss changes thinner than roughly twice the
  deviation, and shallow regions can be ignored. A zero total is not proof of equal geometry.
  [Differences](../../golf-cad/reference/api.md#differences) lists the fields. The slider shows
  originals at its stops and estimated diff regions between stops for mesh comparisons; do not infer
  exact geometry or equality from an empty estimated region. The slider shows no totals or method:
  give the totals in your reply, and say when they are mesh estimates. Its Added, Removed and Shared
  badges let the user turn off the surfaces of each kind of region; the source models' edges still
  change between stops.
- `a.match_faces(b, tolerance)` compares faces **after** their frame is established; it does not
  align parts. It groups faces by surface and overlapping boxes. Use `compare_entities` for direct
  correspondence and the diff for material changes. Separate placement from shape: movement in an
  assembly is not evidence of a locally changed part.
- Measure a distance, angle or gap between placed parts with
  [`assembly.measure`](../../golf-cad/reference/api.md#measurements). Use the module-level `measure`
  when the inputs belong to different models or include world-space datums.

## Assembly identity and movement

After the initial stage, `golf compare-assemblies OLD NEW` takes two STEP files, not saved golf
version numbers, and compares their definitions and occurrences without changing the current
candidate. A definition is a part; an occurrence places it. Keep the original files and provenance.
Names, boxes and IDs alone cannot identify repeated parts. The CLI report uses lowercase hex strings
for snapshot `sha256`; the raw Python API `golf_py.compare_assemblies_json` returns a JSON string
with byte-array hashes. The installed CLI converts report-derived hashes back for `--corrections`.

- Inspect `automatic`, `effective`, `alternatives`, `work`, omissions and warnings. A score is not a
  probability, and coverage is not Boolean equality. `truncated_search` means work limits ended the
  search: raise the relevant limit and rerun before declaring the geometry changed or unchanged.
  `symmetric_placement` allows more than one rotation: check neighbouring parts and locally aligned
  geometry. If an occurrence moved or rotated with `geometry: modified`, read `effective.review` and
  the definition's geometry evidence before describing it as a shape change.

- Correct only against the **current** report. Supply version 1, both snapshot IDs and the complete
  correction set on every request. For a report parsed as `report`, this marks one definition new:

  ```python
  corrections = {
      "version": 1,
      "old_snapshot": report["snapshots"][0]["id"],
      "new_snapshot": report["snapshots"][1]["id"],
      "corrections": [{"kind": "mark_new", "new": report["definitions"][1][0]["reference"]}],
  }
  empty_set = {**corrections, "corrections": []}
  # Write either object to a JSON file for --corrections.
  ```

  Omit corrections or send `empty_set` to clear them; corrections do not persist between calls.
  Rerun and compare `automatic` with `effective`: forced identity does not prove matching geometry.
  Changed STEP bytes or reader tolerance need fresh references and snapshot IDs.

- Pair options must be a **complete** object: start `pair-options.json` from
  `report["configuration"]["pair"]`, change a relevant limit such as `max_verifications`, then pass
  `--pair-options pair-options.json`. Other limits include `--max-candidates N`. Keep reader
  tolerance unchanged when reusing correction references. Assembly angle tolerances and the pair
  options' angle slacks are in radians (modelling rotation angles are degrees); position tolerances
  and the pair options' length slacks are in mm. `--timeout-compare` covers the whole comparison
  including imports and reporting. Timeouts, memory-limit failures and omitted detail are not
  no-change results.

## Fit and features

- Check overlaps on the requested interface or near a change in the new revision; on a full review
  compare affected pairs in both revisions, including carried parts. A new clash differs from an old
  one; the old one may be intentional or unresolved. `contacts` distinguishes exact, estimated and
  unclear overlap; an intersection failure does not certify clearance. Label an estimated volume and
  its uncertainty. A bolt in a matching tapped hole is a thread fit (`clash.thread_fits()`, and
  `thread_fits` in a shown clash's reply), not a clash. See [golf-cad](../../golf-cad/SKILL.md) for
  contacts, `a.overlap(b)`, measurement and rendering.
- For walls, holes, threads or pockets, use saved findings for each matching, unchanged definition.
  Run `part.features()` for new measurements after an edit. Match hole axes and wall measurement
  points and check correspondence visually. Report fixed, new and unchanged features and any skipped
  diagnostics. Require complete coverage before reporting absence. Limited nearest-point searches
  can overstate the thinnest wall found. Threads are modelled or cosmetic (`Thread.kind()`). See
  [Features](../../golf-cad/reference/api.md#features) for methods and measurement points.
- After a requested proposal changes geometry, rerun only the relevant comparisons, measurements,
  interference and feature checks. State what remains untested; neither a valid solid nor a clean
  assembly match certifies fit or safety.
