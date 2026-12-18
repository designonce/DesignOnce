---
name: golf-api
description: Guides Golf modelling API design and explicit part ownership. Load before designing builder examples, project scaffolds or changing entity handles, editing or analysis results, bindings, assembly traversal or model serialization.
---

# Golf API design

## Changes agents need to know about

Apply [Golf guidance and starter projects](../../../AGENTS.md#golf-guidance-and-starter-projects)
when designing an API change. Trace a real caller from the installed skill through a starter
project. Check new operations, signatures, return values, ownership, defaults and errors against the
examples in each binding.

## Explicit part ownership

**Never hide a reference to a part.** A caller can tell from the public data model which values
own geometry. Check Rust, generated bindings, Python wrappers and both pickle paths.

- Handles carry typed tracking identity, including the issuing history and revision needed to
  resolve it. No part, geometry snapshot, owner registry, weak back-pointer or lookup by address.
  This applies transitively to lists, selections, marks, sketches, operation results and reports.
- A handle method that reads or edits geometry takes the part first. Resolve against that argument.
  Keep split, merge, deletion and unknown provenance distinct. A fork requires explicit resolution.
- A Python assembly owns placements through `placements`. Each placement publicly owns its
  `target`. A placed occurrence exposes `part`. Reuse shared definitions. Body selectors carry IDs
  only. Replacing or removing a target must release it once its explicit owners are gone.
- Return a part explicitly when a later step needs it. Serialize geometry only through explicit
  owners. Bind handles through the current load's definition table where available. Never add a
  definition because a handle mentioned its history. Preserve independent edits across loads.

## Accept known inputs before doing expensive work

Design for an agent rerunning the whole script. Take known assignments, scope and alignments as
inputs before searching. Reserve those uses first and skip the work the caller already settled.
For example, a known assembly pair with an explicit local fit needs no pose search. An overview
needs no Boolean. Let the caller request details for selected matches and inspect uncertainty
before confirming a group. Test the work skipped as well as the result.

## Matching revisions and showing changes

Keep these paths distinct in the bindings, examples and public Golf skills.

- For an edit or fork, save named handles with each model. Resolve them on their own revisions.
  Capture `BooleanEdit.tool_faces()`, `intersection_edges()` and `changes()` at the operation.
  An unresolved handle is a finding. Never silently switch to geometric matching.
- For independent parts, `before.compare_entities(after)` maps handles both ways. Its transform
  takes after into before. Use `diff` on aligned inputs for material. Keep cosmetic thread
  annotations separate from material and face correspondence.
- Match saved assemblies with `compare_parts`. Reuse the selected placement fit for entity and
  material queries. Return a source side, typed occurrence reference and definition-local handle
  together. Keep generated faces and bodies on the explicit delta part. Test repeated uses,
  pickling, both contexts and stale inputs.
- Keep the [review recipes](../../../golf_live/plugins/design-once/skills/golf-review/reference/compare.md)
  runnable. Prefer `matches.report` for in-place differences. Verify the viewer highlights only
  the selected occurrences and restores the user's view.

## Public identity

Prefer typed handles backed by tracking IDs for public arguments, results and saved selections.
Keep volatile record keys inside the kernel by default. A record key identifies a particular
record and can change when an edit preserves the feature. Expose one when callers have a concrete
use for that exact record, such as inspecting a transfer or debugging a single revision. Document
its scope and lifetime. Never ask users to hard-code a record key to find a feature after an edit.

Use `==` and set membership in Python, `equals` in JavaScript. For current membership resolve
both sides on one definition. `part.resolve(handles)` expands splits, deduplicates merges in
order and drops deletions. Preserve the input groups to retain feature roles. An empty result
cannot identify a common face. Propagate unknown provenance and wrong-part errors.

Keep handles on their issuing operands. A generated region must provide its definition and
face map together. A mesh hit uses `mesh.face(i)`. A repeated placement also needs its
occurrence reference. Never reconstruct a selection by parsing a label or guessing an operand.

Use `stable_id()` within a history and `revision_id()` for an exact version. Keep
`VolatileRecordKey`, `debug_record_key()` and `debug_face_by_record_key()` in diagnostic
examples only. Error handles, volatile keys and operand indices align even when a handle is
unavailable.

Return stable IDs in saved CLI results. Group bulk results by placement with one
`selection_context` per placement. Combine it with one ID to target a repeated part. Return the
full selection for individual picks. Never substitute a page display ID or a record key for a
missing stable ID. Keep null diagnostic slots in order, even on a failed edit.

Print full stable IDs on handles. Lists may share a common history in their display. Use
`stable_ids()` for data. Use named results and `Changes` to follow edits. Reserve
`part.debug_record()` for revision diagnostics. A removed record may have a live successor.

## Implementing edits

- Every in-place topology edit returns `Changes` or a result with `changes()` for the entire
  commit. A no-op returns empty changes. Failure leaves the part unchanged. Whole-part transforms
  and metadata setters can return nothing.
- Return named handles for the roles the operation knows. Use committed geometry and recorded
  sources. Preserve one group per input in caller order, including empty groups.
- Resolve selections on the supplied operand before comparing records. Expand splits and
  deduplicate merges for lists. Reject deleted inputs, ambiguous single selections, unknown
  provenance and wrong parts. For resolution errors report the failing
  input handle. For geometry errors report the resolved handles in diagnostic order.
- Expose the same result methods and enums in Python and JavaScript. Check parity, generated
  declarations and error cases. Test saving results alone and with the part through both pickle
  paths. A result alone must never save geometry.

## Python, Golf JS and Cinema JS

- Define shared edits in `golf_bind` with `#[bind(edit)]` and a mutable receiver. Regenerate
  `bindings/python/golf_py.pyi` with `buck2 run oss//bindings/golf_bind:stub`. Check Python and
  JS together in `oss//bindings/parity:test-parity` and search Cinema tests and examples for callers.
- Keep the part variable. Bind the result separately. For example, after `edit = part.thread(...)`,
  `edit.groups()[0].thread()` gives the annotation and `edit.changes()` describes the edit.
  Test repeated inputs, empty groups and input order after deleted records free storage slots.
- Use Python for editable assembly definitions. Golf JS can inspect imported assembly occurrences.
  Check generated signatures for arrays versus typed lists. Match placement references by value
  with `golf.same_occurrence(a, b)` in Golf JS and `sameOccurrence(a, b)` in Cinema.
- Keep saved revisions intact for inspection, rendering, picking and analysis. Give builders
  independent editable loads. Freeze nested targets and placement aliases in analyses.
  For temporary edits fork each assembly along the path and then the target part.
- Use `golf pick` selections for saved geometry. Validate the fingerprint, definition and
  occurrence before resolving a stable ID. Keep the assembly-local path for Python. A name
  or volatile record key cannot identify a saved selection.
- Cinema selections belong to a viewer. Use `viewer.selectionFromHit(hit)` and `viewer.inspect`
  for a current pick. Re-pick after a geometry or tree commit. Keep the occurrence reference
  separate from the definition's entity handle. Never pass a display ID as a tracking ID.
- Keep the [CAD reference](../../../golf_live/plugins/design-once/skills/golf-cad/reference/api.md)
  and [viewer reference](../../../golf_live/plugins/design-once/skills/golf-pages/reference/cinema-api.md)
  aligned with examples and the agent guide.

## Builder return values

Use two module-level dataclasses in generated projects and examples. Return the part alongside a
separate features dataclass, even for a single useful handle. That gives the next edit an obvious
place to add selections without changing how callers find them. Define shared dataclasses in
importable modules under `src/` with valid Python names. Keep their import paths available while
snapshots depend on them. Snapshots save values and rely on the current class definitions.

```python
from dataclasses import dataclass

import golf_py as g


@dataclass
class BracketFeatures:
    mounting_face: g.Face
    top_face: g.Face
    walls: list[g.Face]


@dataclass
class Bracket:
    part: g.Part
    features: BracketFeatures


def build() -> Bracket:
    part = g.Part.empty()
    profile = g.Sketch.rectangle(part, 40, 20)
    (blank,) = profile.extrude(part, 4).regions()
    (mounting_face,) = blank.start_faces()
    (top_face,) = blank.end_faces()
    return Bracket(part, BracketFeatures(mounting_face, top_face, blank.walls()))
```

Capture handles when the operation returns them. Name them for their engineering role so a later
analysis can call `bracket.features.mounting_face.area(bracket.part)`. Nest related selections,
such as the faces of each mounting hole, when that makes the next edit easier to express.

Keep the operation's role-specific handles when you know their purpose. An extrusion groups its
bodies and cap or wall handles in `regions()`. A Boolean returns `tool_faces()` and
`intersection_edges()` where it identifies them. For other topology affected by the edit, read its
`changes()`. A `Changes` value groups the created, modified, removed and unresolved handles by
kind. Read `continuations()` to map each affected input handle to its current successors. Save the
original handles alongside named selections when a later stage needs to resolve the groups
separately.

Choose handles useful for editing, analysis or presentation. Compute measurements from the
supplied part when needed. The builder already knows which faces form each feature. Use recognition
for imported geometry where that construction knowledge is missing.

Use `part.measure([face_a, face_b])` to relate selections from one part. Use `assembly.measure`
with explicit occurrence references when placement matters. The module-level `measure` takes
inputs that supply their parts and transforms for the call. A report records historical
measurements and witness handles. Measure the edited part again for current values.

## Builders, modifiers and analyses

Give each stage its own file. Declare reusable builders and modifiers as named models in
`pyproject.toml`. Connect them with `inputs` so Golf passes saved results as function arguments.
Keep local helpers in ordinary Python.

- A builder constructs or imports geometry. Change the owning builder for routine edits such as a
  new fillet radius. To compare revisions, snapshot the accepted target before rebuilding.
- A modifier takes a model and returns a model. Use one for imported geometry, optional features
  or a design alternative. Avoid a chain of modifiers that records successive user requests.
- An analysis takes one or more models and returns a report. A comparison takes both revisions.
  Keep intersections and differences used only for presentation in the analysis.

### Modifier results

A modifier normally edits the loaded `model.part` in place. Golf gives it an independent editable
copy. This keeps inherited handles bound through the next save. Fork when both versions need to
coexist in memory. Resolve each inherited handle on the fork and store the resulting handles in
its features. A split can give several matches and a deletion gives none. Update the feature
record once so each consumer knows what remains.

Keep the input type while its feature names still describe the result. For an addition, group the
new handles in a small dataclass alongside the existing features. For example, a modifier can
return this extension of `Bracket` after adding a rib:

```python
@dataclass
class ReinforcementFeatures:
    outer_face: g.Face
    walls: list[g.Face]


@dataclass
class ReinforcedBracket(Bracket):
    reinforcement: ReinforcementFeatures
```

The result has one edited `part`, the original `features` and the new `reinforcement`.
If major cuts or a redesign remove the
features that defined the original type, define a fresh result and feature dataclass around the
surviving geometry.

## Mirror the assembly tree

Give each part or very small subassembly its own builder file. Combine components in stages.
For a carriage with four identical roller assemblies, use one roller assembly definition.

```text
src/
  machine.py
  frame.py
  motor.py
  carriage/
    carriage.py
    mounting_plate.py
    roller/
      roller_assembly.py
      roller.py
      axle.py
```

Declare independently buildable components as named model targets. Let Golf supply their results
through `inputs`. Editing `axle.py` then rebuilds the axle and its consumers on demand. Build each
component in local coordinates. Its parent supplies the placement transforms.

Declare the dependencies in `pyproject.toml`.

```toml
[tool.golf.models.roller]
entry = "carriage.roller.roller:build"

[tool.golf.models.axle]
entry = "carriage.roller.axle:build"

[tool.golf.models.roller_module]
entry = "carriage.roller.roller_assembly:build"
inputs = { roller = "roller", axle = "axle" }

[tool.golf.models.carriage]
entry = "carriage.carriage:build"
inputs = { module = "roller_module" }
```

Return the assembly, a matching tree of feature dataclasses and named references to the actual
placements returned by `place`. In `carriage/roller/roller_assembly.py` the roller and axle
share an axis.

```python
from dataclasses import dataclass

import golf_py as g
from carriage.roller.axle import Axle, AxleFeatures
from carriage.roller.roller import Roller, RollerFeatures


@dataclass
class RollerAssemblyFeatures:
    roller: RollerFeatures
    axle: AxleFeatures


@dataclass
class RollerAssembly:
    assembly: g.Assembly
    features: RollerAssemblyFeatures
    roller: g.Placement
    axle: g.Placement


def build(roller: Roller, axle: Axle) -> RollerAssembly:
    assembly = g.Assembly("roller")
    wheel = assembly.place(roller.part, "roller")
    shaft = assembly.place(axle.part, "axle")
    features = RollerAssemblyFeatures(roller.features, axle.features)
    return RollerAssembly(assembly, features, roller=wheel, axle=shaft)
```

In `carriage/carriage.py`, keep the module's features and named placements once.
This example shows just the rollers.

```python
from dataclasses import dataclass

import golf_py as g
from carriage.roller.roller_assembly import RollerAssembly, RollerAssemblyFeatures


@dataclass
class CarriageFeatures:
    module: RollerAssemblyFeatures


@dataclass
class Carriage:
    assembly: g.Assembly
    features: CarriageFeatures
    rollers: list[g.Placement]
    axle: g.Placement


def build(module: RollerAssembly) -> Carriage:
    assembly = g.Assembly("carriage")
    rollers = [
        assembly.place(module.assembly, f"roller_{i}", g.Location.translation(60 * i, 0, 0))
        for i in range(4)
    ]
    return Carriage(assembly, CarriageFeatures(module.features), rollers, module.axle)
```

Use `carriage.axle.target` with `carriage.features.module.axle` for the shared axle. Keep
geometry out of feature records. The module is already reachable from each roller placement.
Use `iter_unique_parts()` for checks on each definition and `iter_placed_parts()` for checks
in position.

Save `occurrence.occurrence_ref` to identify a particular placement, including through reused
modules. It carries only the root and placement identities. Resolve it with
`assembly.resolve_occurrence(ref)` on the assembly you intend to measure or edit. Resolve a
separate geometry handle against the returned part and respect its body selection. The
occurrence reference survives reordering, placement transforms, saves and assembly forks.

Keep the features and the part they describe together through the same model input. A separately
loaded axle and the axle inside a loaded carriage have different histories, even if they share a
builder. If a stage combines them, resolve the handles on the intended target and store those
results. A features-only input cannot automatically bind to a separate load.

## Editing components in assemblies (provisional)

These are starting points for project layout. Refine them as real projects reveal the cost of
loading assemblies, storing intermediate results and maintaining extraction files. Avoid building
a mandatory sequence of stages into the API.

- For a lasting design change, usually edit the component's builder. To try options or tune a
  subassembly, give the alternative its own modifier target even when the original has a builder.
  Feed it the existing component target and compare both versions before adopting the change.
- For a large imported or monolithic assembly, give each component under active development a
  separate extraction file and cached model target. Return only the local part or subassembly and
  its features. Repeated modifier runs can then load just that component. Keep the extraction as
  the baseline for a component comparison. SolidWorks, Solid Edge and NX imports can read companion
  files and rerun with their consumers. For a fixed baseline run `golf snapshot original --as base`
  and bind the extraction input to `"snapshot:base"`.
- If work spreads across an import, consider adding extraction files in stages until the project
  mirrors the assembly tree. Share one extraction across repeated uses of a definition.

For example, declare these dependencies in `pyproject.toml`:

```text
original → extract/axle.py → modify/axle.py
original + modified axle → reassemble.py
extracted axle + modified axle → analysis/axle.py
reassembled machine → analysis/clearance.py
```

Reassemble by replacing the intended placement targets and updating their feature records.
Preserve placement transforms. For an unrelated replacement, clear `placement.bodies` before
assigning the new target, then select bodies from the replacement if needed.
For a change to one occurrence, fork each shared ancestor on its
path and update named placement references to the new children. For a change to every use, check
that all intended placements share the replacement definition.

## Checks

- Verify the same PR teaches the new API wherever agents use it. Check both the default builder and
  the STEP importer, including generated analyses and tests.
- Keep a handle and a result group, drop the part, and assert a Python weak reference expires.
- Save a selection alone, then with an edited fork. Count stored definitions.
  Expect zero for the selection alone and one for the returned fork. Check the original handle
  still resolves on the fork.
- Place one definition twice. Retarget one placement, then remove the other. Check sharing,
  collection of the former target and the selectors after a round trip.

See [the modelling contract](../../../golf/crates/golf_modelling_api/CONTRACT.md).
Run the affected checks in `oss//bindings/python/golf_py:test-smoke` and
`oss//golf_live/worker:test-worker`.
