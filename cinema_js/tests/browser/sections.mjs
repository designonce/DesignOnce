// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Section planes and their caps in a browser. The camera looks along +y with z up, 120 mm high on a
// 400×300 canvas: 2.5 px per mm, the origin at pixel (200, 150). The box is 10 × 20 × 30 mm about
// the origin, so its middle is pixel (200, 150) and its top edge, z = 15 mm, pixel row 112.5.

import {
  capture,
  loadGolf,
  meshByFace,
  Scene,
  sampleEdges,
  TransformInput,
} from '/dist/internals.js';

const IDENTITY = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];
const at = (x) => IDENTITY.map((v, i) => (i === 12 ? x : v));
const W = 400;
const H = 300;

const check = (ok, what) => {
  if (!ok) {
    throw new Error(what);
  }
};

const golf = await loadGolf();
const box = golf.Part.cuboid(10, 20, 30);
const mesh = meshByFace(box, 0.12, 15);
const changes = {
  model: 'm',
  body: 'box',
  whole: true,
  faces: mesh.faces,
  removedFaces: [],
  edges: sampleEdges(box, 0.12),
  removedEdges: [],
  bounds: mesh.bounds,
  closed: mesh.closed,
  warnings: mesh.warnings,
};
const middleY = (mesh.bounds.min[1] + mesh.bounds.max[1]) / 2;

/** A section through the box's middle that keeps its back half: the camera sees the cut. */
const halve = (options) => ({
  plane: [0, 1, 0, middleY],
  models: null,
  cap: '#d02020',
  keepEdges: false,
  show: false,
  outline: null,
  ...options,
});

const sceneWith = (xs, sections) => {
  const canvas = document.createElement('canvas');
  canvas.style.cssText = `width:${W}px;height:${H}px;display:block`;
  document.body.append(canvas);
  const scene = new Scene(canvas, '#ffffff');
  scene.resize(W, H);
  scene.setCamera({ direction: [0, 1, 0], up: [0, 0, 1], target: [0, 0, 0], height: 120 });
  scene.applyChanges(changes);
  scene.setInstances('m', 'box', xs.map(at));
  scene.setSections(sections);
  return scene;
};

const picture = (scene) => {
  scene.draw();
  const gl = scene.renderer.getContext();
  const w = gl.drawingBufferWidth;
  const h = gl.drawingBufferHeight;
  const raw = new Uint8Array(w * h * 4);
  gl.readPixels(0, 0, w, h, gl.RGBA, gl.UNSIGNED_BYTE, raw);
  return (x, y) => {
    const i = ((h - 1 - y) * w + x) * 4;
    return [raw[i], raw[i + 1], raw[i + 2]];
  };
};

const red = ([r, g, b]) => r > 120 && g < 90 && b < 90;
const white = ([r, g, b]) => r > 245 && g > 245 && b > 245;
const dark = ([r, g, b]) => r + g + b < 300;
const part = (p) => !red(p) && !white(p) && !dark(p);
const green = ([r, g, b]) => g > 120 && r < 90 && b < 90;

