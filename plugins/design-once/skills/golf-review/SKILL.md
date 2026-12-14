---
name: golf-review
description: Reviews an initialized golf model or two revisions for fit, clash, clearance, sections and change evidence. Load after golf when the user asks whether parts fit, clash, changed or are ready to release; not for 2D drawings, PCB layout, game meshes, generic 3D art, code or document review.
---

# Reviewing with golf

If golf is not installed or the project is not initialized, follow [golf](../golf/SKILL.md)'s first
steps first.

Use [golf-cad](../golf-cad/SKILL.md) to collect measurements. Read
[engineering judgement](reference/engineering.md) for the evidence to collect and
[comparison guidance](reference/compare.md) for revision comparisons.

For a STEP assembly, save the following function in `summary.py`. Register it as a named analysis
with the imported model bound to `model`. The generated STEP builder returns an assembly.

```python
"""Lists each part with its volume and whether it is valid."""

def analyse(model):
    return {"parts": [
        {"name": part.name(), "volume_mm3": part.volume(), "valid": part.is_valid()}
        for part in model.iter_unique_parts()
    ]}
```

For two **STEP assembly files**, first establish identity and placement with
`golf compare-assemblies OLD NEW` using project-local copies of the originals; report movement
separately. For saved golf versions, establish identity and shared coordinates from their saved
scripts/parts instead; `compare-assemblies` does not accept version numbers. Only after a shared
frame is established, publish a revision report using the built-in entry
`golf_live_worker.revisions:compare` and show the diff on the renderer stage's slider. Order changed
regions by size. Read import warnings and report incomplete evidence. Then scale to the request:

| Request                                     | Next checks                                                                                                                                               |
| ------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------- |
| “Look at this”                              | Stop at the summary pass; note obvious concerns as questions, not verified failures.                                                                      |
| “What changed?” or a targeted fit question  | Classify relevant changed regions; check overlaps only for new-revision pairs near a change or the requested interface. State what was not checked.       |
| “Ready to release?” or explicit full review | Examine all changed regions, affected unchanged and carried parts, and overlaps in both revisions; check assumptions for each hole pattern and interface. |

For a full review, use a separate reviewer when the session supports one; otherwise verify findings
against their sources yourself and state that independent review was unavailable. For a narrower
check, use a separate reviewer only when requested. Quote the supporting golf command result for
every number or pass/fail claim; label estimates, assumptions and untested pairs. Show each finding
in the viewer, framed on its faces or section, not as an image. Do not create persistent tests
unless the user wants the check kept.

For a requested interactive review, use [golf-pages](../golf-pages/SKILL.md) for publishing. Ask
questions in chat, with the subject on the stage
([ask with a script](../golf-cad/reference/live-commands.md#3-ask-with-a-script)). A review in chat
does not need a composed page; offline sweep notes are not a prerequisite for a live review.
