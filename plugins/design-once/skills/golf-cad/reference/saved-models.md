# Project targets and saved models

<!-- Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 -->

- [Build a project](#build-a-project)
- [Keep alternatives and accepted designs](#keep-alternatives-and-accepted-designs)
- [Mirror the assembly tree](#mirror-the-assembly-tree)
- [Run the machine example](#run-the-machine-example)
  - [Amend an imported assembly](#amend-an-imported-assembly)
- [Upgrade a schema-1 project](#upgrade-a-schema-1-project)
- [Use the same project in a web sandbox](#use-the-same-project-in-a-web-sandbox)
- [Read saved data](#read-saved-data)

## Build a project

Run `golf init` in the checkout that will hold the project. Keep source, assets and `pyproject.toml`
in version control. Keep the generated `build/` and project environment out of version control.

In schema 2, declare reusable components as named models. Use an ordinary Python helper for work
that belongs to one builder. The keys in `inputs` and `params` are Python argument names. Model
outputs default to `build/<name>/`. Analysis outputs default to `build/reports/<name>/`. Use
`output` to select a different directory.

`golf build machine` updates the machine and its required models. `golf analyse bracket-change`
updates the report and its required models. Use `golf targets` to list the build targets, analyses
and snapshots with their entries, parameters and inputs. It marks a target never built with `+` and
one changed since its last build with `~`. Use `golf targets --tree` to show each target's inputs
below it. Use `golf context` to list saved parts and their names. Use
`golf inspect <part> --model machine --summary` to read one. Read-only commands do not rebuild the
project.

Golf records the entry and project-local Python modules that it imports. It also records inputs of
its path-based CAD importers. List other file inputs under `files`, including reads by external
tools. Each path or glob in `files` must match a file. Use `optional_files` for globs that can match
no files. Golf checks membership and contents, not modification times. Prefer a path-based importer
to an in-memory STEP or STL import. An untracked byte import prevents reuse of the target and its
live consumers across commands. Adding, renaming or removing an importable Python file invalidates
the project inventory once. An editable dependency outside the project or a distribution without an
installed file record also prevents reuse. Install the dependency as a wheel or move its source into
this project to restore caching.

Golf reruns SolidWorks, Solid Edge and NX imports because their readers can open companion files. To
reuse a fixed import, capture it with `golf snapshot` and bind the snapshot as an input.

| Model policy             | Effect on a prerequisite                                                                                   |
| ------------------------ | ---------------------------------------------------------------------------------------------------------- |
| `cache = true` (default) | Keep a loadable result between commands.                                                                   |
| `cache = false`          | Share one result within a command. A small record can still let a later command reuse a valid consumer.    |
| `cache = "auto"`         | Decide whether to retain the result from the builder's own time, compressed bytes and serialization costs. |
| `cache = "volatile"`     | Run the model and all its live consumers on each request. Even identical output bytes do not permit reuse. |

If you can capture external values, store them in a declared file or parameter. If the builder must
read live environment or network values, use `cache = "volatile"`. Use `golf cache status` to see
disk use and retention. Use `golf cache prune` to remove rebuildable intermediate payloads,
unreferenced `.golf/page-files/` entries (`page_files`), and expired part-comparison files
(`part_changes`). Pruning protects snapshots, explicitly requested results and reports.

A reused result keeps its saved bytes and fingerprint. Each run of a builder gives its parts new
part keys, so a model built again has a new fingerprint even where its shapes are the same, and its
consumers run again. Page geometry is split into a `.golf-index` plus one file per part shared
across models, so sends still mesh a rebuilt model (not faster), but unchanged parts are not
uploaded again; a moved (`move_by`) or recoloured part is a new part file.

## Keep alternatives and accepted designs

Use different source files and entries for supplied revisions. Check the identity and common
coordinate frame before running a Boolean. Use separate builders for independent designs and sibling
modifiers for alternatives from the same baseline. For recurring size variants, give two targets the
same entry and different `params`.

- One-off size variant: `golf build bracket --param thickness=8 --out build/bracket-8mm`.
- One-off builder: `golf build src/rib.py:build --model build/bracket --out build/rib-trial`.
- One-off analysis: `golf analyse src/analysis/clearance.py:analyse --model build/machine`.
- Private inspection: `golf analyse --scratch NAME` runs a declared analysis with its TOML inputs
  and parameters, without rebuilding. It accepts analyses with no inputs. Named scratch refuses
  `--model` and `--param`; build a missing or discarded model with `golf build TARGET` first, or
  capture a missing snapshot with `golf snapshot TARGET --as N`.
- One-off inspection:
  `golf analyse --scratch src/probe.py:analyse --model build/machine --param limit=2`. A
  `module:function` entry works too and requires an already built `--model` input.
- Scratch returns a JSON-serialisable `Report.summary` or plain dict and input fingerprints only to
  the command; no report, manifest, registration or page activity. It refuses `--out`, overlays and
  private report values. Loaded geometry is read-only. Scratch blocks golf's report publication and
  model-saving functions, including during imports and unpickling, but is not a sandbox: other side
  effects remain possible.

A one-off entry runs on every call against the saved inputs, not their current source. If its
destination overlaps a named output or a snapshot, choose a separate `--out`. A parameter override
always needs its own `--out`. It leaves the named target unchanged.

An entry that exactly one target declares, with no `--model` or `--out`, selects that target:
`golf build bracket:round_corners` builds `bracket-round`. If several targets declare the entry,
such as `bracket:build` for `bracket` and `bracket-thick`, Golf asks for a target name.

Use `golf report list` for published reports, sorted by name, with manifest status, resolved path,
`configured` and advisory `removable` flags. Unpublished declarations remain in `golf targets`. Use
`golf report remove NAME` to retire a report without removing its TOML declaration. Removal rechecks
safety and refuses unrelated files. On an artifact page, retirement is complete only after following
its returned `page.next` through upload/deliver/write and checking the matching runtime
acknowledgement. A `cleanup_warning` means removal succeeded but a stale registration remains:
remove that registration and follow the returned page step. A `page_warning` does not undo local
removal: fix its cause, run `golf page send --full`, and complete that page step. A warning that
asks to republish the stage needs `golf page prepare` and a publish to the same URL first. Run
`golf analyse NAME` to publish it again.

Artifact sends allow at most 48 MiB for one model's index and part files, where a part file counts
again for each separate part that uses it but not for placements of one part. The distinct index and
part files of all models plus report overlays cannot exceed 64 MiB; a part file shared by several
models counts once, including files already uploaded. Each report overlay also has a 32 MiB limit;
all overlays have a 64 MiB limit. For a size refusal, place one shared `Part` at several locations
instead of moved copies, reduce overlays and rerun the analysis, retire unneeded reports with
`golf report remove NAME`, or split the assembly. Then follow the repair command's page step or send
again. These limits lower the risk of a stalled load, not guarantee a successful load. Sending again
alone cannot shrink oversized geometry.

Use `golf snapshot list` to see baselines and `golf snapshot remove <name>` to delete one. Add
`--replace` to a capture command to update an existing baseline.

Use `golf snapshot bracket --as accepted-bracket` to keep the last successful bracket, even after a
source edit. Capture does not run the builder. Bind the fixed value with
`before = "snapshot:accepted-bracket"`. Edit the feature in its owning builder and run the same
named analysis again. Use version control to track source changes. A snapshot freezes the model
payload, not its Python class definitions or its Golf runtime. Keep a compatible runtime to open it.
See [comparison guidance](../../golf-review/reference/compare.md).

## Mirror the assembly tree

Give each part or small subassembly a builder file and a named model target. Build in local
coordinates. Each parent places its children. Keep ordinary helpers in the same module as their
caller. In a larger project the layout might be:

```text
src/
  machine.py
  frame.py
  carriage/
    assembly.py
    mounting_plate.py
    roller/
      assembly.py
      roller.py
      axle.py
  modify/
    long_axle.py
  analysis/
    axle_area.py
    axle_comparison.py
    clearance.py
```

### Four rollers, one shared definition

This example builds just the rollers and axles of the carriage. The roller and axle share a local Z
axis. The carriage places their module four times. The assembly owns the placements. Keep references
to the placements returned by `place` so later scripts can reach a component by role. The feature
records contain handles only.

In a fresh `golf init` project, add these tables to `pyproject.toml`. Keep the generated project
settings. Each `inputs` key is a function argument. Golf loads the saved value for that target.
Import the result types from the builder modules and let Golf call the builders.

```toml
[tool.golf.models.axle]
entry = "carriage.roller.axle:build"

[tool.golf.models.roller]
entry = "carriage.roller.roller:build"

[tool.golf.models.roller-module]
entry = "carriage.roller.assembly:build"
inputs = { roller = "roller", axle = "axle" }

[tool.golf.models.carriage]
entry = "carriage.assembly:build"
inputs = { module = "roller-module" }

[tool.golf.analyses.axle-area]
entry = "analysis.axle_area:analyse"
inputs = { carriage = "carriage" }
```

**`src/carriage/roller/axle.py`**

```python
from dataclasses import dataclass

import golf_py as g


@dataclass
class AxleFeatures:
    end: g.Face


@dataclass
class Axle:
    part: g.Part
    features: AxleFeatures


def build() -> Axle:
    part = g.Part.empty()
    part.set_name("axle")
    (shaft,) = g.Sketch.circle(part, 4).extrude(part, 16).regions()
    (end,) = shaft.end_faces()
    return Axle(part, AxleFeatures(end))
```

**`src/carriage/roller/roller.py`**

```python
from dataclasses import dataclass

import golf_py as g


@dataclass
class RollerFeatures:
    rim: g.Face


@dataclass
class Roller:
    part: g.Part
    features: RollerFeatures


def build() -> Roller:
    part = g.Part.empty()
    part.set_name("roller")
    ring = g.Sketch.circle(part, 12).cut(part, g.Sketch.circle(part, 4.2))
    (wheel,) = ring.extrude(part, 12).regions()
    (rim,) = wheel.end_faces()
    return Roller(part, RollerFeatures(rim))
```

**`src/carriage/roller/assembly.py`**

```python
from dataclasses import dataclass

import golf_py as g
from carriage.roller.axle import Axle, AxleFeatures
from carriage.roller.roller import Roller, RollerFeatures


@dataclass
class ModuleFeatures:
    roller: RollerFeatures
    axle: AxleFeatures


@dataclass
class RollerModule:
    assembly: g.Assembly
    features: ModuleFeatures
    roller: g.Placement
    axle: g.Placement


def build(roller: Roller, axle: Axle) -> RollerModule:
    assembly = g.Assembly("roller module")
    wheel = assembly.place(roller.part, "roller", g.Location.translation(0, 0, 2))
    shaft = assembly.place(axle.part, "axle")
    features = ModuleFeatures(roller.features, axle.features)
    return RollerModule(assembly, features, wheel, shaft)
```

**`src/carriage/assembly.py`**

```python
from dataclasses import dataclass

import golf_py as g
from carriage.roller.assembly import ModuleFeatures, RollerModule


@dataclass
class CarriageFeatures:
    module: ModuleFeatures


@dataclass
class Carriage:
    assembly: g.Assembly
    features: CarriageFeatures
    modules: list[g.Placement]
    roller: g.Placement
    axle: g.Placement


def build(module: RollerModule) -> Carriage:
    assembly = g.Assembly("carriage")
    modules = [
        assembly.place(module.assembly, f"module_{i}", g.Location.translation(x, y, 0))
        for i, (x, y) in enumerate([(-30, -20), (30, -20), (-30, 20), (30, 20)])
    ]
    return Carriage(assembly, CarriageFeatures(module.features), modules, module.roller, module.axle)
```

**`src/analysis/axle_area.py`**

```python
from carriage.assembly import Carriage


def analyse(carriage: Carriage):
    end = carriage.features.module.axle.end
    return {"axle_end_mm2": end.area(carriage.axle.target)}
```

Run `golf build carriage` and `golf analyse axle-area`. The report measures one axle end (about
50.27 mm²). Use `carriage.assembly.iter_unique_parts()` to check the two definitions. Use
`iter_placed_parts()` and each occurrence's location to check all eight parts in position.

Both `carriage.roller.location` and `carriage.axle.location` are local to the shared module. Use the
feature record and placement from the same input. Direct use of an axle handle on a separately
loaded copy raises `WrongPartError`. To use a related handle on that part, call
`handle.resolve(part)` and check how many matches remain. Changes to `axle.py` rebuild the axle and
its consumers on demand. The roller can stay cached.

### Try a longer axle

For an assembly built in Golf, feed the modifier into another target for the same module builder.
The original module stays available. Place the alternative by binding a carriage target to
`long-module`. Imported assemblies use placement replacement instead.

**`src/modify/long_axle.py`**

```python
import golf_py as g
from carriage.roller.axle import Axle


def build(axle: Axle) -> Axle:
    part = axle.part
    (body,) = part.bodies()
    plane = axle.features.end.plane(part)
    profile = g.Sketch.circle(part, 4).place_on(part, plane)
    (extension,) = profile.extrude_add(part, body, 4).regions()
    (axle.features.end,) = extension.end_faces()
    return axle
```

```toml
[tool.golf.models.long-axle]
entry = "modify.long_axle:build"
inputs = { axle = "axle" }

[tool.golf.models.long-module]
entry = "carriage.roller.assembly:build"
inputs = { roller = "roller", axle = "long-axle" }

[tool.golf.models.long-carriage]
entry = "carriage.assembly:build"
inputs = { module = "long-module" }

[tool.golf.analyses.axle-change]
entry = "golf_live_worker.revisions:compare"
inputs = { before = "axle", after = "long-axle" }
params = { order = ["before", "after"], part = "part" }
```

Run `golf build long-carriage` to place the longer axle in all four modules. For a dataclass that
wraps an assembly, compare the component targets directly. Here `golf analyse axle-change` compares
the two local axles once.

## Run the machine example

This fixture uses bare parts and assemblies to exercise target dependencies, snapshots and
replacement with no feature consumers. For a design project, follow the
[roller example](#four-rollers-one-shared-definition) and carry named features with each model.

Start in a new project. Keep its generated `[project]` pin and environment. Replace the
`[tool.golf]` section and its subtables with this configuration. Keep other sections, including the
package and wheel index configuration.

```toml pyproject.toml
[tool.golf]
schema = 2
default = "machine"

[tool.golf.models.frame]
entry = "frame:build"
files = ["assets/frame.step"]
cache = "auto"

[tool.golf.models.bracket]
entry = "bracket:build"
params = { thickness = 4 }

[tool.golf.models.bracket-thick]
entry = "bracket:build"
params = { thickness = 8 }

[tool.golf.models.bracket-round]
entry = "bracket:round_corners"

[tool.golf.models.machine]
entry = "machine:build"
inputs = { frame = "frame", bracket = "bracket" }

[tool.golf.models.original]
entry = "original:build"
files = ["assets/original.step"]

[tool.golf.models.local-bracket]
entry = "extract.bracket:build"
inputs = { original = "original" }

[tool.golf.models.edited-local]
entry = "modify.bracket:build"
inputs = { bracket = "local-bracket" }

[tool.golf.analyses.local-change]
entry = "golf_live_worker.revisions:compare"
inputs = { before = "local-bracket", after = "edited-local" }
params = { order = ["before", "after"] }

[tool.golf.models.modified-all]
entry = "reassemble:replace_all"
inputs = { original = "original", edited = "edited-local" }

[tool.golf.models.modified-one]
entry = "reassemble:replace_one"
inputs = { original = "original", edited = "edited-local" }

[tool.golf.models.supplied-before]
entry = "frame:before"
files = ["assets/frame-before.step"]

[tool.golf.models.supplied-after]
entry = "frame:after"
files = ["assets/frame-after.step"]

[tool.golf.analyses.supplied-change]
entry = "checks:supplied"
inputs = { before = "supplied-before", after = "supplied-after" }

[tool.golf.analyses.bracket-change]
entry = "checks:analyse"
inputs = { before = "snapshot:accepted-bracket", after = "bracket", context = "machine" }

# The built-in comparison publishes a revision slider without page JavaScript.
[tool.golf.analyses.bracket-revisions]
entry = "golf_live_worker.revisions:compare"
inputs = { accepted = "snapshot:accepted-bracket", working = "bracket", thick = "bracket-thick" }
params = { order = ["accepted", "working", "thick"], labels = ["Accepted", "Working", "Thick"] }
```

### Source assets and machine

Use separate STEP files for supplier alternatives. This fixture generates simple assets in common
coordinates. In production, keep the original files and record which release supplied each one.
`make_assets.py` only writes these input files, so it is not a target: run it once from the project
root with the project's Python interpreter. Run the builders below with `golf build`.

```python make_assets.py
from pathlib import Path

from golf_py import Assembly, Location, Part, export_step_file

Path("assets").mkdir(exist_ok=True)
for name, width in [("frame", 60), ("frame-before", 60), ("frame-after", 70)]:
    frame = Part.cuboid(width, 60, 4, at=Location.translation(0, 0, -12))
    frame.set_name("frame")
    export_step_file(frame, f"assets/{name}.step")

carrier = Assembly("carrier")
carrier.place(Part.cuboid(10, 6, 4), "bracket", Location.translation(5, 0, 0), (0.8, 0.4, 0.2))
original = Assembly("original")
original.place(carrier, "left", Location.translation(0, 20, 0))
turn = Location.translation(20, 0, 0) * Location.rotation(0, 0, 90)
original.place(carrier, "right", turn)
export_step_file(original, "assets/original.step")
```

```python src/frame.py
"""Reads the frame's STEP revisions."""

from golf_py import import_step_file


def read_frame(path):
    imported = import_step_file(path)
    if not imported.is_complete():
        raise ValueError(imported.warnings())
    return imported.assembly


def build():
    return read_frame("assets/frame.step")


def before():
    return read_frame("assets/frame-before.step")


def after():
    return read_frame("assets/frame-after.step")
```

```python src/bracket.py
"""A 10 by 6 bracket and a version with rounded corners."""

from golf_py import Axis, Part


def blank(thickness):
    return Part.cuboid(10, 6, thickness)


def build(thickness):
    return blank(thickness)


def round_corners():
    part = blank(4)
    part.fillet(part.edges().parallel_to(part, Axis.Z), 0.5)
    return part
```

One carrier places the bracket. Two occurrences of the carrier place the same bracket definition
twice. The right occurrence also rotates the bracket's local placement.

```python src/machine.py
"""Places the frame and two carriers that hold the bracket."""

from golf_py import Assembly, Location


def build(frame, bracket):
    machine = Assembly("machine")
    machine.place(frame, "frame")
    carrier = Assembly("carrier")
    carrier.place(bracket, "bracket", Location.translation(5, 0, 0))
    machine.place(carrier, "left", Location.translation(0, 20, 0))
    turn = Location.translation(20, 0, 0) * Location.rotation(0, 0, 90)
    machine.place(carrier, "right", turn)
    return machine
```

### Amend an imported assembly

Start with the intact import. Extract each part or small subassembly as work reaches it. Give each
extraction a file and a cached target. If work spreads across the machine, expand those files to
mirror the assembly tree. Share one extraction across uses of the same definition.

```text
original → local-bracket → edited-local
local-bracket + edited-local → local-change
original + edited-local → modified-all or modified-one → fit checks
```

Check the path and sharing in the import first. Here both carriers share one bracket. Keep the
bracket in local coordinates so either carrier can place it. This example uses a bare assembly. For
an import generated by `golf init`, take the assembly from `model.assembly`. Save the extracted part
with `model.report.for_part(part)` to keep its recognized features. For authored features, return
the part with its feature dataclass. During reassembly, take the replacement feature records and
named placements from the edited result. After forking an assembly, read the new placements from the
fork. See [the STEP workflow](workflow.md#use-features-from-a-step-import).

```python src/original.py
"""Reads the original frame assembly from its STEP file."""

from frame import read_frame


def build():
    return read_frame("assets/original.step")
```

```python src/extract/bracket.py
"""Takes the bracket out of the original assembly."""


def build(original):
    return original.placements[0].target.placements[0].target
```

Each modifier receives its own load of the saved bracket. Edit it in place. A change to the modifier
leaves the cached extraction available for comparisons and other alternatives.

```python src/modify/bracket.py
"""Thickens the bracket."""

from golf_py import Part


def build(bracket):
    bracket.fuse(Part.cuboid(10, 6, 6))
    return bracket
```

```python src/reassemble.py
"""Places the edited bracket in both carriers or in the right one only."""


def replace_all(original, edited):
    # Both original placements refer to this carrier definition.
    carrier = original.placements[0].target
    assert original.placements[1].target is carrier
    carrier.placements[0].target = edited
    return original


def replace_one(original, edited):
    # An assembly fork copies direct placements and keeps their targets shared.
    right = original.placements[1]
    right.target = right.target.fork()
    right.target.placements[0].target = edited
    return original
```

Assignment to `target` preserves the placement's name, location and colour. If a path crosses more
shared subassemblies, fork each shared ancestor that must differ before replacing its child. If a
placement selects bodies and the replacement is unrelated, clear its `bodies` with `None` before
retargeting and select the intended bodies on the new part.

SolidWorks, Solid Edge and NX imports can read companion files and rerun with their consumers. For a
fixed baseline, run `golf build original`, verify the import, then run
`golf snapshot original --as base`. Set the `original` input to `"snapshot:base"` for both
extraction and reassembly.

```sh
golf analyse local-change
golf build modified-all
golf build modified-one
golf context
```

### Compare in context

Check that the selected occurrence uses the candidate definition in the shared local frame. Here
`(2, 0)` selects the right carrier's bracket in `machine`. Use `iter_placed_parts()` for its
composed location. The report binds the overlay to the `context` argument, not to the loose `after`
Part.

```python src/checks.py
"""Measures the volume each frame revision and bracket change adds and removes."""

from golf_py import Assembly
from golf_live_worker.report import Overlay, Report


def volumes(delta):
    totals = delta.totals()
    return {
        "added_mm3": totals.added(),
        "removed_mm3": totals.removed(),
        "method": delta.method(),
        "fallback": delta.fallback(),
        "deviation_mm": delta.deviation(),
        "ignored": delta.ignored(),
    }


def supplied(before, after):
    # These test assets hold the same frame at the same datum and orientation.
    old = next(before.iter_placed_parts())
    new = next(after.iter_placed_parts())
    assert old.part.name() == new.part.name() == "frame"
    assert old.location.position() == new.location.position()
    assert old.location.matrix() == new.location.matrix()
    return volumes(old.part.diff(new.part))


def analyse(before, after, context):
    occurrence = next(use for use in context.iter_placed_parts() if use.path == (2, 0))
    delta = before.diff(after)
    overlays = {}
    for name, regions in [("added", delta.added()), ("removed", delta.removed())]:
        if not regions:
            continue
        geometry = Assembly(name)
        for region in regions:
            geometry.place(region.part(), location=occurrence.location)
        overlays[name] = Overlay(geometry, model="context")
    return Report(volumes(delta), overlays)
```

If using supplied files in this example, build and show both on the initial stage before running the
analyses below.

Run each command in its own process from the same checkout. Compare the supplier frames with
`golf analyse supplied-change`. Build the named size variant with `golf build bracket-thick`.

```sh
golf build machine
golf build machine
golf build bracket
golf snapshot bracket --as accepted-bracket
golf analyse bracket-change
golf analyse bracket-revisions
```

The slider compares adjacent inputs in the order listed. A bare Part needs no selector. For a
dataclass like `Plate`, set `part = "part"` in `params` to select its field, even if the part is
named `plate`. For an assembly, select one uniquely named placed part with `part` in `params`;
establish its common frame first. The page resolves each stop from its catalog source, retaining
original colours and face identity; only if that source is absent does it use a standby report
overlay (whose faces cannot be shared). Mesh-region volumes are estimates; check `fallback`,
`deviation`, and `ignored` before treating a small difference as meaningful. No stage JavaScript is
needed.

Change `Part.cuboid(10, 6, thickness)` to `Part.cuboid(8, 6, thickness)` in `src/bracket.py`. Change
the `bracket` target's thickness from 4 to 6. Run `golf analyse bracket-change` again. The unrounded
bracket loses 48 mm³ along its ends and gains 96 mm³ on its broad faces. The right occurrence's
overlay is centred on x = 20 mm and y = 5 mm. Read the Boolean method and fallback before calling a
volume exact.

For the rounded approach, run `golf build bracket-round` and capture
`golf snapshot bracket-round --as accepted-round`. Change the radius in `round_corners` from 0.5 to
0.75 and rebuild `bracket-round`. Change the same radius to 1 and rebuild again. Each run starts
from the original blank, not from the fillet in the previous output. To compare this approach
against `accepted-round`, bind that snapshot as `before`, bind `bracket-round` as `after`, and set
the machine's bracket input to `bracket-round`. Rerun `golf analyse bracket-change`.

## Upgrade a schema-1 project

A Golf upgrade does not change existing project configuration. Schema 1 keeps its entry paths,
configured outputs and rebuild behaviour. If you choose to migrate, update the bootstrap with the
selected plugin's installer. Update the exact `design-once==…` pin in `[project].dependencies`. Run
`uv sync` with the project's selected environment and the selected release's package index. For a
non-default environment, set `UV_PROJECT_ENVIRONMENT` to that environment before the sync. Full and
beta releases use PyPI. For a branch release, keep the branch wheel index in the project.

For example, convert the schema-1 entries

```toml
[tool.golf]
default = "bracket:build"

[tool.golf.models]
"bracket:build" = "build/shop-bracket"
```

to a named model with the same builder and output.

```toml
[tool.golf]
schema = 2
default = "bracket"

[tool.golf.models.bracket]
entry = "bracket:build"
output = "build/shop-bracket"
files = ["assets/frame.step"]
```

Keep the project's `src` and other configuration. Check file reads and helper imports that affect
the result. Add any missing file declarations. Run `golf build bracket` to establish a fresh record.
Register repeatable analyses under `[tool.golf.analyses.<name>]`. Use the existing report directory
as `output` to preserve its path.

## Use the same project in a web sandbox

Use the host setup in [design-once](../../design-once/SKILL.md). Install the full or beta plugin
from the `designonce/DesignOnce` marketplace. Read its `golf.json` for the exact platform build. If
a hosted Site needs a checkout, obtain it before running `golf init`. Otherwise, initialize in the
chosen project checkout. Run build and analysis from that checkout with the pinned runtime. For
example, run `golf build machine` in one shell process and `golf analyse bracket-change` in a second
process after capturing the example baseline. Each process can reuse records in the same checkout. A
new sandbox needs the sources, assets, and matching environment to rebuild. It also needs the saved
build directory to reuse earlier results. Use `golf cache status` to inspect disk use. Set the
model's retention in TOML. Send selected geometry and report overlays to the page, never model
pickles.

## Read saved data

A manifest identifies the private pickle by SHA-256. The pickle contains the model and populated
caches. A failed rebuild preserves the last successful publication but does not return it as a fresh
result. Geometry queries read native geometry. Python analyses load the complete value. Saving and
loading an assembly preserves shared references within that value. Separate consumers get
independent mutable copies.

Plain Python pickle restores detached handles. Call `handle.resolve(part)` before using them. Use
`pickle.load` only with a trusted model. Make the matching Golf runtime and the model's Python
modules importable. If the runtime loaded classes from a file under a private module name, use
`golf analyse` or the pytest `model` fixture.

A saved report records the fingerprints of its inputs. If an input changes, rerun the analysis to
update the report and its overlays. Use
`golf export transfer --out build/exports/model.golf-transfer` to write a viewer file. Viewing or
publishing generates split page files (`.golf-index` and per-part files) in `.golf/page-files/` on
first need; `golf page files [model]` prints a model's fingerprint, index and part SHAs.