try {
  check(window.devicePixelRatio === 1, `device pixel ratio ${window.devicePixelRatio}`);
  check(mesh.closed, 'the box is closed');

  const whole = picture(sceneWith([0], []));
  check(part(whole(200, 150)), `with no section the box shows: ${whole(200, 150)}`);

  const capped = picture(sceneWith([0], [halve({})]));
  check(red(capped(200, 150)), `the cap fills the cut in its colour: ${capped(200, 150)}`);
  check(white(capped(230, 150)), `the cap stops at the box: ${capped(230, 150)}`);
  // The glow lies on the cut plane, including outside the model and from behind it.
  const glow = sceneWith([0], [halve({ show: true })]);
  const tinted = ([r, g, b]) => b > r + 10 && b > g + 3;
  for (const theme of ['light', 'dark']) {
    const background = theme === 'light' ? '#ffffff' : '#15191f';
    glow.setTheme(theme);
    glow.setBackground(background, false);
    for (const direction of [
      [0, 1, 0],
      [0, -1, 0],
    ]) {
      glow.setCamera({ direction, up: [0, 0, 1], target: [0, 0, 0], height: 120 });
      glow.setSections([halve({ show: true })]);
      const withPlane = picture(glow);
      glow.setSections([halve({ show: false })]);
      const without = picture(glow);
      check(
        tinted(withPlane(219, 150)),
        `plane glows outside cut, ${theme}, ${direction}: ${withPlane(219, 150)}`,
      );
      check(
        withPlane(245, 150).every((v, i) => v === without(245, 150)[i]),
        'plane fully fades far from cut',
      );
      check(
        withPlane(200, 150).every((v, i) => v === without(200, 150)[i]),
        'plane does not tint cap or front surface',
      );
    }
  }
  glow.dispose();

  // One unmeshed face does not prevent caps when its hole is entirely cut away.
  const missing = mesh.faces.find((f) =>
    f.positions.every((v, i) => i % 3 !== 1 || v === mesh.bounds.min[1]),
  );
  check(missing, 'found the front face to omit');
  const opened = sceneWith([0], [halve({})]);
  opened.applyChanges({
    ...changes,
    faces: mesh.faces.filter((f) => f !== missing),
    openings: missing.positions,
    warnings: ['one face could not be meshed'],
  });
  check(red(picture(opened)(200, 150)), 'a single mesh caps when its opening is cut away');
  opened.setSections([halve({ plane: [0, -1, 0, 0] })]);
  check(!red(picture(opened)(200, 150)), 'a single mesh has no cap while its opening is kept');
  opened.setSections([halve({})]);
  const turned = at(40);
  turned[0] = -1;
  turned[5] = -1;
  opened.setInstances('m', 'box', [at(0), turned]);
  const openPixels = picture(opened);
  check(red(openPixels(200, 150)), 'the cut-away opening allows a cap');
  check(!red(openPixels(300, 150)), 'the rotated instance keeps its opening and has no cap');
  check(opened.bodyCapVisible('m', 'box', 0, 0), 'the drawn cap can be picked');
  check(!opened.bodyCapVisible('m', 'box', 1, 0), 'the omitted cap cannot be picked');
  opened.setSections([halve({ plane: [0, -1, 0, 0] })]);
  opened.setCamera({ direction: [0, -1, 0], up: [0, 0, 1], target: [0, 0, 0], height: 120 });
  const reversed = picture(opened);
  check(!red(reversed(200, 150)), 'reversing the plane keeps the first opening: no cap');
  check(!opened.bodyCapVisible('m', 'box', 0, 0), 'moving the plane also updates cap picking');
  check(opened.bodyCapVisible('m', 'box', 1, 0), 'the second opening is now cut away');
  opened.dispose();

  const faintBox = sceneWith([0], [halve({})]);
  faintBox.styleInstances('m', 'box', [
    {
      face: { opacity: 0.3, visible: true, surface: 'shaded' },
      faces: [],
      edge: { strokeWidth: 1, visible: true, showThrough: false },
      offset: { position: [0, 0, 0], rotation: [0, 0, 0] },
      duration: 0,
      render: { blendMode: 'normal', depthMode: 'normal', side: 'front', computedMaterial: 'none' },
    },
  ]);
  check(!red(picture(faintBox)(200, 150)), 'a faint body has no opaque section cap');
  faintBox.styleInstances('m', 'box', [
    {
      face: { opacity: 0.3, visible: true, surface: 'shaded' },
      faces: mesh.faces.map((f) => ({ id: f.id, style: { color: '#10c020', opacity: 1 } })),
      edge: { strokeWidth: 1, visible: true, showThrough: false },
      offset: { position: [0, 0, 0], rotation: [0, 0, 0] },
      duration: 0,
      render: { blendMode: 'normal', depthMode: 'normal', side: 'front', computedMaterial: 'none' },
    },
  ]);
  check(!red(picture(faintBox)(200, 150)), 'highlighted faces do not cap a faint body');

  const mixed = sceneWith([0, 40], [halve({})]);
  mixed.styleInstances('m', 'box', [
    {
      face: { opacity: 0.3, visible: true, surface: 'shaded' },
      faces: [],
      edge: { strokeWidth: 1, visible: true, showThrough: false },
      offset: { position: [0, 0, 0], rotation: [0, 0, 0] },
      duration: 0,
      render: { blendMode: 'normal', depthMode: 'normal', side: 'front', computedMaterial: 'none' },
    },
    {
      face: { opacity: 1, visible: true, surface: 'shaded' },
      faces: [],
      edge: { strokeWidth: 1, visible: true, showThrough: false },
      offset: { position: [0, 0, 0], rotation: [0, 0, 0] },
      duration: 0,
      render: { blendMode: 'normal', depthMode: 'normal', side: 'front', computedMaterial: 'none' },
    },
  ]);
  const mixedPixels = picture(mixed);
  check(
    !red(mixedPixels(200, 150)) && red(mixedPixels(300, 150)),
    'only opaque instances get caps',
  );

  const byPart = sceneWith([0, 40], [halve({ cap: 'part' })]);
  const styled = (color) => ({
    face: { color, opacity: 1, visible: true, surface: 'shaded' },
    faces: [],
    edge: { strokeWidth: 1, visible: true, showThrough: false },
    offset: { position: [0, 0, 0], rotation: [0, 0, 0] },
    duration: 0,
    render: { blendMode: 'normal', depthMode: 'normal', side: 'front', computedMaterial: 'none' },
  });
  byPart.styleInstances('m', 'box', [styled('#ee2020'), styled('#20ee20')]);
  let partCaps = picture(byPart);
  check(
    red(partCaps(205, 150)) && green(partCaps(305, 150)),
    `part caps use separate instance colours: ${partCaps(205, 150)}, ${partCaps(305, 150)}`,
  );
  byPart.styleInstances('m', 'box', [styled('#20ee20'), styled('#ee2020')]);
  partCaps = picture(byPart);
  check(
    green(partCaps(205, 150)) && red(partCaps(305, 150)),
    `part caps update with instance colours: ${partCaps(205, 150)}, ${partCaps(305, 150)}`,
  );

  // A cap hover changes its fill, then leaves it unchanged again when the pointer leaves.
  // Selection remains visible when hover moves to another instance, including with two selected.
  const capScene = sceneWith([0, 20, 40], [halve({ cap: 'part' })]);
  capScene.styleInstances('m', 'box', [styled('#808080'), styled('#808080'), styled('#808080')]);
  const bodyObject = capScene.bodies.get('m\u0000box').object;
  const capRow = (instance) => ({ object: bodyObject, instance, section: 0, color: '#ff8000' });
  const basePixels = picture(capScene);
  const base = [200, 250, 300].map((x) => basePixels(x, 150));
  const changed = (p, q) => p[0] > q[0] + 20 && p[2] < q[2] - 10;
  capScene.sections.setHighlights('hover', [capRow(0)], []);
  const hoverPixels = picture(capScene);
  check(
    changed(hoverPixels(200, 150), base[0]),
    `hover fills the cap: ${hoverPixels(200, 150)}, ${base[0]}`,
  );
  check(!changed(hoverPixels(250, 150), base[1]), 'hover does not fill another cap');
  const orangeEdge = (px, centre) =>
    [centre - 15, centre - 14, centre - 13, centre - 12, centre - 11, centre - 10].some((x) => {
      const [r, g, b] = px(x, 150);
      return r > 130 && r > g * 1.4 && g > b * 1.2;
    });
  check(orangeEdge(hoverPixels, 200), 'hover draws the cap cut outline');
  capScene.sections.setHighlights('hover', [], []);
  check(!changed(picture(capScene)(200, 150), base[0]), 'cap hover clears on leave');
  capScene.sections.setHighlights('selection', [capRow(0), capRow(1)], []);
  capScene.sections.setHighlights('hover', [capRow(2)], []);
  const selectedPixels = picture(capScene);
  check(
    orangeEdge(selectedPixels, 200) && orangeEdge(selectedPixels, 250),
    'selected caps draw both outlines',
  );
  check(
    [200, 250, 300].every((x, i) => changed(selectedPixels(x, 150), base[i])),
    `selected caps stay filled while another cap is hovered: ${[200, 250, 300].map((x) => selectedPixels(x, 150))}`,
  );
  capScene.sections.setHighlights('hover', [], []);
  const afterHover = picture(capScene);
  check(
    changed(afterHover(200, 150), base[0]) &&
      changed(afterHover(250, 150), base[1]) &&
      !changed(afterHover(300, 150), base[2]),
    'selection stays visible when hover clears',
  );
  // A face under the pointer has a cut outline but does not clear the selected caps.
  capScene.sections.setHighlights(
    'hover',
    [],
    [{ object: bodyObject, instance: 2, face: 0, color: '#ff8000' }],
  );
  const faceHover = picture(capScene);
  check(
    changed(faceHover(200, 150), base[0]) && changed(faceHover(250, 150), base[1]),
    'selection stays visible while a surface is hovered',
  );
  // Tree hover highlights every section cap on the hovered instance without a section index.
  capScene.sections.setHighlights(
    'hover',
    [{ object: bodyObject, instance: 2, color: '#ff8000' }],
    [],
  );
  check(changed(picture(capScene)(300, 150), base[2]), 'tree hover still highlights a cap');

  // Moving only the plane changes it in place: past the box's back, the box is all cut away;
  // back through the middle, the cap is there again.
  const moving = sceneWith([0], [halve({ outline: { color: '#10c020', width: 3 } })]);
  moving.setSections([
    halve({ plane: [0, 1, 0, middleY + 50], outline: { color: '#10c020', width: 3 } }),
  ]);
  check(white(picture(moving)(200, 150)), 'a plane moved past the box cuts all of it away');
  moving.setSections([halve({ outline: { color: '#10c020', width: 3 } })]);
  check(red(picture(moving)(200, 150)), 'moved back, the cap is drawn again');

  // With no cap, an outline moves with its plane too. The plane x = c keeps x >= c; its outline
  // is the line x = c on screen (pixel 200 + 2.5 c).
  const greenAt = (px, x) => [x - 2, x - 1, x, x + 1, x + 2].some((xx) => green(px(xx, 150)));
  const across = (c) =>
    halve({ plane: [1, 0, 0, c], cap: null, outline: { color: '#10c020', width: 3 } });
  const sliding = sceneWith([0], [across(0)]);
  check(greenAt(picture(sliding), 200), 'an outline with no cap is drawn at its plane');
  sliding.setSections([across(3)]);
  const slid = picture(sliding);
  check(greenAt(slid, 207) && !greenAt(slid, 200), 'an outline with no cap moves with its plane');

  // An outline made by a change of sections draws at the canvas's resolution in its first frame:
  // drawn with the edge shader's defaults instead, its lines covered the whole view.
  const later = sceneWith([0], []);
  picture(later);
  later.setSections([halve({ outline: { color: '#10c020', width: 3 } })]);
  const firstFrame = picture(later);
  check(white(firstFrame(5, 5)), `a new outline stays round the cut: ${firstFrame(5, 5)}`);

  // An instance's outline goes round what is left of it after the cut: the plane keeps z <= 0, the
  // box's lower half, so the line runs above row 150, and none is drawn at the old top, row 112.5.
  const cut = sceneWith([0], [halve({ plane: [0, 0, -1, 0], cap: null })]);
  cut.styleInstances('m', 'box', [
    {
      face: { color: '#808080', opacity: 1, visible: true, surface: 'shaded' },
      faces: [],
      edge: { strokeWidth: 1, visible: false, showThrough: false },
      offset: { position: [0, 0, 0], rotation: [0, 0, 0] },
      duration: 0,
      render: {
        blendMode: 'normal',
        depthMode: 'normal',
        side: 'front',
        computedMaterial: 'none',
        outline: '#10c020',
      },
    },
  ]);
  const cutLine = picture(cut);
  const above = [146, 147, 148, 149].map((y) => cutLine(200, y));
  check(above.some(green), `a line above the cut: ${JSON.stringify(above)}`);
  const oldTop = [108, 109, 110, 111, 112].map((y) => cutLine(200, y));
  check(!oldTop.some(green), `no line at the box's old top: ${JSON.stringify(oldTop)}`);

  const open = picture(sceneWith([0], [halve({ cap: null })]));
  check(
    !white(open(200, 150)),
    `without a cap the cut shows its darker interior: ${open(200, 150)}`,
  );

  const other = picture(sceneWith([0], [halve({ models: ['other'] })]));
  check(
    part(other(200, 150)),
    `a section of another model leaves the box whole: ${other(200, 150)}`,
  );

  // Slice only: the cap is drawn, and the box itself is not. Cutting off the top half, the camera
  // sees the box's front below z = 0 (pixel row 170) only when the box is shown; the horizontal
  // cap is seen edge on.
  const slice = picture(sceneWith([0], [halve({ sliceOnly: true })]));
  check(red(slice(200, 150)), `a slice-only section still draws its cap: ${slice(200, 150)}`);
  const lower = { plane: [0, 0, -1, 0] };
  const shownBelow = picture(sceneWith([0], [halve({ ...lower })]));
  const hiddenBelow = picture(sceneWith([0], [halve({ ...lower, sliceOnly: true })]));
  check(part(shownBelow(200, 170)), `the box shows below the cut: ${shownBelow(200, 170)}`);
  check(white(hiddenBelow(200, 170)), `slice only hides the box: ${hiddenBelow(200, 170)}`);
  check(
    [186, 187, 188].every((x) => white(hiddenBelow(x, 170))),
    'slice only hides the box edges too',
  );
  const elsewhere = picture(
    sceneWith([0], [halve({ ...lower, sliceOnly: true, models: ['other'] })]),
  );
  check(part(elsewhere(200, 170)), 'a slice-only section of another model leaves the box shown');

  // Two instances, drawn as one instanced mesh: both get a cap (x 0 and 40 mm, pixels 200 and 300).
  const pair = picture(sceneWith([0, 40], [halve({})]));
  check(
    red(pair(200, 150)) && red(pair(300, 150)),
    `both instances are capped: ${pair(200, 150)} ${pair(300, 150)}`,
  );

  // Keeping the half below z = 0: the top edge (pixel row 112) goes with the cut, unless the
  // section keeps the edges.
  const below = { plane: [0, 0, -1, 0] };
  const cutEdges = picture(sceneWith([0], [halve({ ...below })]));
  const keptEdges = picture(sceneWith([0], [halve({ ...below, keepEdges: true })]));
  const topRow = (px) => [111, 112, 113].some((y) => dark(px(200, y)));
  check(!topRow(cutEdges), 'the cut takes the top edge away');
  check(topRow(keptEdges), 'a section that keeps edges leaves the top edge');

  // A green outline round the cap: along the cap's left side, x = -5 mm (pixel 187.5), and not
  // without the outline.
  const along = (px) => [185, 186, 187, 188, 189, 190].some((x) => green(px(x, 150)));
  const outlined = picture(sceneWith([0], [halve({ outline: { color: '#10c020', width: 3 } })]));
  check(along(outlined), 'the outline runs round the cap');
  check(red(outlined(200, 150)), 'the cap still fills inside the outline');
  check(!along(capped), 'with no outline there is none');

  // Wireframe keeps the cut boundary, in the same colour as its edges, without a filled cap.
  const wire = sceneWith([0], [halve({ outline: { color: '#10c020', width: 3 } })]);
  const wireRow = {
    face: { visible: true, surface: 'wireframe' },
    faces: [],
    edge: { strokeWidth: 1, visible: true, showThrough: false },
    offset: { position: [0, 0, 0], rotation: [0, 0, 0] },
    duration: 0,
  };
  wire.styleInstances('m', 'box', [wireRow]);
  wire.sections.setWireframe('#2020d0');
  const wirePixels = picture(wire);
  const blue = ([r, g, b]) => b > 110 && b > r * 1.6 && b > g * 1.6;
  check(
    [185, 186, 187, 188, 189, 190].some((x) => blue(wirePixels(x, 150))),
    'wireframe draws the cut boundary in its edge colour',
  );
  check(white(wirePixels(200, 150)), 'wireframe does not fill the cap');
  wire.setSections([halve({ show: true })]);
  const wirePlane = picture(wire);
  check(
    tinted(wirePlane(200, 150)) && tinted(wirePlane(219, 150)),
    'plane remains visible over and around the wireframe cut',
  );
  check(white(wirePlane(245, 150)), 'wireframe plane fades out away from the cut');
  wire.setSections([halve({})]);
  wire.sections.setWireframe(null);
  wire.styleInstances('m', 'box', [{ ...wireRow, face: { ...wireRow.face, surface: 'shaded' } }]);
  check(red(picture(wire)(200, 150)), 'leaving wireframe restores the cap');

  const interior = sceneWith([0], [halve({ cap: null })]);
  check(!white(picture(interior)(200, 150)), 'the back face inside a cut is visible without a cap');
  interior.setSections([]);
  check(
    interior.bodies.get('m\u0000box').styles.sides === 'front',
    'without a section the authored face side is restored',
  );
  const pairOutlined = picture(
    sceneWith([0, 40], [halve({ outline: { color: '#10c020', width: 3 } })]),
  );
  check(
    [285, 286, 287, 288, 289, 290].some((x) => green(pairOutlined(x, 150))),
    'the second instance has its outline',
  );

  const shown = picture(sceneWith([0], [halve({ cap: null, show: true })]));
  check(white(shown(240, 150)), `the drawn plane is clear beside the box: ${shown(240, 150)}`);

  // A capture draws the cap too.
  const scene = sceneWith([0], [halve({ outline: { color: '#10c020', width: 3 } })]);
  const png = await capture(scene, { width: W, height: H });
  const bitmap = await createImageBitmap(png);
  const canvas = new OffscreenCanvas(W, H);
  const context = canvas.getContext('2d');
  context.drawImage(bitmap, 0, 0);
  const [r, g, b] = context.getImageData(200, 150, 1, 1).data;
  check(red([r, g, b]), `the capture has the cap: ${[r, g, b]}`);
  const edge = [185, 186, 187, 188, 189, 190].map((x) => [
    ...context.getImageData(x, 150, 1, 1).data,
  ]);
  check(edge.some(green), `the capture has the outline: ${JSON.stringify(edge)}`);

  // A drag handle: made for the section that asks, drawn on screen, and left out of captures. The
  // plane x = 0 has its normal across the view, so its arrow shows (one along the view is hidden).
  const across0 = (options) => halve({ plane: [1, 0, 0, 0], ...options });
  const handled = sceneWith([0], [across0({ handle: true })]);
  const sectionInput = new TransformInput();
  handled.sections.handles.setInput(sectionInput);
  const withHandle = picture(handled);
  check(JSON.stringify(handled.sections.handles.indices) === '[0]', 'the section has a handle');
  const noHandle = picture(sceneWith([0], [across0({})]));
  let differs = 0;
  for (let y = 100; y < 200; y += 2) {
    for (let x = 150; x < 250; x += 2) {
      const p = withHandle(x, y);
      const q = noHandle(x, y);
      if (Math.abs(p[0] - q[0]) + Math.abs(p[1] - q[1]) + Math.abs(p[2] - q[2]) > 30) differs += 1;
    }
  }
  check(differs > 5, `the handle is drawn: ${differs} pixels differ`);
  const shotWith = await capture(handled, { width: W, height: H });
  const shotWithout = await capture(sceneWith([0], [across0({})]), { width: W, height: H });
  const bytes = async (blob) => {
    const b = await createImageBitmap(blob);
    const c = new OffscreenCanvas(W, H).getContext('2d');
    c.drawImage(b, 0, 0);
    return c.getImageData(0, 0, W, H).data;
  };
  const [shotA, shotB] = [await bytes(shotWith), await bytes(shotWithout)];
  let captured = 0;
  for (let i = 0; i < shotA.length; i += 4) {
    if (Math.abs(shotA[i] - shotB[i]) + Math.abs(shotA[i + 1] - shotB[i + 1]) > 30) captured += 1;
  }
  check(captured === 0, `a capture leaves the handle out: ${captured} pixels differ`);

  // The handle can be taken by either half of its arrow, from either side of the plane: the arrow
  // runs along x through pixel (200, 150), and the camera's own position is at the target there.
  const controls = handled.sections.handles.handles[0].gizmo.controls[0];
  const pointer = (type, x, y) => ({
    type,
    id: 1,
    device: 'mouse',
    x,
    y,
    button: 0,
    buttons: type === 'pointerup' ? 0 : 1,
    shiftKey: false,
    ctrlKey: false,
    altKey: false,
    metaKey: false,
  });
  for (const direction of [
    [0, 1, 0],
    [0, -1, 0],
  ]) {
    handled.setCamera({ direction, up: [0, 0, 1], target: [0, 0, 0], height: 120 });
    picture(handled);
    for (const dx of [-20, 20]) {
      const before = handled.sections.sections[0].plane;
      const moves = [];
      // Apply handle updates as the viewer does: the next drag must start from the moved plane,
      // not compare its proxy against a stale plane and suppress a genuine return to the origin.
      handled.sections.handles.onMove = (index, plane, final, pivot) => {
        moves.push({ plane, final });
        handled.setSections([across0({ handle: true, plane })], { index, pivot });
      };
      const rect = handled.renderer.domElement.getBoundingClientRect();
      const claim = sectionInput.probe([rect.left + 200 + dx, rect.top + 150])[0];
      check(
        claim && controls.axis === 'Z',
        `the arrow is under ${dx} px, ${direction}: ${controls.axis}`,
      );
      sectionInput.begin(claim, pointer('pointerdown', 200 + dx, 150));
      sectionInput.update(pointer('pointermove', 200 + dx + 10, 150));
      sectionInput.end(pointer('pointerup', 200 + dx + 10, 150), false);
      check(
        moves.length === 2 && !moves[0].final && moves[1].final,
        `a drag ${dx} px from the middle, ${direction}, emits a step and a final update: ${JSON.stringify(moves)}`,
      );
      check(
        moves.every(({ plane }) =>
          plane.every(
            (v, i) => Math.abs(v - (before[i] + (i === 3 ? 4 * direction[1] : 0))) < 1e-9,
          ),
        ),
        `a drag ${dx} px from the middle, ${direction}, translates the plane by 4 mm`,
      );
    }
  }

  // A point the section cut away is not kept, for picking.
  check(!scene.sections.keeps('m', [0, middleY - 5, 0]), 'the cut half is not kept');
  check(scene.sections.keeps('m', [0, middleY + 5, 0]), 'the back half is kept');
  scene.setSections([halve({ models: ['m'] })]);
  check(
    scene.sections.keeps('other', [0, middleY - 5, 0]),
    'a model the section does not cut is kept',
  );

  // Union sections: the planes y = middle (keeping the back half) and x = 0 (keeping x >= 0) cut
  // away only the front left quarter. The cap at y = middle shows on the left (x = -4 mm, pixel
  // 190) and the box's front face on the right (x = 4 mm, pixel 210). Plain sections keep only
  // what both keep: nothing on the left, the cap on the right.
  const quarter = (options) => [
    halve({ union: true, ...options }),
    halve({ plane: [1, 0, 0, 0], union: true, ...options }),
  ];
  const union = picture(sceneWith([0], quarter({})));
  check(red(union(190, 150)), `union sections cap the quarter cut away: ${union(190, 150)}`);
  check(part(union(210, 150)), `union sections keep the front right: ${union(210, 150)}`);
  const both = picture(sceneWith([0], [halve({}), halve({ plane: [1, 0, 0, 0] })]));
  check(white(both(190, 150)), `plain sections cut the left away: ${both(190, 150)}`);
  check(red(both(210, 150)), `plain sections cut the front right away: ${both(210, 150)}`);
  check(scene.sections.keeps('m', [0, 0, 0]), 'a point on the plane is kept');
  const unionScene = sceneWith([0], quarter({}));
  check(unionScene.sections.keeps('m', [4, middleY - 5, 0]), 'union: the front right is kept');
  check(!unionScene.sections.keeps('m', [-4, middleY - 5, 0]), 'union: the front left is not');
  // An ordinary user plane must not turn the union group into an intersection.
  const ordinary = halve({ plane: [0, 0, 1, 0] });
  const combined = sceneWith([0], [...quarter({}), ordinary]);
  const mixedCut = picture(combined);
  check(red(mixedCut(190, 130)), 'ordinary plus union retains the left cap above Z');
  check(part(mixedCut(210, 130)), 'ordinary plus union retains the front right above Z');
  check(
    white(mixedCut(190, 170)) && white(mixedCut(210, 170)),
    'ordinary cuts both union halves below Z',
  );
  check(
    ![186, 187, 188].some((x) => dark(mixedCut(x, 170))),
    'ordinary removes union edges below Z',
  );
  for (const x of [-4, 4])
    for (const y of [-5, 5])
      for (const z of [-8, 8]) {
        check(
          combined.sections.keeps('m', [x, y, z]) === (z > 0 && (x > 0 || y >= middleY)),
          'mixed CPU picks match the picture',
        );
      }
  combined.setSections(quarter({}));
  check(part(picture(combined)(210, 170)), 'removing ordinary restores union surface below Z');
  combined.setSections([...quarter({ cap: null, ghost: true }), { ...ordinary, cap: null }]);
  const mixedGhost = picture(combined);
  check(
    !white(mixedGhost(190, 170)) && !white(mixedGhost(210, 170)),
    'ghost includes both halves removed by the ordinary plane',
  );
  check(part(mixedGhost(210, 130)), 'mixed ghost leaves retained surface opaque');
  combined.setSections([halve({ plane: [0, Math.SQRT1_2, Math.SQRT1_2, 0], show: true })]);
  const rotated = picture(combined);
  // The tilted cap is more dimly lit than the front-facing caps above; test its colour, not
  // their brightness threshold. The plane draws beneath the cap and leaves its colour unchanged.
  const [rotatedR, rotatedG, rotatedB] = rotated(200, 150);
  check(
    rotatedR > 2 * rotatedG && rotatedR > 1.5 * rotatedB,
    `rotated cap follows the plane through the box: ${rotated(200, 150)}`,
  );
  check(
    !combined.sections.keeps('m', [0, -5, -5]) && combined.sections.keeps('m', [0, 5, 5]),
    'rotated plane changes picks',
  );
  const quad = combined.three.getObjectByName('section plane');
  check(
    Math.abs(quad.getWorldDirection(new quad.position.constructor()).z - Math.SQRT1_2) < 1e-6,
    'drawn quad follows rotation',
  );
  quad.visible = false;
  const withoutPlane = picture(combined)(200, 150);
  check(
    withoutPlane.every((v, i) => v === rotated(200, 150)[i]),
    `the plane does not tint caps: ${rotated(200, 150)} / ${withoutPlane}`,
  );
  quad.visible = true;

  // The ghost draws what is cut away faintly, with no cap of its own.
  const open2 = picture(sceneWith([0], quarter({ cap: null })));
  check(
    !white(open2(190, 150)),
    `without a cap the quarter shows its interior: ${open2(190, 150)}`,
  );
  const ghost = picture(sceneWith([0], quarter({ cap: null, ghost: true })));
  const faint = ghost(190, 150);
  check(!white(faint) && !red(faint), `the ghost draws the quarter faintly: ${faint}`);
  check(part(ghost(210, 150)), `the ghost leaves the kept part as it is: ${ghost(210, 150)}`);
  // With every face highlighted green, the kept part is green. Ghost surfaces still use
  // the body's own colour, but a kept interior face can now cover them through the cut.
  const highlighted = sceneWith([0], quarter({ cap: null, ghost: true }));
  highlighted.styleInstances('m', 'box', [
    {
      face: { opacity: 1, visible: true, surface: 'shaded' },
      faces: mesh.faces.map((f) => ({
        id: f.id,
        style: { color: '#10c020', opacity: 1, side: 'front' },
      })),
      edge: { strokeWidth: 1, visible: true, showThrough: false },
      offset: { position: [0, 0, 0], rotation: [0, 0, 0] },
      duration: 0,
      render: { blendMode: 'normal', depthMode: 'normal', side: 'front', computedMaterial: 'none' },
    },
  ]);
  const lit = picture(highlighted);
  const greenish = ([r, g]) => g > r + 25;
  check(greenish(lit(210, 150)), `the kept part shows the highlight: ${lit(210, 150)}`);
  check(
    greenish(lit(190, 150)) && !white(lit(190, 150)),
    `the kept interior face shows its highlight through the cut: ${lit(190, 150)}`,
  );

  window.__result = { ok: true };
} catch (error) {
  window.__result = { ok: false, error: String(error?.stack ?? error) };
}
