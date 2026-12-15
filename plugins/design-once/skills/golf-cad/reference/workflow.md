# Build, inspect and analyse a model

Start a new project with `golf init`. Keep the builder, analyses and page source in the project. For
a STEP input, use `golf init part.step` to create the asset and its builder.

## Build and inspect

A builder is an ordinary Python function. Import Golf explicitly and return the value that
downstream code needs. This standalone example builds a part and supplies its material to an
analysis.

```python
# stand.py
"""A 10 by 10 aluminium stand of adjustable height."""

from dataclasses import dataclass
import golf_py as golf

@dataclass
class StandFeatures:
    top: golf.Face

@dataclass
class Stand:
    base: golf.Part
    features: StandFeatures
    material: str

def build(height=4):
    base = golf.Part.empty()
    (blank,) = golf.Sketch.rectangle(base, 10, 10).extrude(base, height)
    (top,) = blank.end_faces()
    return Stand(base, StandFeatures(top), "aluminium")
```

```sh
golf build stand.py:build --param height=6 --out build/stand
golf inspect base --summary --model build/stand
golf validate base --model build/stand
```

The unnamed part takes its field name, `base`, in this saved model. Inside an initialized project,
`golf build` uses the default model in `pyproject.toml`. Use `golf context` to find the available
saved models. This example uses an explicit entry for a one-off build. To build a reusable
prerequisite, register a named model and run `golf build <name>`. See
[project targets and saved models](saved-models.md) for the machine example.

## Modifiers and analyses

An analysis receives the saved Python value. A named analysis updates its declared inputs first. An
explicit entry reads the selected publications without rebuilding them. This one-off analysis
measures the part and reads its material.

```python
# visibility.py
"""Measures the stand's volume and reads its material."""

def analyse(stand):
    return {"volume": stand.base.volume(), "material": stand.material}
```

```sh
golf analyse visibility.py:analyse --model build/stand
```

The reply includes the input fingerprint, the result and the report path. Write a modifier when you
want to show an alternative while keeping the original model available.

```python
# finish.py
"""Changes the stand's material."""

def change(stand, material="steel"):
    stand.material = material
    return stand
```

```sh
golf build finish.py:change --model build/stand --out build/steel
```

For a comparison function with parameters `before` and `after`, pass
`--model before=build/stand --model after=build/steel`. Use the published fingerprints to identify
both inputs in a finding.

## Show the inside with a section view

Run `golf features base --model build/stand` to find a hole or thin wall. Copy its ID into a stage
presentation's `show_features`, for example `[{"part":"base","id":"Hole(1v3)"}]`. Golf sets the
section plane, view and highlight.

For an explicit plane, use a named entry in the stage presentation:

```json
{"sections":[{"name":"inside","plane":[0,0,1,2],"handle":"both","show":true,"hatch":true,"ghost":true}]}
```

This keeps geometry where the plane normal dotted with the point is at least 2 (CAD mm). Set
`union:true` on each of several planes for a combined cutaway. The user can move or rotate a plane
with the handle or the Section dialog. An omitted `user` plane stays as the user left it; name
`user` to change it, or use `{"name":"user","remove":true}` to turn it off. A removal entry names
only the section and `remove:true`. The next presentation removes any omitted agent planes. Stage
presentations allow at most eight distinct names; `handle` can be `false`, `true` (translation),
`"translate"`, `"rotate"` or `"both"`. Handle, show, hatch, ghost and union default to false.
`models` takes shown viewer model names, not CAD part names. On a feed-backed page, the format 5
selection's required `sections` list includes the remembered `user` plane (even when off) and active
agent planes from the presenter, but not feature cuts or page-made sections. Copy selection includes
readable section lines (name, owner, on/off and plane) and the full JSON record. Offline bundles
have the Section toolbar without selection sharing or copying. A section changes the view, not the
part. To change the part, edit its builder or modifier. PNG `render` still takes `section` and
`section_ghost`; these fields do not belong in a stage presentation.

## Deliver an export

When the user requests a STEP deliverable, run
`golf export step --model build/stand --out build/exports/stand.step`. The reply identifies the
output file and the saved model used to write it.

Add `--part` to select parts for a STEP or transfer export. The export keeps their positions, shared
definitions, and inherited colors.
