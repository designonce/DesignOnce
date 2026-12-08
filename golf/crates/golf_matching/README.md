# Assembly revision matching

`golf_matching` compares immutable `golf_core::part::Assembly` snapshots. It preserves definitions,
occurrences, names and placements, proposes predecessors and reports uncertainty. File import and
the local `golf-compare` command live in `golf_matching_step`.

## Retrieval and reuse

Candidate retrieval indexes transform-independent curve descriptions with permissive tolerance
ranges. Inverse feature frequency ranks geometry groups before expensive comparisons. Reliable exact
and normalized names provide additional routes, including renamed/edited parts whose curves have
changed. Corrections nominate pairs ahead of automatic retrieval.

Confirmed structural candidates precede broad name routes. A name shared by many different geometry
groups uses a bounded feature/pose shortlist; it never requests their full Cartesian matrix.
`retrieval.name_group_counts` reports eligible and omitted group visits across the exact/stem
routes. Unique reliable names still nominate a pair directly.

Shared `Arc<Part>` inputs and independently confirmed exact structural copies reuse geometry and
entity-key mappings. Nomination hashes alone never prove equality. Reuse keeps every logical part
definition and placement separate. Independent unsupported representations or different record
orders can remain separate groups.

Large verified groups use indexed world poses to nominate a bounded set of members.
`deferred_candidates` records eligible and retained members compactly. Geometry group and member
shortlists are deliberately finite; truncation remains a review reason, even when a best guess is
available. No whole-part size gate excludes fragments. Explicit nominations bypass shortlists and
viability gates, while all work limits still apply.

`GeometryOptions` bounds postings, retained candidates, exact reuse checks, part comparisons, full
classifications, context, occurrences and group evidence. `ReportOptions` bounds alternatives,
candidate details, group diagnostics and nested parent-entity details. Limits are reproducible
counts, not wall-clock deadlines; they do not bound STEP parsing or the duration of an individual
geometry query. Defaults are provisional operational limits rather than calibrated confidence
thresholds.

For small validation fixtures, a positive `exhaustive_pair_limit` adds every definition pair without
feature gates, rejecting inputs whose pair product exceeds that limit. Other work limits still
apply. Zero disables this reference mode.

## Scores and transforms

Scores have six contributions: reliable name `.15`, world placement `.15`, enclosing names `.05`,
ancestor transforms `.05`, parent face coverage `.25` and parent whole-edge coverage `.25`. The
maximum is `.90`. Missing blocks do not renormalize the others. A score is not a probability.
Generated names supply no name evidence; an explicit file name such as `body` does.

Placement and ancestor signals come from one occurrence pair and one geometrically tied alignment.
Indexed context search reports untested pairs unless a score bound and reference order prove the
selected result optimal. The local alignment `T` maps old part coordinates into new part
coordinates. For world placements `P_old` and `P_new`, movement is `D = P_new * T * inverse(P_old)`.
Local-origin changes can leave `D` identity. Transform translations use millimetres; rotations are
quaternions in `[x, y, z, w]` order.

Symmetric geometry can admit several histories. Retained alternatives and a budgeted known-frame
check can establish compatibility with unmoved geometry without establishing the actual historical
rotation. Unverified movement stays unresolved.

## Splits and merges

`groups` contains proposed branching relationships and declared split/merge diagnostics at their
original definition or occurrence scope. Evidence retains parent vertex, whole-edge and face sets,
partial-edge parameter intervals, face groups, directional coverage and a separate transform per
fragment. Entity ordinals in these details refer to the parent's original records.

Union and overlap counts, and covered/multiply covered edge parameter fractions, help distinguish
complementary fragments from overlapping copies or variants. Parameter fractions are not physical
length or volume. Shared surfaces, even broad planes, do not prove a physical partition.
`fragment_candidates` requests identity review; it never silently authorizes a split. A declared
split with full-parent overlap retains `group_geometry_conflict`. Automatic merge discovery is
limited to explicitly supplied merge groups.

`golf_ops::Mapping` uses practical geometric classification, including samples. Exact structural
reuse is stronger evidence than approximate coverage. Partial intervals, face grouping and apparent
changes can be ambiguous on coincident or complex geometry. Inspect the report's reasons and
coverage before interpreting an edit; the report does not certify Boolean or volume equivalence.

## Correction workflow

1. Run the local command and inspect `effective.review`, the affected decision rows and
   alternatives.
2. Use references from the report tables. Set both snapshot IDs and `version: 1` on the correction
   document, then supply the complete correction set on the next run.
3. Use `match_definition`, `reject_pair`, `mark_new`, `mark_removed`, `split`, `merge` or
   `match_occurrence`. Split/merge members must share one scope and contain distinct plural members.
   A merge group authorizes multiple claims only at its declared scope.
4. Re-run and inspect geometry and movement failures that remain. `automatic` preserves the original
   proposals; `effective` applies the clarification.

Multiple `match_definition` corrections may share one predecessor, retaining unspecified
copy/variant intent. Several predecessors for one new definition require `merge`. Occurrence
ownership conflicts require an explicit appropriate group. Stale, mixed-scope and conflicting
corrections fail before classification. Clearing a file's correction list removes all previous
choices for that run.

Full entity coverage with unresolved face regrouping reports `geometry: "ambiguous"` and
`geometry_ambiguous` review reasons. Correspondence and placement evidence remain available; an edit
is not asserted from regrouping alone. Automatic occurrences inherit definition review reasons.
Explicit identity corrections resolve identity uncertainty while retaining geometry and movement
failures on the affected parts.
