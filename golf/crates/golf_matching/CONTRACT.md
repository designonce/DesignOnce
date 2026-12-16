# Assembly revision matching contract

## In-memory assemblies

- `compare_parts` compares a definition together with the owners its placements actually use. It
  applies assignments before retrieval. A placement assignment reserves only its occurrences. With
  automatic search off, unrelated uses remain unexamined.
- Shortlist in both directions and propose definition relationships before attempting expensive
  fits. Reuse owner fits across occurrences. Sparse coverage describes vertex and edge evidence. It
  cannot certify equal volumes. A search limit or missing import evidence can leave a relationship
  unresolved. Split and merge hypotheses need confirmation before material queries.
- Definitions with equal geometry are all paired with each other, so placements choose among them by
  pose. A definition is a tested absence only when a finished fit rejected each candidate, or a
  confirmed pair took it. A skipped fit, check or candidate leaves it unverified, with a reason.
- For before and after placement transforms `A` and `B`, local fit `L` maps after into before. The
  world frame `G` defaults to identity. A stationary pair satisfies `A = G B inverse(L)`. Maximise
  compatible placement count, then minimise total movement over equivalent fits. A supplied fit is
  fixed. A group override replaces `G` and preserves relative member poses.
- Deferred Python queries validate both occurrence trees, revisions, owner selections and poses
  against the saved comparison. A changed input needs a fresh comparison. Loading an unchanged save
  keeps the comparison usable. Occurrence references belong to their own input.

## Snapshot API

- `Snapshot` owns the assembly and its manifest. External references contain the bytes digest,
  reader/options compatibility identity, entity kind and deterministic ordinal. An occurrence places
  a body, sheet or wireframe, and is compared by that record's faces and edges alone, in its own
  frame. Names, internal keys and paths are evidence, not cross-revision identifiers. Changed inputs
  invalidate corrections. The core trusts the manifest; in-memory callers must change its identity
  when their inputs change.
- `AssemblyMatcher` caches geometry for two snapshots with fixed options. Pass the complete
  declarative `Corrections` set to each `report` call. Clearing it restores automatic results. Cache
  hits consume the same logical budgets as fresh comparisons.
- Ordinary definition assignment is one-to-one, ordered by score, supported weight and references. A
  competing claim tries its next candidate and retains its original preference for review. Explicit
  branching, splits and merges preserve distinct identities and occurrence ownership.
- An occurrence correction nominates geometric evidence without imposing definition-wide ancestry. A
  correction can establish identity while geometry or movement remains unavailable.
- Reports contain both `automatic` and `effective` outcomes, complete decision tables, bounded
  evidence/alternatives, review reasons, original paths, transforms and work/omission counts.
  Placement and movement use `Alignment::fitted_transform()`. Coverage describes the evidence used
  to rank the original candidates, before the winning transform's optional vertex fit. Missing
  evidence is distinct from completed zero correspondence. New/removal conclusions become
  provisional when relevant search or import evidence is incomplete.
