// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// A lost and restored WebGL context, with WEBGL_lose_context. While the context is lost the scene
// takes changes (a new body, a threaded rod's thread written again, more instances, styles and
// contours) and throws nothing; once it is back it draws the same pixels as a scene that never
// lost its context. Lost and restored again with no change, it draws the pixels it drew before.
// The camera looks along +y with z up, 120 mm high on a 400×300 canvas.

import { loadGolf, meshByFace, Scene, sampleEdges, threadShades } from '/dist/internals.js';

const IDENTITY = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];
const at = (x) => IDENTITY.map((v, i) => (i === 12 ? x : v));
const W = 400;
const H = 300;

const check = (ok, what) => {
  if (!ok) {
    throw new Error(what);
  }
};

const errors = [];
window.addEventListener('error', (event) =>
  errors.push(String(event.error?.stack ?? event.message)),
);
window.addEventListener('unhandledrejection', (event) =>
  errors.push(String(event.reason?.stack ?? event.reason)),
);

const frames = (n) =>
  new Promise((resolve) => {
    const step = (left) => (left ? requestAnimationFrame(() => step(left - 1)) : resolve());
    step(n);
  });

const golf = await loadGolf();
const cuboid = golf.Part.cuboid(10, 20, 30);
const boxMesh = meshByFace(cuboid, 0.12, 15);
const rod = golf.Part.cylinder(10, 40);
const rodMesh = meshByFace(rod, 0.05, 5);
// The rod's cylinder: the one face whose normals differ.
const cylinder = rodMesh.faces.filter((f) =>
  f.normals.some((v, i) => Math.abs(v - f.normals[i % 3]) > 1e-6),
);
const thread = (hand) => ({
  id: { index: 1, version: 1 },
  faces: cylinder.map((f) => {
    const [, index, version] = /\((\d+)v(\d+)\)/.exec(f.id);
    return { id: { index: Number(index), version: Number(version) } };
  }),
  designation: 'M20x4',
  side: 'external',
  hand,
  starts: 1,
  pitch: 4,
  frame: { translation: [0, 0, 0], rotation: [0, 0, 0, 1] },
  radius: 10,
  phase: 0,
  extent: [-15, 15],
  major: 20,
  minor: 15,
});

const change = (body, part, mesh, threads) => ({
  model: 'm',
  body,
  whole: true,
  faces: mesh.faces,
  removedFaces: [],
  edges: sampleEdges(part, 0.05),
  removedEdges: [],
  bounds: mesh.bounds,
  closed: mesh.closed,
  warnings: mesh.warnings,
  threads,
});

/** The rod's style: a colour, and its cylinder's contours, which draw with face ID pictures. */
const rodStyle = {
  face: { color: '#6a8fb0' },
  faces: [],
  contours: cylinder.map((f) => ({
    id: f.id,
    style: { color: '#c02020', width: 2, shape: 'line' },
  })),
  edge: { strokeWidth: 1, visible: true, showThrough: false },
  offset: { position: [0, 0, 0], rotation: [0, 0, 0] },
  duration: 0,
};

/** A scene with a right-hand threaded rod at x = -20, as it is before the context is lost. */
const startScene = (canvas) => {
  const scene = new Scene(canvas);
  scene.resize(W, H);
  scene.setCamera({ direction: [0, 1, 0], up: [0, 0, 1], target: [0, 0, 0], height: 120 });
  scene.applyChanges(change('rod', rod, rodMesh, threadShades([thread('right')], [])));
  scene.setInstances('m', 'rod', [at(-20)]);
  return scene;
};

/**
 * The changes made while the context is lost: a box, a new body with its own style texture; the
 * rod's thread made left-handed, which writes its thread texture again; a second rod; and styles.
 */
const changeWhileLost = (scene, hand = 'left') => {
  scene.applyChanges(change('box', cuboid, boxMesh, []));
  scene.setInstances('m', 'box', [at(30)]);
  scene.applyChanges(change('rod', rod, rodMesh, threadShades(hand ? [thread(hand)] : [], [])));
  scene.setInstances('m', 'rod', [at(-20), at(5)]);
  scene.styleInstances('m', 'rod', [rodStyle, rodStyle]);
  scene.styleInstances('m', 'box', [{ ...rodStyle, face: { color: '#d08030' }, contours: [] }]);
};

