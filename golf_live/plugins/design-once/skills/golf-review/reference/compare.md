# Compare revisions and check features

For supplied models, build and show both on the initial stage, and check the host's acknowledgement
when available, before `golf compare-assemblies`, `golf analyse`, `golf features` or a Boolean.
Choose only the checks that support the requested claim. Before writing or running a comparison
script, read [golf-cad](../../golf-cad/SKILL.md) and the relevant
[API](../../golf-cad/reference/api.md) sections (assembly comparison, placement, differences,
selection ownership). In particular check `pair.movement`, `totals()`, handle resolution after a
fork and Boolean `Part.union`. Report incomplete evidence and unchecked regions or pairs. As part of
the initial import, copy supplied STEP files into the project, retaining names and provenance; use
those project paths for both import and comparison. Use the original STEP files (not flattened or
re-exported parts) for assembly identity and world movement.

## Temporary edits in an analysis

`golf analyse` reads saved parts, assemblies and placements as read-only. For a temporary edit use
`trial = part.fork()` and resolve saved handles on `trial`. An assembly fork copies its placements
and shares their targets. Fork each target along the path you change.

```python
trial = frame.fork()
module = trial.placements[i]
module.target = module.target.fork()
plate = module.target.placements[j]
plate.target = plate.target.fork()
```

## Pick the inputs

- Keep the supplied STEP assets and their separate raw import targets. Use those models for the
  comparison. Do not build or upload aligned or repositioned copies for display: the assembly
  comparison slider moves matched parts on the existing models. After the initial stage, check
  identity and coordinate frames before choosing parts for a Boolean.
- For alternatives, bind sibling builder targets or parameter variants to one named analysis.
- For an accepted revision, capture the last publication with
  `golf snapshot bracket --as accepted-bracket`. Bind it as `before = "snapshot:accepted-bracket"`
  and bind the working target as `after`. Change the feature in the owning builder and rerun the
  analysis. A snapshot keeps the geometry and serialized state. Python consumers still resolve
  classes from the current environment. If a class rename breaks loading, use the matching source
  and runtime. With a compatible runtime, native inspection can still read the geometry.

## Check the page report

Run the comparison analysis last, after all other builds and analyses. Check `golf context` for
empty `stale_inputs` and `status: complete` on its report before `golf page prepare` and before
acting on a `page` reply. If prepare's `warnings` or `page.warnings` name the report, rerun the
report's `command`, act on the `page` reply it returns, and prepare again if prepare warned. An
out-of-date report shows a notice instead of the slider.

On artifacts and Sites, an assembly comparison report drives the revision slider even across joint
poses. At every slider position, it moves each matched after part with a reliable local fit onto its
before counterpart. Added after parts follow the nearest matched part, using that part's transform,
so they stay near the parts they attach to. At **After**, parts stay aligned. Turn Compare off to
see the after assembly in its own pose. Do not build or upload repositioned copies of the models:
they remain in the catalog as duplicates when comparison is off.

