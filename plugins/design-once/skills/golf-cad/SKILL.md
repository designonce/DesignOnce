---
name: golf-cad
description: Builds or changes an initialized golf model with Python scripts. Load after golf for requested modelling changes, dimensions, measurement or export, even when OCP, pythonocc, CadQuery or build123d is installed; use golf-review for fit, clash or revision judgements. Not for 2D drawings, PCB layout, game meshes or generic 3D art.
---

# Modelling with golf

If golf is not installed or the project is not initialized, follow [golf](../golf/SKILL.md)'s first
steps first.

Read `pyproject.toml` for the named models, prerequisites and output directories. For a multi-file
assembly, read [project targets and saved models](reference/saved-models.md).

For supplied models, complete [golf](../golf/SKILL.md)'s first-frame steps before inspection or
analysis.

For a SolidWorks operation listing, read
[Rebuild from an operation listing](reference/api.md#rebuild-from-an-operation-listing) before the
first extrusion. Keep its region handles for later drafts, chamfers and fillets. The examples
include the `shared` helper, pointed drills and feature mirrors.

## Build and inspect

Run builders with `golf build NAME` and analyses or checks with `golf analyse NAME`, never with
`python` or `python3`: the live page shows only runs through golf.

1. Write a builder under `src/`. Return the part alongside a separate dataclass of named feature
   handles, even for one feature. Capture them when you create the geometry. Start every script with
   a one- or two-line module docstring, a plain string and not an f-string, saying what it does: the
   live page shows it to the user while the script runs. For example, in `src/plate.py`:

   ```python
   # src/plate.py
   """A 40 by 30 aluminium plate."""

   from dataclasses import dataclass

   import golf_py as g


   @dataclass
   class PlateFeatures:
       top: g.Face


   @dataclass
   class Plate:
       part: g.Part
       features: PlateFeatures


   def build(thickness=5) -> Plate:
       part = g.Part.empty()
       part.set_name("plate")
       profile = g.Sketch.rectangle(part, 40, 30)
       (blank,) = profile.extrude(part, thickness).regions()
       (top,) = blank.end_faces()
       return Plate(part, PlateFeatures(top))
   ```

2. Register the builder in `pyproject.toml` and run `golf build plate`. Use `golf build` for the
   default model.

   ```toml
   [tool.golf.models.plate]
   entry = "plate:build"
   ```

   To keep a one-off variant, run `golf build plate --param thickness=8 --out build/thick`.

3. Use `golf inspect plate --model plate --summary`, `golf features plate --model plate`, or
   `golf validate plate --model plate`. The part name comes from `set_name("plate")`. For a variant,
   use `--model build/thick`. Inspect IDs again after a rebuild. For repeated parts, combine the
   placement's `selection_context` with one stable ID as in [keeping a selection](reference/ids.md).
   The page shows only the model and the commands you run: an inspect query highlights its faces on
   the user's stage, and `golf render --part plate --highlight '<face ID>'` adds a view the user can
   replay from history. To ask about geometry, run a script that shows only the subject, with the
   question as its docstring ending with `?`, and ask the same in chat (see
   [live commands](reference/live-commands.md)). For assemblies, use `golf contacts --within 0.5`.
   See [the modelling API](reference/api.md).

4. Export STEP only when the user requests it. Use `golf export step` for the entire assembly. Use
   `golf export step --model plate --part plate` for this part.

## Pick geometry from an image

For interactive inspection of a saved model, run `golf explore plate` with the model alias. Open its
private URL in an agent browser on the same machine. Keep the URL out of shared pages, screenshots
and chat. If loopback or WebGL2 is unavailable, use `golf render` and `golf pick`. See
[interactive inspection](reference/live-commands.md#interactive-inspection).

Use the original PNG from `golf render`. Run `golf pick <png> --at 642,318` in the same project.
Check the highlighted `preview`. Reuse the hit's whole `selection` for a placed part. See
[pixels, regions and hidden faces](reference/live-commands.md#pick-from-a-render).

## Analyse a saved model

`golf analyse` gives you read-only parts, assemblies and placements. For a temporary edit, use
`trial = model.part.fork()` and `model.features.top.resolve(trial)`. Check the number of matches. To
save a change for later use, write a modifier instead.

In `src/checks.py`, measure the saved top face on the supplied part. The same handle follows the
face when a hole changes its area. If an edit splits or removes it, use `top.resolve(model.part)` to
get the remaining faces. Use `part.measure([face_a, face_b])` for relations between saved selections
and `assembly.measure` for geometry in place. See the
[measurement examples](reference/api.md#measurements).

```python
"""Reports the area of the plate's top face."""

from plate import Plate


def analyse(model: Plate):
    top = model.features.top
    return {"top_area_mm2": top.area(model.part)}
```

Register the analysis in `pyproject.toml` and run `golf analyse top-area`. Golf supplies the
builder's result as `model` and updates the build first if needed.

```toml
[tool.golf.analyses.top-area]
entry = "checks:analyse"
inputs = { model = "plate" }
```

- For a one-off against a saved value, use `golf analyse checks:analyse --model build/plate`. Here
  `build/plate` is the default output directory of the named target `plate`.
- For a separate `analyse(before, after)` function, pass the saved variants by name with
  `--model before=build/plate --model after=build/thick`.
- Use the `model` pytest fixture for assertions. Each test gets an independent value from the saved
  build. Run pytest with the project interpreter.

## Choose where to make a change

- **Permanent change:** edit the owning builder and keep source history in Git. For “make the hole N
  mm bigger,” clarify diameter or radius if needed.
- **Alternatives:** give each option its own modifier target with the same baseline input. Use a
  shared modifier with different parameters when only dimensions differ.
- **Successive revisions:** run `golf snapshot plate --as accepted` before editing the builder.
  Compare `snapshot:accepted` with `plate`. Avoid chaining a new modifier onto each revision.

Keep the original result and feature classes importable and their fields compatible while a snapshot
is in use. For a visual comparison, select the dataclass field `part` in both results. After
capturing `accepted` and editing the builder, run `golf analyse plate-change` and show its slider on
the renderer stage.

```toml
[tool.golf.analyses.plate-change]
entry = "golf_live_worker.revisions:compare"
inputs = { before = "snapshot:accepted", after = "plate" }
params = { order = ["before", "after"], part = "part" }
```

### Example modifier

Golf loads an independent editable copy for each modifier. Edit it in place so inherited handles
stay bound. If both versions must coexist in one function, use `part.fork()` and resolve inherited
handles on the fork. Store the resolved handles in the returned feature dataclass. For a major
redesign, introduce a new feature class alongside the old one.

In `src/boss.py`, keep the plate's features and group the new handles separately.

```python
# src/boss.py
"""Adds a round boss to the plate's top face."""

from dataclasses import dataclass

import golf_py as g
from plate import Plate


@dataclass
class BossFeatures:
    cap: g.Face
    walls: list[g.Face]


@dataclass
class BossedPlate(Plate):
    boss: BossFeatures


def build(model: Plate, radius: float) -> BossedPlate:
    part = model.part
    (body,) = part.bodies()
    plane = model.features.top.plane(part)
    profile = g.Sketch.circle(part, radius).place_on(part, plane)
    (boss,) = profile.extrude_add(part, body, 3).regions()
    (cap,) = boss.end_faces()
    return BossedPlate(part, model.features, BossFeatures(cap, boss.walls()))
```

Topology edits mutate the supplied part. Keep the returned `Changes` or use the result's
`changes()`. Prefer the result's named handles for features, such as `treatment_faces()` after a
fillet or `groups()[i].thread()` after tapping. Keep groups in input order and retain input handles
when a later stage needs to resolve their successors. See
[edit results](reference/api.md#edit-results).

Register both options in `pyproject.toml`. Run `golf build small-boss` and `golf build large-boss`.
The named `top-area` analysis still measures the plain plate. To measure the exposed plate area on
the saved small boss variant, run `golf analyse checks:analyse --model build/small-boss`. Use
`--model build/large-boss` for the other variant.

```toml
[tool.golf.models.small-boss]
entry = "boss:build"
inputs = { model = "plate" }
params = { radius = 4 }

[tool.golf.models.large-boss]
entry = "boss:build"
inputs = { model = "plate" }
params = { radius = 6 }
```

### Compare the result with the original

- Bind `plate` and `small-boss` to one analysis. Resolve the saved top face on each input's own
  part. This follows the edit even when it splits the face. Skip alignment and geometric matching.
- For two assemblies, use
  [compare_parts](../golf-review/reference/compare.md#assembly-identity-and-movement). Supply known
  assignments up front. Compare individual placements in detail only as needed.
- For independent STEP parts, use `before.compare_entities(after)` to find corresponding faces,
  edges or vertices. If both builders already name the feature you need, measure it directly.
- To edit, keep the part and capture the Boolean result. Use `edit.tool_faces()` and
  `edit.intersection_edges()` to identify the cut or join. To measure material use `diff` on aligned
  inputs. See
  [select and show a change](../golf-review/reference/compare.md#select-and-show-a-change).

## Build an assembly

Mirror the assembly tree under `src/`. Give each part or small subassembly a builder file and a
named target. Connect targets with `inputs` in `pyproject.toml`. Let Golf supply the saved
components. Place repeated components from one shared definition.

Return the assembly, a tree of feature dataclasses and named placements from `place()`. Use
`iter_unique_parts()` for checks on each definition and `iter_placed_parts()` for checks in
position. See the [roller carriage example](reference/saved-models.md#mirror-the-assembly-tree).

## Imported geometry

- Generated STEP targets skip feature detection with
  `params = { occlusion = false, whitelist = [] }`, so the first build imports the full assembly
  promptly. Set `whitelist` to exact definition names to enable recognition. To search all except
  named definitions, replace the generated params with
  `params = { occlusion = false, blacklist = ["Controller board"] }` (remove `whitelist`). Only
  searched parts have report entries; the default report is empty.

- For STEP inputs, use `golf init model.step`. The generated model has `assembly`, `report` and
  `evidence` fields; pass the evidence to `compare_parts` for assembly comparisons. Use
  `model.assembly.iter_unique_parts()` for checks on definitions. Before calling
  `model.report.for_part(part)`, name that definition in `whitelist`, rebuild and check the saved
  findings' coverage and currentness; unrecognised definitions raise `NotFoundError`. Use
  `model.assembly.iter_placed_parts()` and each occurrence's `location` for spatial checks. Review
  the import diagnostics. See
  [the STEP workflow](reference/workflow.md#use-features-from-a-step-import).

- For a builder that returns a bare assembly, call `assembly.iter_unique_parts()` directly. For
  Parasolid or CADIR v11 (`.cadir.json`) inputs, `golf_py.import_cad_file(path).assembly` gives a
  bare assembly.

- Keep the import intact. Give a component under active development a cached extraction target and a
  separate modifier. Keep the component's saved `Features` alongside its part. Reuse one extraction
  for repeated placements. Replace placement targets in the assembly to check fit. See
  [Amend an imported assembly](reference/saved-models.md#amend-an-imported-assembly).

## Deliver results

- For later page work, use the profile returned by the page command, not a previous session's
  profile: [claude-live](sessions/claude-live.md), [claude-artifact](sessions/claude-artifact.md),
  [codex-live](sessions/codex-live.md), [codex-artifact](sessions/codex-artifact.md). For live
  command schemas and recovery read [live commands](reference/live-commands.md). A page does not
  replace the model script or chat conversation.
- Include `golf --version` and `golf context`'s `build` (including `build.worker`, if present) in a
  golf bug report.
