# Cinema JS in a page

- [Parts and faces](#parts-and-faces)
- [Section views, notes and measurements](#section-views-notes-and-measurements)
- [Switching between models](#switching-between-models)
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
import { createViewer } from './cinema.js';
const viewer = createViewer(document.querySelector('#stage'), { theme: 'auto', partsList: false });
const { model: saved } = await (await fetch('./bundle.json')).json();
const model = await viewer.load(saved.path);
const plate = model.find('bodyB');
```

Model files supply part, body and face colours. Page styles override them; `style(null)` restores
file colours. Use `createViewer(element, { modelColours: false })` to draw files in grey instead.

## Parts and faces

| Call                                                 | Gives                                                                     |
| ---------------------------------------------------- | ------------------------------------------------------------------------- |
| `model.find('Mounting Plate')`                       | The instance or node of that name; `findAll(name)` gives every match      |
| `instance.group`                                     | The group that contains the part                                          |
| `instance.faceIds`                                   | The ids of the part's faces, such as `Face(12v4)`, as `inspect` gave them |
| `instance.centre()`, `instance.centre('Face(12v4)')` | The middle of the part, or of one face, placed in the model, CAD mm       |
| `instance.bounds()`                                  | `{min, max}` of the part, placed                                          |
| `instance.faces(['Face(12v4)'])`                     | A selection, for `inspect` and `style`                                    |
| `selection.style({ color: '#d64541' })`              | Colours those faces; `style(null)` clears it                              |
| `selection.style({ side: 'double' })`                | Draws those faces seen from either side; the others keep the part's side  |
| `instance.groups`                                    | Every group the part is in, the outermost first, such as a STEP file's    |
| `instance.body`                                      | Its body in the file: instances with one body are copies of one part      |
| `node.hidden = true`                                 | Hides it and all under it over any style, as an assembly tree's eye does  |
| `node.shown = true`                                  | Draws it and all under it over any style, unless it is also `hidden`      |

`instance.part` gives an editable fork. `model.instancesOf(part)` and `model.replace(part, edited)`
look for definitions shown from that stream. If none match, a getter fork selects its source. It
keeps this association when a transfer change updates the definition. If several match, an exact
`part_key()` and the part name, when set, must identify one definition. For an ambiguous part, pass
one of the definition names listed in the error as a string.

## Section views, notes and measurements

A section view clips the picture and caps closed bodies; the model does not change.

```js
const section = viewer.addSection({ plane: [0, 1, 0, 16.5] }); // keep where n·p >= d, CAD mm; capped
section.remove();                                              // show the whole model again
const note = viewer.annotate({
  point: plate.centre('Face(12v4)'),  // a model point; the note's line follows it as the camera moves
  title: 'Datum',
  content: 'Locates the Z extrusion',  // text, or an element
  closable: true,
});
note.setPoint(plate.centre());
note.dispose();

const { values } = await viewer.inspect(plate.faces(['Face(12v4)']), plate.faces(['Face(3v1)']));
```

- `report.items` and `report.pairs` in the inspect result carry measurements with `field`, `value`,
  `unit`, `status` and `error`. Use their units when labelling values.
- `inspect` gives golf's measurements of one selection or instance, or between two, by name in
  `values`. Golf prepares the viewer and matching kernel; publish exactly the files
  `golf page prepare` returned. Measurements work on artifacts and Sites. The worker reads each
  transfer as it is drawn (`preloadKernel`, on by default), so the first measurement does not wait
  for it. Keep the run's measurement visible if browser inspection fails.
- The reader can measure too: the viewer's measure tool is on by default
  (`viewer.set({ measure: false })` turns it off).

`createPresenter(viewer, { model: version => url })` is the **offline bundle** presenter. It applies
a saved `presentation` with `await presenter.present(presentation, version)`; `presenter.model` and
`presenter.version` identify the accepted model, and `presenter.reset()` clears styles. A failed
replacement keeps the previous model. On a feed page, use the presenter returned by `loadViewer`
instead. For an offline custom page, use the exported `hasPresentationView` and `applyModelDisplay`
helpers after a successful presentation:

```js
import { createPresenter, hasPresentationView, applyModelDisplay } from './cinema.js';
const presenter = createPresenter(viewer, { model: () => saved.path });
const explicit = hasPresentationView(presentation);
await presenter.present(presentation, saved.fingerprint, { skipCamera: !explicit });
if (!explicit && presenter.model) {
  if (!applyModelDisplay(viewer, presenter.model)) viewer.camera.fit(presenter.model);
}
```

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
```

This is a separate kernel instance; viewer measurements do not need it. `golf page prepare` supplies
`golf_js.js` at the viewer's version. Do not replace it or add kernel files.

## Camera

```js
viewer.camera.setView('iso');               // front, back, left, right, top, bottom, iso
viewer.camera.set({ position: [300, -400, 250], target: [0, 0, 30] });
viewer.camera.fit(plate);                   // anything with bounds()
viewer.link(other);                         // move two viewers' cameras together
```

`viewer.pickAt(event)` gives the same hits under a pointer event, for a page's own clicks.

`viewer.on('camerachange', fn)` runs `fn` after each camera move. `viewer.on('pick', fn)` runs `fn`
on each click with `hits`, nearest first: each has `instance` (an instance's `path`), `kind`
(`face`, `edge` or `vertex`), `id` and `point`.

## Showing faces inside a part

To show faces that the part itself hides, such as a bore, draw the part see-through and the faces
solid, seen from either side, as golf's `render` does for highlighted faces:

```js
part.style({ opacity: 0.3 });
part.faces(['Face(12v4)']).style({ color: '#d64541', opacity: 1, side: 'double' });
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