For whole assemblies use [assembly comparison](#assembly-identity-and-movement). For a series of
aligned part revisions, add a named analysis with `entry = "golf_live_worker.revisions:compare"`,
ordered `inputs`, and `params = { order = ["before", "after"], labels = ["Accepted", "Working"] }`.
The ordered inputs can contain more than two revisions; confirm their order with the user when
unclear. `labels` is optional: without it, each stop is named by its input name. Use plain names,
with no letter or number prefix. Run `golf analyse NAME` and show the renderer stage's slider; it
shows actual catalog source models at stops. No page JavaScript is required. Each pair in the
report's `revision_slider` has `skipped`: the regions golf could not draw as parts, which the slider
leaves out but the totals keep. Report a nonzero `skipped` with the pair's findings. If the renderer
fails, show prepared revision-stop images in chat as fixed images, not the slider or changed
regions. Run `golf page prepare` again after analysis to get the local image paths; do not publish
them.

For a slider about a single component, verify that `part` in `params` names the intended placed part
in each revision: one name for every revision, or a list with one name per revision in `order`. Use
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

## Select and show a change

Choose the result that answers the question.

| Question                                         | Use                                                                                                         |
| ------------------------------------------------ | ----------------------------------------------------------------------------------------------------------- |
| Where did the original feature go after an edit? | Resolve its saved handles on the edited part. Check `edit.changes().continuations()` for splits and merges. |
| What formed this cut or join?                    | Capture `tool_faces()` and `intersection_edges()` from the Boolean edit.                                    |
| Which face corresponds across independent parts? | Use `matches.forward_faces(old_faces)` or `reverse_faces`. Keep all pieces.                                 |
| How much material changed?                       | Use `before.diff(aligned_after)` for parts, or `pair.diff(a, b)` for selected assembly members.             |
| Where is that change in the machine?             | Return `matches.report(a, b, details=[pair])` from the analysis.                                            |

### Highlight a cut

For a review variant, fork the target once and return the coloured part from its builder. The tool
and target must use the same coordinates. The same pattern works with `fuse` and `intersect`.

```python
# src/cut_view.py
from dataclasses import dataclass
import golf_py as g


@dataclass
class CutFeatures:
    walls: g.FaceList
    rim: g.EdgeList
    changes: g.Changes


@dataclass
class CutView:
    part: g.Part
    features: CutFeatures


def build(before: g.Part, tool: g.Part) -> CutView:
    part = before.fork()
    edit = part.cut(tool)
    walls = edit.tool_faces()
    rim = edit.intersection_edges()
    for face in walls:
        part.set_face_colour(face, (1.0, 0.45, 0.1))
    return CutView(part, CutFeatures(walls, rim, edit.changes()))
```

Show `part` on the stage. Measure a rim edge with `edge.length(part)`. Keep the tool-derived faces
separate from other modified faces. A cut can trim a face without creating a new wall. Check
`view.features.changes.unresolved()` before claiming complete tracking. Cosmetic threads can change
without changing solid volume. Inspect `edit.threads_made()` and `edit.changes().dropped_threads()`
when the question involves threads.

### Align independent parts for a Boolean

Check the fit against the intended datum, especially for symmetric parts. When the coordinates
already agree, use the parts directly. Otherwise, after confirming the fit, transform a copy once.

```python
aligned = after.fork()
aligned.move_by(matches.transform())  # after into before
delta = before.diff(aligned)
removed_mm3 = delta.totals().removed()
```

Use `delta.removed()` for the solids. For a mesh region call `region.part_with_sources()` once. Keep
its `part()` together with its `sources()`. Source rows refer to `before` and `aligned`. For an
exact region use `region.part()` for display. To relate an original face to the new definition,
query the entity matches on the original inputs.

### Trace an assembly region

For a stage view alone, request the placement in `matches.report` directly. A separate `pair.diff`
would repeat the Boolean. For numerical analysis or custom highlighting, the same fit is available
through the placement. Here `a` and `b` are the two saved assemblies.

```python
# src/region_faces.py
def region_faces(pair, a, b):
    delta = pair.diff(a, b)
    for region in delta.regions:
        if region.error:
            raise ValueError(region.error)
        for item in region.faces:
            area = item.face.area(delta.part)
            for source in item.sources:
                assembly = a if source.side == "before" else b
                use = assembly.resolve_occurrence(source.occurrence_ref)
                yield region.role, area, source, source.face.area(use.part)
```

The two areas describe the generated face and the whole source face. Several sources can contribute
to one face. Never sum the generated area once per source. Check `unattributed` and
`unattributed_reasons` on each region for missing evidence. To find corresponding entities without a
Boolean, iterate `for old_ref, new_ref, mapping in pair.compare_entities(a, b)` and query the
mapping with handles from the selected definitions.

## What changed

- For changed regions, check sections and hole axes in both revisions before naming a feature; added
  material beside a hole is not necessarily a boss. Compare measured dimensions and the earlier
  failure modes: fixed, still present or newly introduced. For a “what changed” question, classify
  the regions relevant to the request; for a full review, classify them all.
- For parts in an **independently established shared frame**, `diff(a, b)` shows material removed,
  added and common. Return the numeric volumes from `d.totals()` in the analysis summary. Call
  totals exact only when the method is exact; mesh-derived totals are estimates. Check the method,
  fallback, actual chord, deviation and ignored regions. A requested mesh chord is a maximum: golf
  may halve it twice to resolve approximation crossings. The returned chord and deviation describe
  the successful attempt; fallback remains the original exact failure. A mesh can miss changes
  thinner than roughly twice the deviation, and shallow regions can be ignored. A zero total is not
  proof of equal geometry. [Differences](../../golf-cad/reference/api.md#differences) lists the
  fields. The slider shows originals at its stops and estimated diff regions between stops for mesh
  comparisons; do not infer exact geometry or equality from an empty estimated region. The slider
  shows no totals or method: give the totals in your reply, and say when they are mesh estimates.
  Its Added, Removed and Shared badges let the user turn off the surfaces of each kind of region;
  the source models' edges still change between stops.
- `a.match_faces(b, tolerance)` compares faces **after** their frame is established; it does not
  align parts. It groups faces by surface and overlapping boxes. Use `compare_entities` for direct
  correspondence and the diff for material changes. Separate placement from shape: movement in an
  assembly is not evidence of a locally changed part.
- Measure a distance, angle or gap between placed parts with
  [`assembly.measure`](../../golf-cad/reference/api.md#measurements). Use the module-level `measure`
  when the inputs belong to different models or include world-space datums.

## Assembly identity and movement

Use the assemblies saved by each builder. Keep repeated parts shared. For a STEP builder, keep
`imported.evidence()` beside `imported.assembly` in the returned dataclass, as in
[the scaffold](../../golf-cad/reference/workflow.md). For older builders, add this field and rebuild
to retain warnings. A warning can mean a missing placement even if no faces were skipped.

```toml
[tool.golf.analyses.arm-change]
entry = "arm_change:analyse"
inputs = { before = "old-arm", after = "new-arm" }

[tool.golf.analyses.arm-change-detail]
entry = "arm_change:analyse"
inputs = { before = "old-arm", after = "new-arm" }
params = { selected_part = "PART_NAME_FROM_OVERVIEW" }
```

```python
# src/arm_change.py
def analyse(before, after, selected_part=None):
    a, b = before.assembly, after.assembly
    matches = a.compare_parts(
        b, before_import=before.evidence, after_import=after.evidence
    )
    details = "changed"
    if selected_part is not None:
        details = [
            pair
            for pair in matches.placements()
            if pair.before and pair.after and pair.local is not None
            and a.resolve_occurrence(pair.before[0]).part.name() == selected_part
        ]
        if not details:
            raise ValueError(f"No matched placement of before part {selected_part!r}")
    return matches.report(a, b, details=details)
```

1. Run `golf analyse arm-change`. Inspect the overview and import warnings. Read `matches.complete`,
   `matches.issues`, unmatched entries and `matches.work` before treating an addition or removal as
   a finding. The local comparison panel counts every issue in a list that starts closed. The recipe
   prepares details for every matched part whose shape changed; use `selected_part` for a focused
   detail. Read `matches.parts()` for definitions and `matches.placements()` for uses. One motor
   used six times can move six different ways. A moved part can also change shape. A search limit or
   incomplete import leaves open questions. The file-only CLI's `truncated_by` and limit flags do
   not apply to `compare_parts`.
2. Check the frame. Both assemblies start in the same world coordinates. If the origin changed,
   choose the physical datum the user regards as fixed (for a robot, usually the base). An unchanged
   shape can move. Check geometry and surrounding parts, not names or raw occurrence origins. The
   anchor fit composes both placements, so different local definition frames can represent a fixed
   datum. If more than one datum can be fixed, ask the user. Use `anchor=(old_ref, new_ref)` for the
   established fixed pair. Check that `matches.frame.source` is `"anchor"`. The anchor pair's
   movement is zero by construction, so this confirms only that the anchor was used, not that the
   datum stayed fixed. Otherwise supply an independently established `frame=` mapping after into
   before. The frame places unmatched parts and sets the overall view on artifacts and Sites; local
   fits place matched parts separately. Use a known local fit for a symmetric anchor. Joint motion
   still counts as movement. If every matched placement moved, check for different poses before
   choosing a frame or anchor: a different pose needs neither.
3. Inspect likely groups with `matches.hypotheses()`. Complementary face coverage supports a split.
   Spatial overlap alone can also indicate a remodel. Confirm the exact members before computing a
   grouped difference. Supply known decisions **before** the search on every rerun.

```python
import golf_py as g

claims = g.PartAssignments()
claims.split_placement(housing_ref, [left_ref, right_ref])
claims.match_parts(old_motor, new_motor, local=g.Location.IDENTITY)
matches = a.compare_parts(b, claims, before_import=before.evidence, after_import=after.evidence)
```

Use references from the loaded assemblies. Specify identity only when the definition frames already
agree. For just the declared relationships pass `automatic=False`. With automatic matching on,
assigning one placement leaves its other instances available. See
[the API](../../golf-cad/reference/api.md#assembly-comparison).

4. For one part's detail, put its before name from the overview in
   `[tool.golf.analyses.arm-change-detail]`'s `params`, and run `golf analyse arm-change-detail`.
   The analysis computes details for each matched placement of that part, and fails if there is
   none. Named analyses read parameters from `pyproject.toml`, not `--param`. Show the stage in both
   contexts. On golf-live's local page, **Overview** outlines potential groups in purple. Select one
   to inspect its members. Switch between the two assembly names (or **Before** and **After**) to
   compare positions. **Details** shows removed, common and added material for the placements you
   requested. Hiding a source also hides its difference. Choose **Off** to return control to the
   revision slider.

   On an artifact or Site, the slider uses the models already on the page, not copied models. Its
   stops show the before and after assemblies. At every slider position, it moves each matched after
   part onto its before counterpart when the report has a reliable `after_to_before` fit. Prepared
   details show material regions. A placement with no counterpart or no reliable fit stays in the
   assembly frame and appears as a whole part removed or added; this includes uncertain
   orientations, under-constrained fits, missing local fits and split/merge groups without a group
   transform. At **After**, matched after parts stay aligned. Turn Compare off to see them in their
   own poses. Aligning each matched part hides changes in where it sits relative to its neighbours
   (for example, a mounting plate shifted on a base). Tell the user when placements have
   `status: moved` but unchanged shape. The transforms apply only while the comparison is shown. Do
   not measure between moved parts mid-slide: that distance may exist in neither assembly. Use the
   badges to show or hide regions and the Compare toggle to return to the model tree. Report
   findings in chat; the page does not list analysis reports.

   `assembly_comparison` schema 2 includes each placement's `after_to_before` transform (null
   without a reliable fit). Schema 1 reports are refused; rerun `golf analyse arm-change`. The
   default `method="auto"` tries an exact partition, then mesh on failure. Pass `method="exact"` to
   require exact results or `method="mesh", chord=0.02` to request a mesh directly with a 0.02 mm
   maximum chord. Report the returned chord, actual deviation and any skipped or failed regions. A
   missing detail does not imply zero change. A clean split can have zero volume change. If either
   model changes, rerun the analysis before interpreting the display.

### File-only comparison

For the standalone file report, `golf compare-assemblies OLD NEW` takes two STEP files, not saved
golf version numbers, and compares their definitions and occurrences without changing the current
candidate. A definition is a part; an occurrence places it. Keep the original files and provenance.
Names, boxes and IDs alone cannot identify repeated parts. The CLI report uses lowercase hex strings
for snapshot `sha256`; the raw Python API `golf_py.compare_assemblies_json` returns a JSON string
with byte-array hashes. The installed CLI converts report-derived hashes back for `--corrections`.

- Inspect `automatic`, `effective`, `alternatives`, `work`, omissions and warnings. A score is not a
  probability, and coverage is not Boolean equality. `truncated_search` means work limits ended the
  search: read `truncated_by` on each effective definition and candidate. Raise only the named
  configuration key using the indicated CLI flag, then rerun before declaring the geometry changed
  or unchanged. Stop on timeout or memory failure and report the search as incomplete. For
  `configuration.pair.*`, save a complete `configuration.pair` JSON object inside the project and
  pass it as `--pair-options`. `context_limited` means its check budget was actually reached.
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
  including imports and reporting. Omitted detail is not a no-change result.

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
