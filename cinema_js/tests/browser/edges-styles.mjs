// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// CAD edges and styles in a browser. The camera looks along +y with z up, 120 mm high on a 400×300
// canvas: 2.5 px per mm, the origin at pixel (200, 150).

import { loadGolf, meshByFace, Scene, sampleEdges } from '/dist/internals.js';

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
// The face the camera sees: its outward normal is -y.
const front = box
  .faces()
  .to_array()
  .find((f) => f.centre(box)[1] < -9)
  .id();

/** A fresh scene with the box at the given x positions. */
const sceneWith = (xs) => {
  const canvas = document.createElement('canvas');
  canvas.style.cssText = `width:${W}px;height:${H}px;display:block`;
  document.body.append(canvas);
  const scene = new Scene(canvas);
  scene.resize(W, H);
  scene.setCamera({ direction: [0, 1, 0], up: [0, 0, 1], target: [0, 0, 0], height: 120 });
  scene.applyChanges(changes);
  scene.setInstances('m', 'box', xs.map(at));
  return scene;
};

/** The picture as RGBA rows, top row first. */
const picture = (scene) => {
  scene.draw();
  const gl = scene.renderer.getContext();
  const w = gl.drawingBufferWidth;
  const h = gl.drawingBufferHeight;
  const raw = new Uint8Array(w * h * 4);
  gl.readPixels(0, 0, w, h, gl.RGBA, gl.UNSIGNED_BYTE, raw);
  const px = (x, y) => {
    const i = ((h - 1 - y) * w + x) * 4;
    return [raw[i], raw[i + 1], raw[i + 2]];
  };
  return { w, h, px };
};

const white = ([r, g, b]) => r > 245 && g > 245 && b > 245;
const dark = ([r, g, b]) => r + g + b < 300;

/** The pixels that differ between two pictures, as [x, y]. */
const changed = (a, b) => {
  const out = [];
  for (let y = 0; y < a.h; y += 1) {
    for (let x = 0; x < a.w; x += 1) {
      const p = a.px(x, y);
      const q = b.px(x, y);
      if (Math.abs(p[0] - q[0]) + Math.abs(p[1] - q[1]) + Math.abs(p[2] - q[2]) > 30) {
        out.push([x, y]);
      }
    }
  }
  return out;
};

try {
  check(window.devicePixelRatio === 1, `device pixel ratio ${window.devicePixelRatio}`);

  // A 3 px edge: the box's right side, x = 5 mm, is at pixel 212.5.
  const lines = sceneWith([0]);
  lines.setEdgeStyle('m', 'box', undefined, { strokeWidth: 3 });
  const thick = picture(lines);
  const across = [];
  for (let x = 205; x < 222; x += 1) {
    across.push(dark(thick.px(x, 150)) ? 1 : 0);
  }
  const width = across.reduce((a, b) => a + b, 0);
  check(width >= 2 && width <= 4, `edge width ${width}: ${across.join('')}`);

  // Colouring the front face changes only pixels inside it (x 187.5 to 212.5, y 112.5 to 187.5).
  const plain = picture(sceneWith([0]));
  const coloured = sceneWith([0]);
  coloured.setFaceStyle('m', 'box', { face: front }, { color: '#dd3333' });
  const diff = changed(plain, picture(coloured));
  check(diff.length > 500, `colouring changed ${diff.length} pixels`);
  check(
    diff.every(([x, y]) => x >= 186 && x <= 214 && y >= 111 && y <= 189),
    'colouring changed pixels outside the face',
  );

  // A style on /1 of two instances (x 0 and x 40 mm, pixel 300) changes only that instance.
  const pair = picture(sceneWith([0, 40]));
  const styled = sceneWith([0, 40]);
  styled.setFaceStyle('m', 'box', { instance: 1 }, { color: '#2255ee' });
  const moved = changed(pair, picture(styled));
  check(moved.length > 500, `the instance style changed ${moved.length} pixels`);
  check(
    moved.every(([x]) => x >= 285),
    'the instance style changed the other instance',
  );

  // `surface: 'edges'` shows the background where the face was.
  const edgesOnly = sceneWith([0]);
  edgesOnly.setFaceStyle('m', 'box', {}, { surface: 'edges' });
  const bare = picture(edgesOnly);
  check(white(bare.px(200, 150)), `centre ${bare.px(200, 150)}`);
  check(dark(bare.px(212, 150)) || dark(bare.px(213, 150)), 'the edges are still drawn');

  // `position: [0, 0, 40]` moves the instance up the screen by 40 mm, 100 px.
  const lift = sceneWith([0]);
  const before = picture(lift);
  lift.setOffset('m', 'box', 0, { position: [0, 0, 40], rotation: [0, 0, 0] });
  const after = picture(lift);
  const top = (p) => {
    for (let y = 0; y < p.h; y += 1) {
      if (!white(p.px(200, y))) {
        return y;
      }
    }
    return -1;
  };
  const shift = top(before) - top(after);
  check(Math.abs(shift - 100) <= 2, `moved ${shift} px`);
  window.__result = { ok: true };
} catch (error) {
  window.__result = { ok: false, error: String(error?.stack ?? error) };
}
