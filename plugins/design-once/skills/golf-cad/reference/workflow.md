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
    (blank,) = golf.Sketch.rectangle(base, 10, 10).extrude(base, height).regions()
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
both inputs in a finding. Measure inherited features through their handles on each model. Use
[geometric correspondence](../../golf-review/reference/compare.md#choose-how-to-find-a-feature) when
the two models have independent histories and you need to locate the same feature.

## Use features from a STEP import

`golf init bracket.step` writes a builder like this one. Its default target saves the full assembly
and an empty feature report. After selecting definitions, repeated placements share their result.

```python
from dataclasses import dataclass
from pathlib import Path

import golf_py as g
from golf_live_worker.cad_imports import feature_definitions, read_step_asset

ASSET = Path(__file__).resolve().parents[2] / "assets" / "bracket.step"


@dataclass
class ImportedStep:
    assembly: g.Assembly
    report: g.FeatureReport
    evidence: g.ImportEvidence


def build(
    occlusion: bool = False,
    whitelist: list[str] | None = None,
    blacklist: list[str] | None = None,
) -> ImportedStep:
    imported = read_step_asset(ASSET)
    assembly = imported.assembly
    report = g.FeatureReport()
    for _, part in feature_definitions(assembly, whitelist, blacklist):
        report.add(part.features(occlusion=occlusion))
    return ImportedStep(assembly, report, imported.evidence())
```

The generated target sets `params = { occlusion = false, whitelist = [] }` in `pyproject.toml`, so
the first build imports the full assembly without feature recognition. Set `whitelist` to exact
definition names to enable recognition for those definitions. Change `occlusion` to `true` to check
region occlusion for selected definitions; meshing can add time and memory on large assemblies. To
check one definition, call `part.features(occlusion=True)` in an analysis of the saved model. Hole
entry and exit checks run for selected definitions even when region occlusion is disabled.

To search a different selection, edit the existing model target's `params` in `pyproject.toml` and
rebuild. Choose one of these examples.

```toml
# Search only the named definitions.
params = { occlusion = false, whitelist = ["Bracket", "Axle"] }

# Alternatively, REPLACE the generated params (remove whitelist) to search everything else:
# params = { occlusion = false, blacklist = ["Controller board"] }
```

Names match `part.name()` exactly, including case. A match selects every definition with that name,
regardless of placement. `whitelist` and `blacklist` are mutually exclusive; supplying both raises
an error. Unnamed parts are included only when the whitelist is omitted. The assembly always
contains all definitions. For an omitted part, `report.for_part(part)` raises `NotFoundError`. You
can still call `part.features(occlusion=False)` later.

The generated `whitelist = []` skips all searches. `golf features` performs a separate on-demand
search; it does not fill the saved report. To discover names, build, then return
`[part.name() for part in model.assembly.iter_unique_parts()]` from an analysis. At 100 or more
selected definitions the builder warns before the first search. Even a smaller assembly can exceed
the 120-second script limit. For a full search, allow more time, for example
`golf build bracket --timeout-script 600`.

Set the definition name, colour and product before capture. Changing any of them afterwards makes
the measurements stale. Moving a placement leaves the definition unchanged.

Before this saved-report recipe, put the exact definition name in the target's `whitelist`, rebuild,
and check coverage and currentness. Otherwise `report.for_part(part)` raises `NotFoundError`. Select
feature handles by their engineering role. This example identifies one counterbored mounting hole on
a part by its expected local entry point and step radii. Tuple unpacking requires exactly one match
for the hole and for the pilot step. The coverage check protects that uniqueness claim. Use
dimensions and a tolerance that suit the input.

```python
from dataclasses import dataclass
from math import dist, isclose

import golf_py as g


@dataclass
class MountingBore:
    counterbore: g.Hole
    pilot: g.HoleStep


def mounting_bore(part: g.Part, report: g.FeatureReport, entry: tuple[float, float, float]) -> MountingBore:
    features = report.for_part(part)
    if not features.is_current(part) or features.status() != g.FeatureStatus.Complete:
        raise ValueError("The mounting bore needs current, complete feature findings")
    (counterbore,) = [
        hole for hole in features.holes()
        if dist(hole.entry(), entry) < 0.05
        and any(
            step.kind() == "Counterbore" and isclose(step.max_radius() or 0, 2, abs_tol=0.05)
            for step in hole.steps()
        )
    ]
    (pilot,) = [
        step for step in counterbore.steps()
        if step.kind() == "Cylinder" and isclose(step.max_radius() or 0, 1, abs_tol=0.05)
    ]
    return MountingBore(counterbore, pilot)
```

Keep the part and its selected handles in the same saved result. After naming its definition in
`whitelist` and rebuilding, an extraction can keep `model.report.for_part(part)` and the part. After
editing the part, resolve the pilot wall faces against it. A split can return several faces. A merge
can return the same face twice, so count each current face once within the pilot role. Use
`part.features()` to measure the edited bore.

```python
pilot_faces = {piece for face in bore.pilot.faces() for piece in face.resolve(edited_part)}
pilot_wall_area = sum(face.area(edited_part) for face in pilot_faces)
```

For a placement that selects specific bodies, keep `local = occurrence.placed()` and call
`local.features(occlusion=False)`. Use `local` with the returned handles. See
[feature measurements and coverage](api.md#features).

## Show the inside with a section view

Run `golf features base --model build/stand` to search for a hole or thin wall on demand; this does
not update the saved feature report. Copy its ID into a stage presentation's `show_features`, for
example `[{"part":"base","id":"Hole(1v3)"}]`. Golf sets the section plane, view and highlight. These
IDs refer to the displayed model revision. Run `golf features` again after a rebuild. Python feature
reports keep historical measurements and handles for tracking geometry.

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

STEP keeps cosmetic threads as notes on plain cylinders (`--threads cosmetic`, the default); add
`--threads modelled` to cut them, in STEP, STL or GLB. Add `--part` to select parts for a STEP or
transfer export. The export keeps their positions, shared definitions, and inherited colors.
