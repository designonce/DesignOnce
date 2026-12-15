# Assembly revision matching contract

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
