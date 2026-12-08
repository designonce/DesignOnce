# Local STEP revision comparison

```bash
buck2 run oss//golf/crates/golf_matching_step:golf-compare -- old.step new.step --output report.json
buck2 run oss//golf/crates/golf_matching_step:golf-compare -- old.step new.step --corrections corrections.json --output corrected.json
```

Without `--output`, JSON goes to stdout. Input files are read directly into assemblies; shared part
definitions, occurrences, names, placements, reader warnings and omitted geometry remain in the
snapshot/report. Output cannot overwrite an input or correction file.

The report contains snapshot manifests and reference tables, automatic/effective decisions, review
reasons, alternative candidates, component scores, directional coverage, local alignments, world
movement, group diagnostics and budget/omission counts. See
[`golf_matching`](../golf_matching/README.md) for their meaning and limits.

Use the complete declarative correction set on every rerun. This example picks references directly
from a report, avoiding manually transcribed snapshot digests:

```python
import json

report = json.load(open("report.json"))
corrections = {
    "version": 1,
    "old_snapshot": report["snapshots"][0]["id"],
    "new_snapshot": report["snapshots"][1]["id"],
    "corrections": [{
        "kind": "match_definition",
        "old": report["definitions"][0][0]["reference"],
        "new": report["definitions"][1][0]["reference"],
    }],
}
with open("corrections.json", "w") as output:
    json.dump(corrections, output, indent=2)
```

For `split`, `old` is one reference and `new` is a list. For `merge`, `old` is a list and `new` is
one reference. Both accept definition or occurrence references. An occurrence correction affects
that occurrence's identity; it does not request updating all copies. A forced identity still reports
missing geometry, exhausted search and unresolved placement.

`--help` lists finite work and report detail limits. `--position-tolerance` is in millimetres,
`--angle-tolerance` in radians. `--default-tolerance` overrides the reader's file tolerance policy
and changes snapshot compatibility. Keep tolerance and reader settings unchanged when rerunning
corrections. For small reference experiments, `--exhaustive-pair-limit N` adds all definition pairs
only when the input's pair product is at most `N`; ordinary work limits remain active.

No command modifies models or executes updates. The library's `import` function accepts STEP bytes
and `golf_step_io::ReadOptions`, returning a snapshot with SHA256 identity and name provenance.

`--pair-options options.json` replaces the complete per-pair search configuration. Copy
`report["configuration"]["pair"]` into that file and adjust its limits, for example
`max_verifications`, when investigating an unfinished alignment search. Snapshot identity is
unchanged by matching options, so the same corrections remain valid.
