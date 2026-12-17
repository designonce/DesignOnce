---
name: golf-review
description: Reviews an initialized golf model or two revisions for fit, clash, clearance, sections and change evidence. Load after golf when the user asks whether parts fit, clash, changed or are ready to release; not for 2D drawings, PCB layout, game meshes, generic 3D art, code or document review.
---

# Reviewing with golf

Keep stable IDs with their placement when reporting a finding. Use the
[selection context](../golf-cad/reference/ids.md#pick-one-placement) of the saved result. For a
missing entity, report the diagnostic and leave its slot empty.

For supplied models, finish [golf](../golf/SKILL.md)'s first-frame steps before any comparison,
analysis or feature check. If golf is not installed or the project is not initialized, start there.

Use [golf-cad](../golf-cad/SKILL.md) to collect measurements. Read
[engineering judgement](reference/engineering.md) for the evidence to collect and
[comparison guidance](reference/compare.md) for revision comparisons.

For a project from `golf init model.step`, save this function in `summary.py`. Register it as a
named analysis with the generated import bound to `model`.

```python
"""Lists each part with its volume and whether it is valid."""

def analyse(model):
    return {"parts": [
        {"name": part.name(), "volume_mm3": part.volume(), "valid": part.is_valid()}
        for part in model.assembly.iter_unique_parts()
    ]}
```

For an existing builder that returns a bare assembly, bind it to `assembly`.

```python
def analyse(assembly):
    return {"parts": [
        {"name": part.name(), "volume_mm3": part.volume(), "valid": part.is_valid()}
        for part in assembly.iter_unique_parts()
    ]}
```

The generated STEP target saves an empty report by default. Name exact definitions in `whitelist`
and rebuild before reading `model.report.for_part(part)`; check coverage and currentness before
reporting absence or tracking handles after an edit. `golf features` searches on demand and does not
update the saved report. See [feature measurements](../golf-cad/reference/api.md#features).

For a modifier and its input, follow the saved feature handles with `resolve(part)`. Skip geometric
matching. To find corresponding entities in independent STEP parts, use `compare_entities`. See
[how to choose and run each comparison](reference/compare.md#choose-how-to-find-a-feature).

After showing both assemblies, follow
[assembly comparison](reference/compare.md#assembly-identity-and-movement) for `compare_parts` and
`matches.report`, or [file-only comparison](reference/compare.md#file-only-comparison) for CLI
limits. Raise only the limit named by `truncated_by`; stop on timeout or memory failure and report
the search as incomplete. For a specific face or edge, follow
[the edit result or source occurrence](reference/compare.md#select-and-show-a-change). For aligned
part revisions use `golf_live_worker.revisions:compare` and its slider. Order changed regions by
size; read import warnings and report incomplete evidence. Then scale to the request:

| Request                                     | Next checks                                                                                                                                               |
| ------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------- |
| “Look at this”                              | Stop at the summary pass; note obvious concerns as questions, not verified failures.                                                                      |
| “What changed?” or a targeted fit question  | Classify relevant changed regions; check overlaps only for new-revision pairs near a change or the requested interface. State what was not checked.       |
| “Ready to release?” or explicit full review | Examine all changed regions, affected unchanged and carried parts, and overlaps in both revisions; check assumptions for each hole pattern and interface. |

For a full review, use a separate reviewer when the session supports one; otherwise verify findings
against their sources yourself and state that independent review was unavailable. For a narrower
check, use a separate reviewer only when requested. Quote the supporting golf command result for
every number or pass/fail claim; label estimates, assumptions and untested pairs. Show each finding
in the viewer, framed on its faces or section, not as an image. On a failed artifact view, describe
prepared revision-stop still images as fixed views, not evidence of an interactive diff.
Changed-region stills are not yet supported. Do not create persistent tests unless the user wants
the check kept.

For a requested interactive review, use [golf-pages](../golf-pages/SKILL.md) for publishing. Ask
questions in chat, with the subject on the stage
([ask with a script](../golf-cad/reference/live-commands.md#3-ask-with-a-script)). A review in chat
does not need a composed page; offline sweep notes are not a prerequisite for a live review.
