// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The ground grid: on the plane through zero across the up axis, a line every 20 mm at 100 mm over
// 300 px, the axes in their colours, faded far from the target and edge on, behind opaque models
// and in front of see-through ones, in both projections, and never in a capture.

import { createViewer } from '/dist/cinema.js';
import { capture, loadGolf, meshByFace, Scene } from '/dist/internals.js';

const W = 400;
const H = 300;
let stage = 'load golf';
setTimeout(() => {
  if (!window.__result) window.__result = { ok: false, error: `timed out: ${stage}` };
}, 45000);

const check = (ok, what) => {
  if (!ok) throw new Error(`${stage}: ${what}`);
};
const translation = (x, y, z) => [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, x, y, z, 1];
const unit = (v) => {
  const l = Math.hypot(...v);
  return v.map((x) => x / l);
};

try {
  const golf = await loadGolf();
  const mesh = meshByFace(golf.Part.cuboid(10, 20, 30), 0.12, 15);
  const scene = new Scene(document.getElementById('view'));
  scene.resize(W, H);
  const gl = scene.renderer.getContext();
  const ratio = gl.drawingBufferWidth / W;

  /** Draws now and reads the canvas, rows from the top, in device px. */
  const read = () => {
    scene.draw();
    const w = gl.drawingBufferWidth;
    const h = gl.drawingBufferHeight;
    const raw = new Uint8Array(w * h * 4);
    gl.readPixels(0, 0, w, h, gl.RGBA, gl.UNSIGNED_BYTE, raw);
    const at = (x, y) => {
      const i = 4 * ((h - 1 - Math.round(y * ratio)) * w + Math.round(x * ratio));
      return [...raw.subarray(i, i + 4)];
    };
    return { w, h, raw, at };
  };
  /** The picture with the grid off and on, with `camera` and the up axis. */
  const pair = (camera, upAxis = 'z') => {
    scene.setCamera(camera);
    scene.setGrid(false, upAxis);
    const off = read();
    scene.setGrid(true, upAxis);
    const on = read();
    return { off, on };
  };
  /** How many device pixels differ, where `keep(x, y)` in CSS px says so. */
  const changed = ({ off, on }, keep = () => true) => {
    let count = 0;
    for (let y = 0; y < off.h; y++)
      for (let x = 0; x < off.w; x++) {
        if (!keep(x / ratio, (off.h - 1 - y) / ratio)) continue;
        const i = 4 * (y * off.w + x);
        if (
          off.raw[i] !== on.raw[i] ||
          off.raw[i + 1] !== on.raw[i + 1] ||
          off.raw[i + 2] !== on.raw[i + 2]
        )
          count++;
      }
    return count;
  };
  const same = (a, b) => a.slice(0, 3).every((v, i) => v === b[i]);

  stage = 'top view, Z up';
  const top = { direction: [0, 0, -1], up: [0, 1, 0], target: [0, 0, 0], height: 100 };
  const flat = pair(top);
  check(changed(flat) > 2000, `${changed(flat)} pixels changed`);
  // 100 mm over 300 px: 40 px is 13.3 mm, so a line every 20 mm, 60 px. Along y = 25 mm (row 75),
  // lines at x = 20, 80, ... 380 px, and nothing half way between them.
  for (let k = -3; k <= 3; k++) {
    const line = 200 + 60 * k;
    const hit = [-2, -1, 0, 1, 2].some(
      (d) => !same(flat.on.at(line + d, 75), flat.off.at(line + d, 75)),
    );
    check(hit, `no line at x = ${line} px`);
    if (k < 3) {
      const gap = line + 30;
      const clear = [-4, 0, 4].every((d) =>
        same(flat.on.at(gap + d, 75), flat.off.at(gap + d, 75)),
      );
      check(clear, `a line half way between, at x = ${gap} px`);
    }
  }
  // The X axis is red, the Y axis green.
  const reddest = Math.max(
    ...[-2, -1, 0, 1].map((d) => {
      const [r, g, b] = flat.on.at(110, 150 + d);
      return r - Math.max(g, b);
    }),
  );
  check(reddest > 40, `the X axis is not red: ${reddest}`);
  const greenest = Math.max(
    ...[-2, -1, 0, 1].map((d) => {
      const [r, g, b] = flat.on.at(200 + d, 75);
      return g - Math.max(r, b);
    }),
  );
  check(greenest > 20, `the Y axis is not green: ${greenest}`);
  scene.setGrid(false, 'z');
  check(same(read().at(200, 75), flat.off.at(200, 75)), 'the grid stayed after it was turned off');

  stage = 'edge on';
  const edge = pair({ direction: [1, 0, 0], up: [0, 0, 1], target: [0, 0, 0], height: 100 });
  check(changed(edge) === 0, `${changed(edge)} pixels changed`);

  stage = 'Y up';
  const front = { direction: [0, -1, 0], up: [0, 0, -1], target: [0, 0, 0], height: 100 };
  const yUp = pair(front, 'y');
  check(changed(yUp) > 2000, `${changed(yUp)} pixels changed on XZ`);
  const bluest = Math.max(
    ...[-2, -1, 0, 1].map((d) => {
      const [r, g, b] = yUp.on.at(200 + d, 75);
      return b - Math.max(r, g);
    }),
  );
  check(bluest > 20, `the Z axis is not blue: ${bluest}`);
  // The same camera with Z up looks along the XY plane: nothing.
  const zUp = pair(front, 'z');
  check(changed(zUp) === 0, `${changed(zUp)} pixels changed on XY seen edge on`);

  stage = 'distance fade';
  // 10° above the plane, 50 mm up the picture is 288 mm along it: beyond two view heights.
  const s = Math.sin((10 * Math.PI) / 180);
  const c = Math.cos((10 * Math.PI) / 180);
  const low = pair({ direction: [0, c, -s], up: [0, s, c], target: [0, 0, 0], height: 100 });
  check(changed(low, (_, y) => y < 10 || y > H - 10) === 0, 'the grid shows past two heights');
  check(changed(low, (_, y) => Math.abs(y - H / 2) < 30) > 500, 'no grid round the target');

  stage = 'opaque model above the plane';
  const change = {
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
  };
  scene.applyChanges(change);
  const [cx, cy] = [0, 1].map((k) => (mesh.bounds.min[k] + mesh.bounds.max[k]) / 2);
  const bottom = mesh.bounds.min[2];
  // The box stands 100 mm over the ground, centred on the Z axis.
  scene.setInstances('m', 'box', [translation(-cx, -cy, 100 - bottom)]);
  const above = { ...top, target: [0, 0, 120] };
  // The box is 10 × 20 mm: 30 × 60 px round the middle. The plane is past the far plane, which
  // fits the box alone.
  const inside = (x, y) => Math.abs(x - 200) < 10 && Math.abs(y - 150) < 25;
  const outside = (x, y) => Math.abs(x - 200) > 25 || Math.abs(y - 150) > 40;
  const covered = pair(above);
  check(changed(covered, inside) === 0, 'the grid shows through an opaque box');
  check(changed(covered, outside) > 2000, 'the grid past the far plane is not drawn');
  stage = 'below the plane, looking up';
  const under = pair({ direction: [0, 0, 1], up: [0, 1, 0], target: [0, 0, 120], height: 100 });
  check(changed(under, inside) > 20, 'the grid in front of the box is hidden');

  stage = 'see-through model';
  scene.setFaceStyle('m', 'box', {}, { color: '#d02020', opacity: 0.3, visible: true });
  const seen = pair(above);
  check(changed(seen, inside) > 20, 'the grid does not show through a see-through box');
  scene.setFaceStyle('m', 'box', {}, { color: '', opacity: 1, visible: true });

  stage = 'capture';
  scene.setCamera(above);
  scene.setGrid(true, 'z');
  scene.draw();
  const pixels = async () => {
    const png = await capture(scene, { width: W, height: H });
    const bitmap = await createImageBitmap(png);
    const context = new OffscreenCanvas(W, H).getContext('2d');
    context.drawImage(bitmap, 0, 0);
    return context.getImageData(0, 0, W, H).data;
  };
  const withGrid = await pixels();
  scene.setGrid(false, 'z');
  const withoutGrid = await pixels();
  check(
    withGrid.every((v, i) => v === withoutGrid[i]),
    'a capture with the grid on differs from one with it off',
  );
  scene.setGrid(true, 'z');
  check(changed({ off: covered.off, on: read() }, outside) > 2000, 'a capture left the grid off');

  stage = 'perspective';
  scene.setInstances('m', 'box', []);
  const view = {
    projection: 'perspective',
    fov: 50,
    direction: unit([0, 1, -0.2]),
    up: [0, 0, 1],
    target: [0, 0, 0],
    height: 100,
    // As `cameraState` gives it: the eye's distance for a 100 mm target plane at 50°.
    distance: 100 / (2 * Math.tan((25 * Math.PI) / 180)),
  };
  const persp = pair(view);
  check(scene.camera.isPerspectiveCamera, 'the camera is not perspective');
  check(changed(persp) > 2000, `${changed(persp)} pixels changed`);
  // The top of the picture looks above the horizon.
  check(changed(persp, (_, y) => y < 20) === 0, 'the grid shows above the horizon');
  // Rows 104 to 108 see the plane 206 to 274 mm from the target, past the two view heights an
  // orthographic view fades by, but the view there is 260 mm high: the grid shows.
  const far = changed(persp, (_, y) => y > 103 && y < 109);
  check(far > 60, `${far} pixels changed past two view heights in perspective`);
  const ySide = pair({ ...view, direction: unit([0, -0.2, 1]), up: [0, 1, 0] }, 'y');
  check(changed(ySide) > 2000, `${changed(ySide)} pixels changed with Y up`);
  scene.dispose();

  stage = 'viewer option';
  const viewer = createViewer(document.getElementById('viewer'), { grid: true, viewCube: false });
  const frame = () =>
    new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
  const gridMesh = () => {
    let found;
    viewer.three.scene.traverse((o) => {
      if (o.name === 'cinema grid') found = o;
    });
    return found;
  };
  await frame();
  check(viewer.grid === true, 'the option is not on');
  check(gridMesh()?.visible === true, 'the viewer does not draw the grid');
  viewer.grid = false;
  await frame();
  check(gridMesh()?.visible === false, 'the viewer still draws the grid');
  viewer.dispose();

  window.__result = { ok: true };
} catch (error) {
  window.__result = { ok: false, error: String(error?.stack ?? error) };
}
