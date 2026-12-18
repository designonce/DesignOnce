# Cinema JS in a page

- [Parts and faces](#parts-and-faces)
- [Controls and bindings](#controls-and-bindings)
- [Curve styles](#curve-styles)
- [Section views, notes and measurements](#section-views-notes-and-measurements)
- [Switching between models](#switching-between-models)
- [A separate page kernel](#a-separate-page-kernel)
- [Camera](#camera)
- [Showing faces inside a part](#showing-faces-inside-a-part)
- [Own shapes](#own-shapes)
- [Rules](#rules)

These are the viewer calls for parts, faces, sections, notes, measurements, picking, cameras and
overlays. For a session page, first use [the feed-backed viewer](feed-and-components.md):
`loadViewer({stage, message, feed})` creates a presenter backed by `feed.model(version)` and
`feed.extras(result)`. Subscribe to feed changes to show new versions; reset the viewer when the
feed's generation changes. The `bundle.json` path below is for a **static folder** made with
`golf bundle` (or a review/spin starter). `.golf/pages/shared/page.js` uses:

```js
import { createViewer, SectionCap, sameOccurrence } from './cinema.js';
const viewer = createViewer(document.querySelector('#stage'), { theme: 'auto' });
const { model: saved } = await (await fetch('./bundle.json')).json();
const model = await viewer.load(saved.path);
const [plate] = model.findAll('bodyB');
if (!plate) throw new Error('Expected a placed body named bodyB');
```

`openProjectViewer` loads split `.golf-index` models on every host. A custom page calling
`viewer.load` directly on a `.golf-index` path passes
`{ parts: (sha, opts) => feed.partBlob(sha, opts) }` (with optional `signal` and `progress`).

Model files supply part, body and face colours. Page styles override them; `style(null)` restores
file colours. Use `createViewer(element, { modelColours: false })` to draw files in grey instead.

## Saved selections and image pixels

Use `const frame = await viewer.captureFrame()` after moving the camera. Read `frame.image` as a PNG
Blob. Use integer pixels in that original image, from zero at the top left. For a cropped preview,
undo the preview scale and add the crop origin before rounding down. Cinema samples pixel centres.
Capture again after changing the camera, model, selection, styles, sections or viewport.

`frame.pick(x, y)` returns the front face or an empty array. Pass `{all: true}` for all crossings in
depth order, `{kind: 'edge'}` or `{kind: 'vertex'}` to snap within six pixels, or `{radius: 8}` to
collect visible hits in a disc. `frame.pickBox(left, top, right, bottom)` excludes the right and
bottom edges. `await frame.preview(hits)` tints the projected entities, including hidden portions.
The legend gives kind, instance, ID, colour and depth. A through pick includes a separate detail for
each of the first twelve crossings. Use `viewer.pickAt(event)` for pointer events.

In `golf explore`, pass `{record: false}` to either pick method to probe without posting to history.
Call `await window.golf.flush()` after recording the chosen picks. The stage uses
`viewer.setExploration(views, hits)` to draw camera and query overlays with resolved selections.
Pass two empty arrays to clear them. These overlays leave the user's camera and selection alone.

Use `viewer.select(hit)` and `await viewer.inspect(hit, otherHit)` on current hits. Omit the second
argument for one entity. `hit.point` and `hit.normal` follow display moves. `hit.authoredPoint` and
`hit.authoredNormal` retain the original placement used for measurement. A normal may be absent. Use
`instance.faces(hit.id)` when a face has an ID. OBJ files and file-local views without tracking
metadata expose no IDs. Select their original hits directly. With a saved catalog entry, pass
`saved: {model: alias, fingerprint}` to `viewer.load`. Pass the entire `hit.selection` to
`model.resolveSelection` to validate a saved pick without moving the view. After a change, load the
new saved revision before exporting selections again. A standalone file or direct import has no
saved context. Keep local IDs with that model and load. Never infer a saved ID from an instance name
or row number.

## Parts and faces

For a pointer hit, use the actual hit object from the viewer. A copied object loses the viewer's
revision check. A geometry or tree commit invalidates earlier hits and their selections.

```js
viewer.on('pick', ({ hits }) => {
  const hit = hits.find(h => h.model === model.name && h.kind === 'face');
  if (!hit) return;
  const face = viewer.selectionFromHit(hit);
  viewer.select(face);
  if (hit.occurrenceRef) {
    const owners = model.resolveOccurrence(hit.occurrenceRef);
    console.log(owners.map(owner => owner.path));
  }
});
```

Use `await viewer.inspect(face)` for a current selection. For a ray in model space use
`viewer.pickRay(origin, direction)`. Transfer hits can carry an `occurrenceRef` before the kernel
loads. Compare two references with `sameOccurrence(a, b)`. A reference identifies a placement, which
can have several rendered owners. It does not select a face on its own. For a known record, take
`faceId` from the current instance or matching inspection. Verify the instance and ID again after
changes. A Python `stable_id()` is not a display ID.

| Call                                                                                                 | Gives                                                                                                                  |
| ---------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------- |
| `model.find('Mounting Plate')`                                                                       | The instance or node of that name; `findAll(name)` gives every match                                                   |
| `model.partUses(row)`                                                                                | Placements of split-index row `row` in leaf order as `{ matrix, instances }` (`undefined` for whole transfer models)   |
| `instance.group`                                                                                     | The group that contains the part                                                                                       |
| `instance.faceIds`                                                                                   | The face IDs drawn on this instance in this version                                                                    |
| `instance.centre()`, `instance.centre(faceId)`                                                       | The middle of the part, or of one face, placed in the model, CAD mm                                                    |
| `instance.bounds()`                                                                                  | `{min, max}` of the part, placed                                                                                       |
| `instance.faces([faceId])`                                                                           | A selection, for `inspect` and `style`                                                                                 |
| `selection.style({ color: '#d64541' })`                                                              | Colours those faces; `style(null)` clears it                                                                           |
| `ownStyles(selection, ['color'])`                                                                    | The options set on each face itself, for `restoreOwnStyles` to put back                                                |
| `restoreOwnStyles(saved, { color: '#2f74e0' })`                                                      | Puts back faces still in the colour you set; `NotFound` once removed                                                   |
| `instance.style({ visible: false, pickable: 'hidden' })`                                             | Hides it but keeps its clicks, to draw something else in its place                                                     |
| `selection.style({ side: 'double' })`                                                                | Draws those faces seen from either side; the others keep the part's side                                               |
| `instance.groups`                                                                                    | Every group the part is in, the outermost first, such as a STEP file's                                                 |
| `instance.body`                                                                                      | Shared body index in this transfer, when available                                                                     |
| `viewer.tree.state`                                                                                  | `selected` (primary target), `selection` (all tree targets), and explicitly hidden targets                             |
| `viewer.tree.select({ model: model.name, path: plate.path })`                                        | Highlights an occurrence without changing face selection; `{add: true}` toggles it, `{range: targets}` selects a range |
| `viewer.tree.hide({ model: model.name }, true)`                                                      | Hides the model and its descendants in the tree, without editing its style                                             |
| `viewer.tree.isolate({ model: model.name, path: plate.path })`                                       | Shows only that target; `isolate(null)` shows every listed row again                                                   |
| `viewer.tree.setMarks('mine', new Map([[treeKey(target), [{ kind: 'changed', text: 'changed' }]]]))` | Marks rows; a parent shows its children's kinds too; `null` removes them                                               |
| `node.hidden = true`                                                                                 | Hides this node and its descendants                                                                                    |
| `node.shown = true`                                                                                  | Draws it and all under it over any style, unless it is also `hidden`                                                   |

`viewer.setDisplayLayer(name, [{ target: modelOrNode, style: { color?, outline?, faceOpacity?, edgeOpacity?, hidden?, transform? } }], { capture?: boolean })`
sets a temporary appearance. `transform`, 16 numbers in column order, moves the target in world
space while the layer is present, for drawing and picking. It must be rigid: no scale, shear or
reflection. Layers appear in captures by default; `{ capture: false }` excludes one, as the tree
highlight does. Clear it with `viewer.setDisplayLayer(name, null)`; it never changes node visibility
or styles, and restoring the layer returns to the user's own appearance. Targets must be current
handles. A style's `depthMode` draws a model or part `'overlay'` (over everything), `'xray'`
(through everything) or `'underlay'` (under everything: only its nearest faces and the edges in
front of them show, at its opacity, edges too, and every other model draws over it, as golf live's
stage draws a part that is out of date). `viewer.revisionRegionState` is a copy of the slider's
badge settings; `viewer.setRevisionRegion('added' | 'removed' | 'common', on)` changes one.
`viewer.revisionsShown` is the slider's Compare toggle; `viewer.setRevisionsShown(on)` turns the
comparison off, which leaves visibility to the tree, or on again.

`viewer.revisions({ stops, pairs, position?, moves? })` takes source objects at each stop. A stop's
optional `base: { model, path }` supplies the colour for its regions. Without `base`, each region
uses its own instance's effective colour. `moves: [{ object, transform }]` moves objects in world
space at every slider position while comparison is shown and not suspended, including objects used
as regions. A Node move replaces its Model's move for that Node, rather than composing with it. The
initial camera fit uses moved bounds. Turn Compare off to see each object in its own pose. The
slider replaces layers named `revisions` and `revision-moves`, so do not use those names for a
caller's layers. Reference gizmos, attached references, inspect and combine use authored placements,
not display-layer moves.

The assembly tree appears by default, including report overlays under Reports. Its eyes hide a
model, transfer group or occurrence; children of a hidden parent are dimmed, but only explicit hides
appear in `viewer.tree.state.hidden`. Click a row to highlight it; Ctrl/Cmd-click toggles a row,
Shift-click selects a range of visible rows, and Escape clears the tree selection, not face
selection. The shared page record carries only the primary tree target; local `state.selection` has
every selected target. `viewer.on('treechange', ({state}) => ...)` reports selection and explicit
hides. A target uses the viewer's runtime model name and an optional occurrence `path`. A replaced
model invalidates stale targets. Each row has an isolate button (or the `I` key) that hides
everything else, and draws the marks pages give it with `setMarks` as
`.golf-assembly-mark[data-mark=kind]`; style the kinds in the page. `treeKey` comes from
`./cinema.js`. `viewer.tree.setModelInfo(name, { label, parent: savedModel.name })` lists a model
under another model's row, as golf live's stage lists the parts a running build adds.

`viewer.select(face)` replaces selections in all groups. Use
`viewer.select(face, { group: 'green', add: true })` to keep other selections. This does not change
`viewer.selectionGroup`. `viewer.select(null)` clears all groups. `viewer.selectionGroups` lists
orange, green and blue, including empty groups. `viewer.selectionGroupOf(face)` finds a selected
face's group. Pointer clicks replace only the active group.
`viewer.on('selectionchange', event => ...)` reports `selection`, `group` and `groups`.
`viewer.on('pick', event => ...)` and `viewer.on('hover', event => ...)` report typed hit arrays.
`viewer.hovered` returns a hit with a copied point. Subscribed hover works while the reference tool
is active. Faces highlight by default.

Set `highlightColors` for hover and box previews and `selectedColors` for selected geometry,
including caps and outlines. Both accept group overrides like `{ orange: '#ffd000' }`. Use
`viewer.set({ groupDots: false })` hides the group buttons while keeping programmatic selection
available. `cursor: false` hides the pointer. The Section button opens no panel: its gizmo uses the
plane reference's arrow and X/Y rotation rings, with Ctrl (Cmd on macOS) snapping at 15°. Its plane
fades out away from the cross-section; `sectionPlane: false` draws the cut without it. Use
`viewer.settings.spin` and `viewer.on('spinchange', ({ spin }) => ...)` to keep a custom spin button
in sync when camera input stops rotation.

Add a reference with `viewer.addReference({ kind: 'point', model, at: [1, 2, 3] })`. The `model` is
a shown `Model` or its name. The returned handle has `name`, `kind`, `model`, `removed`, detached
`options`, `set(patch)` and `remove()`. A patch can change the point's coordinates or group, but
cannot change its name, kind or owner. Use `viewer.references` for a read-only snapshot of handles.
Subscribe with `viewer.on('referencechange', event => ...)` for `add`, `update` and `remove`
changes. Do not call collection methods on `viewer.references`. Use `viewer.referenceTool.on` to
turn placement on or off. It uses the same state as the wheel button. Turning it off clears held
modes and pending placement, but keeps placed references. There is no `referenceTool.toggles`
property. The outer ring offers Point, Axis and Plane; `viewer.referenceTool.kind` has the same
choice. Each activation starts at Point. The choice stays until the tool closes. Shift chains
points; Axis and Plane ignore Shift. Ctrl/Meta snaps any kind. Escape clears a chain without
changing the choice. Axis and plane are not binding modes; Alt remains available for box selection.

An `on: { path, id }` attachment must name a face in the current model. After a committed rebuild,
only transfer history that proves the same face, occurrence and body keeps an attached reference. A
kernel rebuild without this proof removes it. A rebuild also removes references without a face
attachment and lines whose endpoints were removed. Removing the model removes all its references
from every viewer that shows it. Removed handles keep their options but cannot change them.
`modelvisibilitychange` carries `{ model, paths, revision }` when a stored model or node `hidden` or
`shown` value changes, or an attached occurrence changes effective visibility through styles. The
revision increases for each event; `paths` contains changed node paths (`''` for the model). Sharing
rechecks that occurrence and the handle's owner. The format 6 record contains only plain option data
and current artifact identity, not wrappers or owner tokens. Hidden, stale or mismatched attachments
are counted as unsupported.

`instance.part` gives an editable fork. `model.instancesOf(part)` and `model.replace(part, edited)`
look for definitions shown from that stream. If none match, a getter fork selects its source. It
keeps this association when a transfer change updates the definition. If several match, an exact
`part_key()` and the part name, when set, must identify one definition. For an ambiguous part, pass
one of the definition names listed in the error as a string.

## Controls and bindings

Use `viewer.bindings.mouseButtons = { MIDDLE: 'pan' }` to replace one mouse slot.
`viewer.bindings.reset()` restores the default bindings. For an atomic change, call
`viewer.set({ bindings: { mouseButtons: { MIDDLE: 'pan' } } })` with any other options. Invalid
entries leave the options, camera and pending gesture unchanged.

`mouseButtons` and `keys` are checked maps. Whole-map assignments merge the supplied slots; a slot
write replaces only that slot. String actions such as `'pan'` are not Three.js numeric mouse enums.
A binding's omitted modifiers mean false; use `'ignore'` for either key state. Read
`viewer.bindings.effectiveBindings` for the frozen resolved entries and their IDs. A successful
write cancels active gestures and holds and refreshes applicable control hints. `viewer.dispose()`
releases the binding facade; later writes fail. Use `viewer.addHint` for page-owned lines, and
remove a hint when its action is unavailable. The page claims copy with
`viewer.onAction('copySelection', () => boolean)`, not a canvas clipboard handler.

The reference tool uses the chosen kind and resolved chain and snap bindings for preview and
placement. While its outer ring is shown, reference badges sit below the ring. Hiding an attached
occurrence keeps its handle, but removes its drawing and gizmo. See
[selection sharing](feed-and-components.md#selection-sharing) for current-owner checks before
copying a reference.

## Curve styles

Use `instance.faces(faceId).style({ borderCurves: true })` to target a face's real CAD boundary
edges and its contour. The contour is the surface's outline as seen from the camera. It is drawn
where no real CAD edge bounds the surface and is separate from CAD edges. A model, node or instance
can pass this style to every face. `borderCurves: false` on a face cancels the inherited style.
Selection still targets that face's contour. A face fill colour, an instance `outline` and a style
on one CAD edge do not enable contours. Default CAD edges remain visible when `borderCurves` is
false.

Use `instance.faces(faceId).style({ borderCurves: true, curveShape: 'tube', tubeRadius: 0.5 })` to
request a tube for real CAD boundary curves. `tubeRadius` is a positive radius in model millimetres.
A child can inherit a radius. If you set the shape in a separate call, set the radius first. Invalid
radius and shape writes do not change the target. `strokeWidth` remains a CSS-pixel width for line
curves. Generated contours remain screen-width lines, not model-space tubes.
`viewer.setOverlay(name, [{ type: 'tube', ... }])` instead draws independent user-supplied geometry.
The contour follows the camera as full-width line geometry in shaded surfaces. View-wide wireframe
(`viewer.setEdgeDisplay('wireframe')`) also draws every face's contour, including unstyled curved
faces, and all CAD edges, including tangent edges, in the theme's edge colour. Returning to visible
edges restores the authored contour styles. It uses the CAD curve renderer's clipping, hidden pass
and front-depth previews. A visible contour picks its host face; surfaces in front block ordinary
picks. Edges-only and computed looks omit contours. Edges-only fills the face with the stage
background colour. Depth-map uses a colour gradient across the shown depth range. Scene-normal uses
scene axes matching the view cube and stays fixed as the camera moves. Thickness colours only the
first volume along the view ray, from its visible front face or section cap to its first exit in the
same solid, including a cap. Later volumes do not show through. Open sheets without their own back
face are grey. The automatic range runs from zero to the largest first-volume thickness visible. The
existing `{ min, max }` range and `computedMaterialColors` still apply. CAD edges remain visible
over the look. Styled face bounds and directly styled CAD edges draw tubes without selection or
hover. These tubes follow instance transforms and section cuts. Their flat caps and straight joins
preserve the sampled CAD segments. Removing the style restores thin lines.

## Section views, notes and measurements

A section view clips the picture and caps solids. A solid with missing mesh faces can still have a
cap if every mesh opening is entirely on that plane's cut-away side. An opening on or across the
plane prevents a cap. Drawing and picking check this per instance as the plane or instance moves.
Sheets and open shells never get caps. Hovering or clicking a visible cap highlights or selects that
instance's cap instead of faces behind it; Shift/Ctrl clicks work like face selection. The reference
tool can place a point on the cap or an axis/plane along its normal. Cap references have no face
attachment, so a model rebuild removes them. The measure tool selects caps, but the CAD face
inspector cannot measure a cap as a face. To select one from page code, pass
`new SectionCap(section, instance)` to `viewer.select`. It follows the plane as it moves. Selection
and group lookup both require an active section and instance from that viewer.

For a label with a shoulder line, use
`viewer.annotate({ kind: 'leader', point: plate.centre(), content: 'Plate' })`. Omit `position` to
lay out visible leaders together, or set the shoulder in CSS pixels with `position: { x, y }`. For a
custom canvas use `layoutLeaders` from Cinema with measured text sizes. Its placement key is only a
hint for the next layout.

The example uses two face IDs from the current plate.

To show the model as `golf render` drew it, pass the render's arguments to
`applyRender(viewer, model, request)`: it sets the sections, hidden and faint parts, highlights,
part styles and hidden edges (`viewer.hiddenEdges`). `renderCamera(viewer, model, request, view)`
gives its camera. The returned scene's `clear()` puts back what the page had before.

```js
const section = viewer.addSection({ plane: [0, 1, 0, 16.5] }); // keep where n·p >= d, CAD mm; capped
section.remove();                                              // show the whole model again
const note = viewer.annotate({
  point: plate.centre(faceId),  // a model point; the note's line follows it as the camera moves
  title: 'Datum',
  content: 'Locates the Z extrusion',  // text, or an element
  closable: true,
});
note.setPoint(plate.centre());
note.dispose();

const { values } = await viewer.inspect(plate.faces(faceId), plate.faces(otherFaceId));
```

`viewer.addSection({ name: 'cut-a', plane: [0, 0, 1, 2] })` gives a section with an optional unique
name. `section.name` cannot change; `section.set({ plane: [0, 0, 1, 3] })` changes its plane.
`section.plane` is a copy with a unit normal, and `section.options` is a detached snapshot of its
drawing settings. `viewer.sections` lists the sections made with `addSection`, not the unnamed plane
from `setSection`. The viewer emits `sectionchange` with
`{ section, change: 'add' | 'update' | 'remove', final }`. Code changes, adds and removals have
`final: true`. Handle drag steps have `final: false`, followed by one `final: true` update on
release. Cancelling a moved handle restores its plane and emits one final update; cancelling an
unmoved handle emits none. `section.set(patch)` and `section.options` cannot rename a section.

| Section option                 | Default and meaning                                                                               |
| ------------------------------ | ------------------------------------------------------------------------------------------------- |
| `plane`                        | Required finite `[nx, ny, nz, d]`, nonzero normal; normalized on input; keeps `n·p >= d`          |
| `name`                         | Optional unique nonempty name; `user` belongs to the toolbar                                      |
| `models`                       | `null`: all models; otherwise viewer model names                                                  |
| `color`                        | `'#7d8f9c'` cap on eligible solids; `'part'` uses instance body colours; `null` disables caps     |
| `edges`                        | `'cut'`; `'keep'` leaves CAD edges whole                                                          |
| `outline`                      | Edge colour at 1.5 CSS px; colour or `{color, width}`; `null` disables it                         |
| `show`                         | `false`; draws a translucent blue plane fading outward from the cross-section when true           |
| `handle`                       | `false`; `true` draws a normal arrow and X/Y rotation rings                                       |
| `sliceOnly`                    | `false`; true hides the model surfaces and edges, leaving the section                             |
| `hatch`                        | `false`; diagonal cap marks                                                                       |
| `capMetalness`, `capRoughness` | `0.16`, `0.7`; each from 0 to 1                                                                   |
| `union`                        | `false`; a point must satisfy every ordinary section and at least one union section, if any apply |
| `ghost`                        | `false`; draws the removed portion faintly, without highlights                                    |

While a section is active, model surfaces show darker interior back faces even when an open body
cannot be capped. Wireframe keeps section outlines in the theme's edge colour without filling caps;
turning off wireframe restores caps and the authored face sides. The drawn plane is flat and visible
from either side, strongest over the cross-section and fading smoothly outward within the plane over
20% of the cut models' bounds diagonal. It becomes fully transparent without a hard edge. Surfaces
in front hide it normally. It draws beneath opaque caps, leaving their colours unchanged, and
remains visible in wireframe. Its handles and cut outlines remain visible and usable.

The Section toolbar button toggles one `user` plane. It starts at Z through the shown-model bounds
centre with `show:true`, `handle:true`, `color:'part'`, `hatch:false`, `ghost:false`; without usable
bounds it stays off. Turning it off remembers its plane and options until reload.
`viewer.userSectionState` is a detached `{plane, on}` snapshot or `null` before first use, including
the last plane while off. Removing a named `user` through code also preserves that memory.

There is no Section dialog: drag the normal arrow to move the plane and the X/Y rings to rotate it
around its pivot. Hold Ctrl (Cmd on macOS) for 15° rotation snapping. The toolbar also works on
offline bundle pages without selection sharing or copying. A feed-backed page shares a required
`sections` list: `{name, plane: [nx, ny, nz, d], by: 'user' | 'agent', on: boolean}`. It includes
the remembered `user` plane even when off and active `presenter.sections` owned by the agent, but
not page-made or feature cuts. Final section changes publish a record even without selected faces.
Copy selection includes readable section lines (name, owner, on/off and plane) and the full format 6
record. See [selection sharing](feed-and-components.md#selection-sharing) for limits and delivery.

- `report.items` and `report.pairs` in the inspect result carry measurements with `field`, `value`,
  `unit`, `status` and `error`. Use their units when labelling values. The measure tool draws
  cylinder and circle radius/diameter rings perpendicular to their reported axes at the selected
  face's centre height (or witness height). Torus major radius uses its axis; minor radius needs a
  point away from the axis to locate the tube, otherwise it shows a value without a ring.
- `inspect` gives golf's measurements of one selection or instance, or between two, by name in
  `values`. Golf prepares the viewer and matching kernel; publish exactly the files
  `golf page prepare` returned. Measurements work on artifacts and Sites. The worker reads each
  transfer as it is drawn (`preloadKernel`, on by default), so the first measurement does not wait
  for it. Keep the run's measurement visible if browser inspection fails.
- The reader can measure too: the viewer's measure tool is on by default
  (`viewer.set({ measure: false })` turns it off). When active, it owns canvas clicks before
  reference placement or selection, even if the click misses a face. It then updates the same shared
  selection, colours, hover and outlines as select mode: an unmodified click retains up to two
  selected entities in the active group, dropping the older one on a third click. Shift-click and
  box drag keep their normal selection behaviour; an empty click clears that group. Escape closes it
  first, including when a measurement result has focus. Escape cancels a box or dismisses a
  reference gizmo before clearing selection. Unclaimed canvas presses keep page text selection and
  the native context menu.

`createPresenter(viewer, { model: version => url })` is the **offline bundle** presenter. It applies
a saved `presentation` with `await presenter.present(presentation, version)`; `presenter.model` and
`presenter.version` identify the accepted model, and `presenter.reset()` clears styles and agent
sections. A failed replacement keeps the previous model. `presenter.sections` lists only named agent
sections still in the viewer, not `user`, feature cuts or sections made by page code. On a feed
page, use the presenter returned by `loadViewer` instead. For an offline custom page, use the
exported `hasPresentationView` and `applyModelDisplay` helpers after a successful presentation:

```js
import { createPresenter, hasPresentationView, applyModelDisplay } from './cinema.js';
const presenter = createPresenter(viewer, { model: () => saved.path });
const explicit = hasPresentationView(presentation);
await presenter.present(presentation, saved.fingerprint, { skipCamera: !explicit });
if (!explicit && presenter.model) {
  if (!applyModelDisplay(viewer, presenter.model)) viewer.camera.fit(presenter.model);
}
```

A stage presentation uses `sections` for explicit cuts:

```js
await presenter.present({
  sections: [
    { name: 'cut-a', plane: [0, 0, 1, 2], handle: true, show: true, hatch: true, union: true },
    { name: 'cut-b', plane: [0, 1, 0, 3], ghost: true, union: true },
  ],
}, saved.fingerprint);
// In a later presentation: sections: [{ name: 'cut-a', remove: true }]
```

Each active entry needs a name and a finite plane with a nonzero normal. Names must be distinct,
nonempty, at most 64 UTF-8 bytes and cannot start with `__`; at most eight entries are accepted.
Removal entries contain only `{name, remove:true}`. Unmentioned agent sections go away on the next
presentation. An absent `user` leaves the toolbar plane unchanged; an active entry named `user`
updates it, and `{name:'user', remove:true}` turns it off while remembering its plane. `models`
limits a cut to shown viewer model names, not CAD part names. The defaults for `handle`, `show`,
`ghost`, `hatch` and `union` are false. `handle:true` draws translation and rotation controls.
`color:'part'` uses each cut instance's body colour for its cap; the default for page-created
sections remains grey. The toolbar's `user` section uses part-coloured caps with Hatch and Ghost
off. `union:true` combines the union planes, while ordinary planes such as `user` still apply.
`show_features` uses a separate internal `feature_section` cut; it does not add to
`presenter.sections` or change `user`. PNG `render` and script display still use `section` and
`section_ghost` for image cuts, not for stage presentations.

`present`'s options: `skipFaces` leaves the faces, `skipCamera` leaves the camera, and
`onCamera(apply)` gets the camera change in place of the presenter making it, to make it later or as
a smooth move (not called with `skipCamera`). `faceColor` colours the presentation's faces and
`title` heads its note.

## Switching between models

- Load each model once and keep it. To switch, set `model.hidden = true` on the others and
  `model.hidden = false` on the one to show: it draws at once, with no new load. A hidden model has
  no box, so `viewer.camera.fit()` and the spin leave it out.
- Both the feed-backed and offline `createPresenter` do this for versions. A presenter keeps the
  last 3 versions shown loaded and hidden; `createPresenter(viewer, { model, keep: 5 })` keeps more.
- `model.remove()` frees a model that will not be shown again.
- The kernel reads a model for `viewer.inspect`, an instance's `info()`, the measure tool, a script,
  and `preloadKernel` (on by default). It also loads STEP and STL files. Drawing a transfer file,
  styles, `hidden`, notes and the camera do not use it.
- If the kernel panics, the call throws an `Error` whose message starts with "golf panicked at", and
  the kernel starts again on its next call. Kernel objects made before the panic then throw an error
  that names a `stale object`: make them again.

## A separate page kernel

Only initialize a page kernel when the page calls the modelling API directly; Cinema's worker does
not expose a page-wide binding. The prepared module keeps its init and base64 source together:

```js
import init, * as golf from './golf_js.js';
await init();

const shaft = golf.Part.cylinder(3, 10);
const sides = shaft.faces().of_kind(shaft, golf.SurfaceKind.Cylinder);
const edit = shaft.thread(sides, 'M6');
const thread = edit.groups()[0].thread();
if (thread) console.log(thread.faces(shaft).to_array().map(face => face.stable_id()));
```

Keep the part separate from the edit result, as in the
[Python API](../../golf-cad/reference/api.md#edit-results). Use named result handles and
`edit.changes()` for the complete change. Check the method signature for typed lists versus arrays.
Compare handles with `a.equals(b)` after resolving both on the same part.

Use Python to edit the saved assembly. In Golf JS, `golf.import_assembly(bytes)` reads an assembly
transfer for queries. Match a placement to a thread report with
`golf.same_occurrence(placed.occurrence_ref(), report.occurrence_ref())`. Read its candidates with
`report.threads().to_array()`. Use explicit input slots when measuring several placements. A page
kernel edit does not update the saved build or the viewer.

This is a separate kernel instance; viewer measurements do not need it. `golf page prepare` supplies
`golf_js.js` at the viewer's version. Do not replace it or add kernel files.

## Camera

```js
viewer.camera.setView('iso');               // front, back, left, right, top, bottom, iso
viewer.camera.set({ position: [300, -400, 250], target: [0, 0, 30] });
viewer.camera.fit(plate);                   // anything with bounds()
viewer.link(other);                         // move two viewers' cameras together
```

Right drag orbits, Shift and right drag rolls, and middle drag pans. On touch, one finger orbits,
two fingers pan, pinch zooms, and twist rolls. Touch gestures are fixed, not configurable through
mouse bindings. Orbit and roll ease with motion smoothing. Pan follows the pointer directly. A left
drag draws a selection box when no camera drag claims it. During a box drag, Alt inverts
`xraySelect`, and Ctrl (or macOS Meta) inverts `inclusiveSelect`. Both holds combine. A key change
updates a stationary box before the next draw, without changing the saved options. A camera press
fixes the pivot before drag recognition. Named-view keys use a 200 ms transition when animation is
enabled; view-cube moves use the configured motion smoothing duration (none: 0 ms, light: 300 ms,
full: 550 ms). Reduced motion makes both immediate. The cube's world-Z directions remain unchanged
when the viewer uses Y-up. Arrow keys turn the camera by 5°. Shift+arrow pans by 0.1 of the viewport
height. `+` or `=` zooms in and `-` zooms out. `0` or Shift+H fits the view. Keys `1`–`6` and
`i`/`I` choose named views. Space toggles spin. Only continuous turn, pan and zoom keys repeat; fit,
views and spin do not. These keys act on the focused canvas. Native Enter and Space activate focused
buttons once.

The cube's Home and Roll buttons dispatch camera actions with widget timing. Its theme button
changes the viewer theme. The edge button cycles visible edges, hidden edges and wireframe.
`viewer.setEdgeDisplay('visible' | 'hidden' | 'wireframe')` sets the same mode; `viewer.edgeDisplay`
reads it. `viewer.setHiddenEdges(on)` still chooses visible or hidden edges. The measure and
reference buttons change tools, not keyboard focus. `viewer.pickAt(event)` gives the same hits under
a pointer event, for a page's own clicks.

`viewer.on('camerachange', fn)` runs `fn` after each camera move. `viewer.on('pick', fn)` runs `fn`
on each click with `hits`, nearest first: each has `instance` (an instance's `path`), `kind`
(`face`, `edge`, `mark` or `vertex`), `id` and `point`.

`viewer.getView()` gives the camera's state, which `viewer.camera.setState(view)` takes back.
`viewer.on('navigationstart', fn)` runs `fn` when the user starts to move the view, never for a move
made by code; a page that moves the camera itself stops then. `viewer.stopNavigation()` ends a
running eased move or spin. `viewer.scan('capture' | 'inspect', targets?)` plays the live page's
scan over the targets and resolves when it ends; `viewer.stopScan()` ends it at once. While it
plays, the viewer shows "Agent Viewing Geometry" (capture, white) or "Agent Inspecting Geometry"
(inspect, blue) at the top centre of the view; `{ label: 'text' }` as a third argument changes the
text and `{ label: false }` shows none. Under reduced motion only the label shows, for 1.5 s.
`viewer.showStatus(text, { color? })` shows `text` in the same place and style until the next call,
for something that lasts longer than a scan; `null` removes it, and a scan's label shows in its
place while the scan plays.

## Showing faces inside a part

To show faces that the part itself hides, such as a bore, draw the part see-through and the faces
solid, seen from either side, as golf's `render` does for highlighted faces:

```js
part.style({ opacity: 0.3 });
part.faces([faceId]).style({ color: '#d64541', opacity: 1, side: 'double' });
```

A tour step's `faces` are drawn this way.

## Own shapes

`viewer.setOverlay(name, shapes)` draws one named group of shapes with the models, in CAD mm with Z
up, and replaces the group of that name; `null` removes it. A shape is a `box` (`min`, `max`), a
`line` (`points`, optional `arrows`), a `tube` (`points`, `radius`), a `polygon` (`points`) or a
`point` (`position`, `diameter`), each with a `style` of `color` and optional `opacity`, `width`,
`dash`, `depth` (`front` draws it over the models) and `lit`.

Labels are also drawn in model millimetres. Arrowheads keep their size on screen as the camera
zooms.

## Rules

- Face ids belong to the run the transfer file is from. Take them from `inspect` on that run, or
  from `instance.faceIds`.
- Wait for `viewer.load` before calling any of these.
