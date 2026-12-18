// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The public API end to end, in the kernel mode the page names: load, style, pick, inspect, capture,
// a script and its live edit, a second viewer, and linked cameras.

import { createViewer } from '/dist/cinema.js';

const mode = document.body.dataset.kernel;
const check = (ok, what) => {
  if (!ok) {
    throw new Error(`${mode}: ${what}`);
  }
};
const near = (a, b) => [...a].every((v, i) => Math.abs(v - b[i]) < 1e-6);

/** The PNG's pixels. */
const pixels = async (blob) => {
  const image = await createImageBitmap(blob);
  const canvas = new OffscreenCanvas(image.width, image.height);
  const context = canvas.getContext('2d');
  context.drawImage(image, 0, 0);
  return (x, y) => [...context.getImageData(x, y, 1, 1).data.slice(0, 3)];
};
const notWhite = ([r, g, b]) => r < 240 || g < 240 || b < 240;

let viewer;
let other;
try {
  viewer = createViewer(document.getElementById('a'), { kernel: mode });
  const model = await viewer.load('torus_holes.step.b64.txt');
  const plain = await pixels(await viewer.capture());
  // A pixel on the model, along the middle row (a torus has a hole at its centre), away from edges.
  let spot;
  for (let x = 120; x < 280 && !spot; x += 2) {
    if ([-3, 0, 3].every((d) => notWhite(plain(x + d, 150)))) {
      spot = [x, 150];
    }
  }
  check(spot, 'the model is drawn');

  // The face under that pixel.
  const rect = viewer.three.renderer.domElement.getBoundingClientRect();
  const centre = { clientX: rect.left + spot[0], clientY: rect.top + spot[1] };
  const faces = viewer.pickAt(centre).filter((h) => h.kind === 'face');
  check(faces.length >= 2, `${faces.length} faces under ${spot}`);
  const hit = faces[0];
  check(/^Face#\d+@/.test(hit.id) && !hit.selection, 'a STEP import has its own unsaved identity');
  const instance = model.instance(hit.instance);
  instance.faces(hit.id).style({ color: '#ff0000' });
  const red = (await pixels(await viewer.capture()))(spot[0], spot[1]);
  check(red[0] > red[1] + 60 && red[0] > red[2] + 60, `the face is red: ${red}`);

  // A click on that face.
  const picked = new Promise((resolve) => viewer.on('pick', (event) => resolve(event.hits)));
  const canvas = viewer.three.renderer.domElement;
  const options = { ...centre, bubbles: true, button: 0, pointerId: 1 };
  canvas.dispatchEvent(new PointerEvent('pointerdown', { ...options, buttons: 1 }));
  canvas.dispatchEvent(new PointerEvent('pointerup', { ...options, buttons: 0 }));
  const hits = await picked;
  check(hits[0]?.id === hit.id, `the click picks ${hit.id}: ${hits[0]?.id}`);

  const { values } = await viewer.inspect(instance.faces(faces[0].id), instance.faces(faces[1].id));
  check(Number.isFinite(values.minimumDistance), `inspect gives ${JSON.stringify(values)}`);

  // A press that moves the view clears the page's text selection and starts no text drag.
  const note = document.createElement('p');
  note.textContent = 'Some text on the page around the viewer.';
  document.body.append(note);
  getSelection().selectAllChildren(note);
  check(!getSelection().isCollapsed, 'the text is selected');
  canvas.dispatchEvent(new PointerEvent('pointerdown', { ...options, pointerId: 3, buttons: 1 }));
  check(getSelection().rangeCount === 0, 'a press on the view clears the selection');
  const press = new MouseEvent('mousedown', {
    ...centre,
    bubbles: true,
    cancelable: true,
    button: 0,
  });
  check(!canvas.dispatchEvent(press), "the press's text selection and drag are cancelled");
  canvas.dispatchEvent(new PointerEvent('pointerup', { ...options, pointerId: 3, buttons: 0 }));
  note.remove();

  // The view cube's measure tool: a click on the face lists golf's values for it.
  const measure = document.querySelector('#a button[aria-label="Measure surfaces"]');
  check(measure, 'the view cube has the measure tool');
  measure.click();
  canvas.dispatchEvent(new PointerEvent('pointerdown', { ...options, pointerId: 2, buttons: 1 }));
  canvas.dispatchEvent(new PointerEvent('pointerup', { ...options, pointerId: 2, buttons: 0 }));
  const rows = () => document.querySelectorAll('#a .golf-inspection-row[data-field="Area"]');
  for (let i = 0; i < 100 && rows().length === 0; i += 1) {
    await new Promise((resolve) => setTimeout(resolve, 50));
  }
  const status = document.querySelector('#a .golf-measurement-status')?.textContent;
  check(rows().length === 1, `the tool measures the face's area: ${status}`);
  measure.click();
  const png = await viewer.capture({ width: 320, height: 200 });
  check(png.type === 'image/png' && png.size > 0, 'capture gives a PNG');
  const photo = viewer.camera.clone();
  photo.projection = 'perspective';
  photo.fov = 55;
  photo.position = [0, -160, 40];
  photo.setViewOffset(640, 400, 32, 16, 320, 200);
  const single = await createImageBitmap(
    await viewer.capture({ camera: photo, width: 320, height: 200 }),
  );
  check(single.width === 320 && single.height === 200, 'perspective capture has exact dimensions');
  const sheet = await createImageBitmap(
    await viewer.capture({ views: [photo, 'front'], columns: 2, width: 320, height: 200 }),
  );
  check(
    sheet.width === 640 && sheet.height === 200,
    'mixed projection contact sheet has exact dimensions',
  );
  check(viewer.camera.projection === 'orthographic', 'capture does not change the live camera');

  // A script, and a live edit through its export.
  const bracket = await viewer.run('./model.js', { name: 'bracket' });
  const plate = bracket.model.find('plate');
  check(Math.abs((await plate.info()).volume - 80 * 60 * 10) < 1e-6, 'the plate is 10 mm');
  const changes = [];
  viewer.on('change', (event) => changes.push(event.model.name));
  await bracket.setThickness(12);
  check(changes.length === 1 && changes[0] === 'bracket', `change events: ${changes}`);
  check(Math.abs((await plate.info()).volume - 80 * 60 * 12) < 1e-6, 'the plate is 12 mm');

  // Losing the WebGL context: the viewer says so, and draws the model again when it is back.
  const glCanvas = viewer.three.renderer.domElement;
  const lose = glCanvas.getContext('webgl2').getExtension('WEBGL_lose_context');
  if (lose) {
    const warnings = [];
    viewer.on('warning', (e) => warnings.push(e.message));
    const restored = new Promise((r) =>
      glCanvas.addEventListener('webglcontextrestored', r, { once: true }),
    );
    const lost = new Promise((r) =>
      glCanvas.addEventListener('webglcontextlost', r, { once: true }),
    );
    lose.loseContext();
    await lost;
    // Restoring while the loss is still being handled does nothing, so ask again until the
    // browser gives the context back; give up after 5 s.
    let back = false;
    restored.then(() => {
      back = true;
    });
    for (let tries = 0; !back && tries < 50; tries += 1) {
      lose.restoreContext();
      await Promise.race([restored, new Promise((r) => setTimeout(r, 100))]);
    }
    check(back, 'the browser gives the WebGL context back');
    await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
    check(
      warnings.length === 2 && /took the WebGL context/.test(warnings[0]),
      `warnings: ${warnings}`,
    );
    const again = await pixels(await viewer.capture());
    check(notWhite(again(spot[0], spot[1])), 'the model is drawn again after the context is back');
  }

  // A second viewer shows the same model; linked cameras move together.
  other = createViewer(document.getElementById('b'), { kernel: mode });
  other.add(model);
  const seen = await pixels(await other.capture());
  check(notWhite(seen(spot[0], spot[1])), 'the second viewer draws the model');
  const unlinkFull = viewer.link(other);
  viewer.camera.setView('top');
  check(near(other.camera.direction, viewer.camera.direction), 'the cameras are linked');
  unlinkFull();
  viewer.camera.setView('front', { fit: false });
  other.camera.setView('top', { fit: false });
  other.camera.target = [12, 34, 56];
  other.camera.height = 25;
  const unlinkRotate = viewer.link(other, { pan: false, zoom: false });
  viewer.camera.setState({ direction: [1, 0, 0], up: [0, 0, 1], target: [0, 0, 0], height: 40 });
  check(
    near(other.camera.direction, [0, 0, -1]) && near(other.camera.up.toArray(), [1, 0, 0]),
    'rotate-only keeps the top/front relative orientation',
  );
  check(
    near(other.camera.target.toArray(), [12, 34, 56]) && other.camera.height === 25,
    'rotate-only keeps the other camera position and zoom',
  );
  unlinkRotate();

  // A tour's panel: the step's title and text, its count, and buttons that move through it.
  const tour = viewer.addTour([
    { title: 'Front', text: 'The bracket from the front.', view: 'front' },
    { title: 'Top', view: 'top' },
  ]);
  tour.go(0);
  const panel = document.querySelector('#a .golf-tour');
  check(
    panel &&
      !panel.hidden &&
      panel.textContent.includes('Front') &&
      panel.textContent.includes('1 / 2'),
    'the tour panel shows step 1',
  );
  [...panel.querySelectorAll('button')].find((b) => b.textContent === 'Next').click();
  check(tour.step === 1 && panel.textContent.includes('2 / 2'), 'Next moves to step 2');
  [...panel.querySelectorAll('button')].find((b) => b.textContent === 'Close').click();
  check(panel.hidden && tour.step === -1, 'Close stops the tour');
  tour.remove();

  // The summary for screen readers: a labelled region, with the model's parts.
  await new Promise((r) => setTimeout(r, 0));
  const summary = document.querySelector('#a [aria-label="Model summary"]');
  const said = [...(summary?.querySelectorAll('p') ?? [])].map((p) => p.textContent).join(' ');
  check(
    /^Shows 2 models\. .*bracket: 3 parts, plate, bolt \(2 times\)\.$/.test(said),
    `the summary: ${said}`,
  );
  check(said === viewer.summary, 'the region says what viewer.summary says');

  // Select: right drag orbits, while a left drag leaves the camera direction unchanged.
  viewer.set({ motionSmoothing: 'none' });
  const surface = viewer.three.renderer.domElement;
  const box = surface.getBoundingClientRect();
  const cx = box.left + box.width / 2;
  const cy = box.top + box.height / 2;
  const fire = (type, x, buttons, button) =>
    surface.dispatchEvent(
      new PointerEvent(type, {
        clientX: x,
        clientY: cy,
        buttons,
        button,
        pointerId: 7,
        pointerType: 'mouse',
        bubbles: true,
      }),
    );
  const facing = [...viewer.camera.direction];
  fire('pointerdown', cx, 2, 2);
  fire('pointermove', cx + 60, 2, -1);
  fire('pointerup', cx + 60, 0, 2);
  check(!near(viewer.camera.direction, facing), 'right drag turns the view');
  const still = [...viewer.camera.direction];
  fire('pointerdown', cx, 1, 0);
  fire('pointermove', cx + 60, 1, -1);
  fire('pointerup', cx + 60, 0, 0);
  check(near(viewer.camera.direction, still), 'left drag selects without turning the view');

  // The ruler: off by default, then a round length in the unit asked for, drawn over the canvas.
  const ruler = () => document.querySelector('#a .golf-scale-ruler');
  check(ruler()?.style.display === 'none', 'no ruler by default');
  viewer.set({ ruler: true, rulerUnit: 'cm' });
  check(ruler()?.style.display === 'block', 'the ruler shows');
  check(
    /^(1|2|5)(0*|\.0*[125])? cm$|^0\.0*[125] cm$/.test(ruler().textContent),
    `a round length in cm: ${ruler().textContent}`,
  );
  viewer.set({ ruler: false });
  check(ruler()?.style.display === 'none', 'the ruler hides again');

  if (mode === 'page') {
    const { loadGolf } = await import('/dist/internals.js');
    const golf = await loadGolf();
    const box = golf.Part.cuboid(2, 4, 6);
    const first = viewer.show(box, 'original', { model: 'edits' });
    box.move_by(golf.Location.translation(8, 0, 0));
    const moved = viewer.show(box, 'moving', { model: 'edits' });
    box.set_name('final');
    const renamed = viewer.show(box, 'moving', { model: 'edits' });
    const [edits] = await Promise.all([first, moved, renamed]);
    const original = edits.instance('/0').part;
    const current = edits.instance('/1').part;
    check(original.bounding_box().min()[0] === -1, 'show captures before the edit');
    check(current.bounding_box().min()[0] === 7 && current.name() === 'final', 'last show wins');
    check(edits.instancesOf(current)[0].path === '/1', 'getter fork finds its definition');
    check(edits.instancesOf(box)[0].path === '/1', 'exact shown state selects its definition');
    await edits.replace(current, original);
    current.move_by(golf.Location.translation(2, 0, 0));
    current.free();
    check(edits.instance('/1').part.bounding_box().min()[0] === -1, 'replacement owns its state');
    original.free();
    box.free();
  }
  window.__result = { ok: true };
} catch (error) {
  window.__result = { ok: false, error: String(error?.stack ?? error) };
} finally {
  other?.dispose();
  viewer?.dispose();
}
