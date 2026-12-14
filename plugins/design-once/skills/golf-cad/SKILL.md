---
name: golf-cad
description: Builds or changes an initialized golf model with Python scripts. Load after golf for requested modelling changes, dimensions, measurement or export, even when OCP, pythonocc, CadQuery or build123d is installed; use golf-review for fit, clash or revision judgements. Not for 2D drawings, PCB layout, game meshes or generic 3D art.
---

# Modelling with golf

If golf is not installed or the project is not initialized, follow [golf](../golf/SKILL.md)'s first
steps first.

Read `pyproject.toml` for the named models, prerequisites and output directories. For a multi-file
assembly, read [project targets and saved models](reference/saved-models.md).

## Build and inspect

1. Write a build function under `src/`. Return the parts and any Python metadata the analysis needs.
   Start every script with a one- or two-line module docstring, a plain string and not an f-string,
   saying what it does: the live page shows it to the user while the script runs.

   ```python
   """A 40 by 30 aluminium plate."""

   import golf_py as g

   def build(thickness=5):
       return {"plate": g.Part.cuboid(40, 30, thickness), "material": "aluminium"}
   ```

2. Run `golf build` for the default model or `golf build <name>` for a named model. To keep a
   one-off variant, add `--param thickness=8 --out build/thick`. Keep source history in Git. Before
   changing a published model the user may want to compare, run
   `golf snapshot NAME --as <baseline>`. After editing, bind `snapshot:<baseline>` and the working
   model to a named `golf_live_worker.revisions:compare` analysis, run `golf analyse NAME`, and show
   its slider on the renderer stage.

3. Use `golf inspect plate --summary`, `golf features plate`, or `golf validate plate`. For a
   variant, add `--model build/thick`. Inspect IDs again after a rebuild. The page shows only the
   model and the commands you run: an inspect query highlights its faces on the user's stage, and
   `golf render --part plate --highlight '<face ID>'` moves the user's camera to that view. To ask
   about geometry, run a script that shows only the subject, with the question as its docstring
   ending with `?`, and ask the same in chat (see [live commands](reference/live-commands.md)). For
   assemblies, use `golf contacts --within 0.5`. See [the modelling API](reference/api.md).

4. Export STEP only when the user requests it. Use `golf export step` for the entire assembly. Add
   `--part plate` for a single part or `--model build/thick` for a variant.

## Analyse or modify a saved model

Write small functions with explicit model arguments. For the dictionary returned above:

```python
"""Reports the plate's material and volume."""

def analyse(model):
    return {"material": model["material"], "volume_mm3": model["plate"].volume()}
```

- Register repeatable analyses under `[tool.golf.analyses.<name>]`. Run `golf analyse <name>` to
  update the report and its named inputs. For a one-off against a saved value, use
  `golf analyse checks.py:analyse --model build/plate`.
- For two inputs, use named arguments such as `--model before=build/base --model after=build/thick`.
- To illustrate a change, write a separate modifier function that returns the edited model. Run
  `golf build modify.py:build --model build/base --out build/example`.
- For “make the hole N mm bigger,” confirm whether N changes the diameter or radius if unclear.
- Use the `model` pytest fixture for assertions. Each test gets an independent value from the saved
  build. Run pytest with the project interpreter.
- For STEP inputs, use `golf init model.step`. The builder returns a `golf_py.Assembly` with the
  imported placements. For Parasolid inputs, use `golf_py.import_cad_file(path).assembly`. Review
  the import diagnostics. Use `iter_unique_parts()` for geometry checks. For spatial checks, use
  `iter_placed_parts()` and apply each occurrence's `location`.

## Deliver results

- For later page work, use the profile returned by the page command, not a previous session's
  profile: [claude-live](sessions/claude-live.md), [claude-artifact](sessions/claude-artifact.md),
  [codex-live](sessions/codex-live.md), [codex-artifact](sessions/codex-artifact.md). For live
  command schemas and recovery read [live commands](reference/live-commands.md). A page does not
  replace the model script or chat conversation.
- Include `golf --version` and `golf context`'s `build` (including `build.worker`, if present) in a
  golf bug report.