/** The picture as RGBA rows, top row first. */
const picture = (scene) => {
  scene.draw();
  const gl = scene.renderer.getContext();
  const w = gl.drawingBufferWidth;
  const h = gl.drawingBufferHeight;
  const raw = new Uint8Array(w * h * 4);
  gl.readPixels(0, 0, w, h, gl.RGBA, gl.UNSIGNED_BYTE, raw);
  return { w, h, raw };
};

/** How many pixels differ between two pictures. */
const differing = (a, b) => {
  check(a.w === b.w && a.h === b.h, `sizes ${a.w}×${a.h} and ${b.w}×${b.h}`);
  let n = 0;
  for (let i = 0; i < a.raw.length; i += 4) {
    if (a.raw[i] !== b.raw[i] || a.raw[i + 1] !== b.raw[i + 1] || a.raw[i + 2] !== b.raw[i + 2])
      n += 1;
  }
  return n;
};

/** Loses the context and waits for the lost event, which the scene must not let through. */
const lose = async (canvas, extension) => {
  const lost = new Promise((resolve) =>
    canvas.addEventListener('webglcontextlost', resolve, { once: true }),
  );
  extension.loseContext();
  const event = await lost;
  check(event.defaultPrevented, 'the scene asks for the context back');
};

/** Asks for the context back until the browser gives it; asked too soon it does nothing. */
const restore = async (canvas, extension) => {
  let back = false;
  const restored = new Promise((resolve) =>
    canvas.addEventListener('webglcontextrestored', resolve, { once: true }),
  );
  restored.then(() => {
    back = true;
  });
  for (let tries = 0; !back && tries < 50; tries += 1) {
    extension.restoreContext();
    await Promise.race([restored, new Promise((r) => setTimeout(r, 100))]);
  }
  check(back, 'the browser gives the WebGL context back');
  // The scene draws on its own when the context is back.
  await frames(2);
};

const scenes = [];
try {
  check(window.devicePixelRatio === 1, `device pixel ratio ${window.devicePixelRatio}`);
  const canvas = document.getElementById('view');
  const scene = startScene(canvas);
  scenes.push(scene);
  const drawErrors = [];
  scene.onDraw = (error) => {
    if (error) drawErrors.push(String(error?.stack ?? error));
  };
  const contexts = [];
  scene.onContext = (lost) => contexts.push(lost);
  const extension = scene.renderer.getContext().getExtension('WEBGL_lose_context');
  check(extension, 'WEBGL_lose_context is available');
  picture(scene);

  // Changes while the context is lost touch no GL, and nothing is drawn.
  await lose(canvas, extension);
  changeWhileLost(scene);
  scene.redraw();
  scene.draw();
  await frames(2);
  check(drawErrors.length === 0, `draws while lost: ${drawErrors.join('\n')}`);
  await restore(canvas, extension);
  check(drawErrors.length === 0, `draws after restore: ${drawErrors.join('\n')}`);
  const restored = picture(scene);

  // The same scene on a context never lost.
  const freshCanvas = document.createElement('canvas');
  freshCanvas.style.cssText = `width:${W}px;height:${H}px;display:block`;
  document.body.append(freshCanvas);
  const fresh = startScene(freshCanvas);
  scenes.push(fresh);
  changeWhileLost(fresh);
  const expected = picture(fresh);
  const off = differing(restored, expected);
  check(off === 0, `${off} pixels differ from a scene that never lost its context`);
  // The thread texture shows in the picture: without the thread the rods are drawn differently.
  changeWhileLost(fresh, null);
  const bare = differing(picture(fresh), expected);
  check(bare > 100, `the thread changes ${bare} pixels`);

  // Lost and back with no change between: the same pixels as before.
  const before = picture(scene);
  await lose(canvas, extension);
  await restore(canvas, extension);
  const again = differing(picture(scene), before);
  check(again === 0, `${again} pixels differ after the context is back`);

  check(
    contexts.join() === 'true,false,true,false',
    `the scene reports the context lost and back twice: ${contexts.join()}`,
  );
  check(drawErrors.length === 0, `draw errors: ${drawErrors.join('\n')}`);
  check(errors.length === 0, `page errors: ${errors.join('\n')}`);
  window.__result = { ok: true };
} catch (error) {
  window.__result = { ok: false, error: String(error?.stack ?? error) };
} finally {
  for (const scene of scenes) scene.dispose();
}
