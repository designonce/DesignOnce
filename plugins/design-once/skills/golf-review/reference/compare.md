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
  align parts. Use face matches for correspondence and the diff for material changes. Separate
  placement from shape: movement in an assembly is not evidence of a locally changed part.
- To measure a distance, angle or gap between placed parts without moving them, use
  [`Inspection`](../../golf-cad/reference/api.md#measuring-with-inspection), not a diff.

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
  its uncertainty. See [golf-cad](../../golf-cad/SKILL.md) for contacts, `a.overlap(b)`, inspection
  and rendering.
- For walls, holes, threads or pockets, use saved findings for each matching, unchanged definition.
  Run `part.features()` for new measurements after an edit. Match hole axes and wall measurement
  points and check correspondence visually. Report fixed, new and unchanged features and any skipped
  diagnostics. Require complete coverage before reporting absence. Limited nearest-point searches
  can overstate the thinnest wall found. Threads describe modelled geometry. See
  [Features](../../golf-cad/reference/api.md#features) for methods and measurement points.
- After a requested proposal changes geometry, rerun only the relevant comparisons, measurements,
  interference and feature checks. State what remains untested; neither a valid solid nor a clean
  assembly match certifies fit or safety.
