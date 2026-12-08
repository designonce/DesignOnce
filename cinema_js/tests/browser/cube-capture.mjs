// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The view cube's buttons, and capture without the cube and without moving the live camera.

import {
  Camera,
  cameraState,
  capture,
  loadGolf,
  meshByFace,
  namedView,
  Scene,
  SceneCubeHost,
  ViewCube,
} from '/dist/internals.js';

const check = (ok, what) => {
  if (!ok) {
    throw new Error(what);
  }
};
const same = (a, b) => a.every((v, i) => Math.abs(v - b[i]) < 1e-9);

try {
  const golf = await loadGolf();
  const box = golf.Part.cuboid(10, 20, 30);
  const mesh = meshByFace(box, 0.12, 15);
  const holder = document.getElementById('holder');
  const scene = new Scene(document.getElementById('view'));
  scene.resize(400, 300);
  scene.applyChanges({
    model: 'm',
    body: 'box',
    whole: true,
    faces: mesh.faces,
    removedFaces: [],
    edges: [],
    removedEdges: [],
    bounds: mesh.bounds,
    closed: mesh.closed,
    warnings: [],
  });
  const camera = new Camera({ view: 'front' });
  camera.attach({
    bounds: () => ({ min: mesh.bounds.min, max: mesh.bounds.max }),
    aspect: () => 400 / 300,
    upAxis: () => 'z',
    changed: () => scene.setCamera(cameraState(camera)),
  });
  camera.setView('front');
  // The views are checked straight after each click, so the cube's moves are not animated here.
  const actions = {
    move: (view) => camera.setState(view),
    home: () => {},
    homeStep: () => 'orientation',
  };
  new ViewCube(new SceneCubeHost(holder, scene, camera, actions));
  scene.draw();

  // The cube's 26 regions, each a named button the keyboard can use.
  const buttons = [...holder.querySelectorAll('[data-view]')];
  check(buttons.length === 26, `${buttons.length} buttons`);
  check(
    buttons.every((b) => b.getAttribute('aria-label')),
    'every button has a name',
  );
  holder
    .querySelector('[data-view=RightFrontTop]')
    .dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter' }));
  const wanted = namedView('front-top-right', 'z').direction;
  check(same([...camera.direction], [...wanted]), `direction ${[...camera.direction]}`);

  const before = JSON.stringify(cameraState(camera));
  const png = await capture(scene, { width: 320, height: 200 });
  check(png.type === 'image/png', png.type);
  const image = await createImageBitmap(png);
  check(image.width === 320 && image.height === 200, `${image.width}×${image.height}`);
  const canvas = new OffscreenCanvas(320, 200);
  const context = canvas.getContext('2d');
  context.drawImage(image, 0, 0);
  for (const [x, y] of [
    [1, 1],
    [318, 1],
    [1, 198],
    [318, 198],
    [300, 20],
  ]) {
    const [r, g, b] = context.getImageData(x, y, 1, 1).data;
    check(r > 250 && g > 250 && b > 250, `pixel ${x},${y} is ${[r, g, b]}`);
  }
  await capture(scene, { camera: new Camera({ view: 'top' }) });
  check(JSON.stringify(cameraState(camera)) === before, 'a capture moved the live camera');
  window.__result = { ok: true };
} catch (error) {
  window.__result = { ok: false, error: String(error?.stack ?? error) };
}
