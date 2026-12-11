// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import {
  Camera,
  CameraResolver,
  Controls,
  cameraState,
  capture,
  defaultBindings,
  loadGolf,
  meshByFace,
  PickScene,
  pixelRay,
  project,
  Scene,
  sampleEdges,
} from '/dist/internals.js';

const check = (ok, message) => {
  if (!ok) throw new Error(message);
};
const identity = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];
const stage = 'load golf';
setTimeout(() => {
  if (!window.__result) window.__result = { ok: false, error: `timed out: ${stage}` };
}, 45000);
let scene;
try {
  const golf = await loadGolf();
  const mesh = meshByFace(golf.Part.cuboid(10, 20, 30), 0.12, 15);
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
  scene = new Scene(document.getElementById('view'));
  scene.applyChanges(change);
  scene.setInstances('m', 'box', [identity]);
  const camera = new Camera({
    projection: 'perspective',
    fov: 60,
    target: [0, 0, 0],
    position: [0, -80, 0],
    up: [0, 0, 1],
  });
  const width = 640,
    height = 480;
  camera.setViewOffset(800, 600, 100, 30, 640, 480);
  const state = cameraState(camera);
  scene.setCamera(state);
  check(scene.camera.isPerspectiveCamera, 'the live camera is not perspective');
  scene.fitDepth(scene.camera, state);
  const firstFar = scene.camera.far;
  const cachedBounds = scene.perspectiveBounds;
  // A camera-only update keeps the world bounds; a placement must invalidate them.
  scene.fitDepth(scene.camera, { ...state, height: state.height * 1.1 });
  check(scene.perspectiveBounds === cachedBounds, 'camera-only fit rebuilt world bounds');
  check(scene.camera.far === firstFar, 'camera-only depth changed the world bounds');
  scene.setOffset('m', 'box', 0, { position: [0, 500, 0], rotation: [0, 0, 0] });
  scene.fitDepth(scene.camera, state);
  check(scene.perspectiveBounds !== cachedBounds, 'offset did not invalidate world bounds');
  check(scene.camera.far > firstFar + 100, 'offset did not update the depth range');
  scene.setOffset('m', 'box', 0, { position: [0, 0, 0], rotation: [0, 0, 0] });
  scene.fitDepth(scene.camera, state);
  const liveEye = scene.camera.position.clone();
  check(liveEye.distanceTo({ x: 0, y: -80, z: 0 }) < 1e-6, 'the live camera moved the eye');
  const png = await capture(scene, { camera, width, height });
  const bitmap = await createImageBitmap(png);
  check(bitmap.width === width && bitmap.height === height, 'wrong capture size');
  const canvas = new OffscreenCanvas(width, height);
  const context = canvas.getContext('2d');
  context.drawImage(bitmap, 0, 0);
  const front = mesh.bounds.min[1];
  const z = (mesh.bounds.min[2] + mesh.bounds.max[2]) / 2;
  const a = project(state, { width, height }, [mesh.bounds.min[0], front, z]);
  const b = project(state, { width, height }, [mesh.bounds.max[0], front, z]);
  const y = Math.round(a.y);
  const coloured = (x) => {
    const [r, g, blue] = context.getImageData(x, y, 1, 1).data;
    return r < 245 || g < 245 || blue < 245;
  };
  const indices = Array.from({ length: width }, (_, x) => x).filter(coloured);
  check(indices.length > 10, 'box did not draw');
  check(Math.abs(indices[0] - a.x) <= 1.5, `left corner: ${indices[0]} vs ${a.x}`);
  check(Math.abs(indices.at(-1) - b.x) <= 1.5, `right corner: ${indices.at(-1)} vs ${b.x}`);
  const ray = pixelRay(state, { width, height }, (a.x + b.x) / 2, y);
  check(Math.abs(ray.origin[1] + 80) < 1e-6, 'ray does not start at the eye');
  const picks = new PickScene();
  picks.updateBody(change);
  picks.setInstances('m', 'box', [{ path: '/box', matrix: identity }]);
  const { pickAt } = await import('/dist/internals.js');
  const hits = pickAt(picks, state, (a.x + b.x) / 2, y, { left: 0, top: 0, width, height });
  check(
    hits.some((hit) => hit.kind === 'face' && Math.abs(hit.point[1] - front) < 0.1),
    'pickAt missed front face',
  );
  // CAD edges compile and draw with a per-depth bias under the perspective lens.
  scene.applyChanges({ ...change, edges: sampleEdges(golf.Part.cuboid(10, 20, 30), 0.12) });
  const edged = await capture(scene, { camera, width, height });
  check(edged.size > 0, 'perspective CAD edges did not render');
  // A section cap uses the same perspective projection and depth as the surface.
  scene.setSections([
    {
      plane: [0, 1, 0, 0],
      models: null,
      cap: '#d02020',
      keepEdges: false,
      show: false,
      outline: null,
    },
  ]);
  const cut = await createImageBitmap(await capture(scene, { camera, width, height }));
  context.drawImage(cut, 0, 0);
  const [red, green, blue] = context.getImageData(Math.round((a.x + b.x) / 2), y, 1, 1).data;
  check(red > green + 60 && red > blue + 60, `perspective section cap: ${red},${green},${blue}`);
  // Exercise page-owned wheel and pointer controls against the actual picked box.
  const host = {
    viewport: () => ({ width, height }),
    bounds: () => mesh.bounds,
    pixelRatio: () => 1,
    reducedMotion: () => false,
    centreHit: () => null,
    cursorHit: (x, y) =>
      pickAt(picks, cameraState(camera), x, y, { left: 0, top: 0, width, height })[0]?.point ??
      null,
    pivot: () => {},
    options: () => ({
      orbitSensitivity: 1,
      orbitPivot: 'modelCenter',
      modelClickPivot: false,
      zoomToCursor: true,
      minHeight: 0.01,
      maxHeight: 1000,
      zoomOutLimit: 0,
      panLimit: 0,
      navigationAnimation: 0,
      upAxis: 'z',
      motionSmoothing: 'none',
    }),
  };
  const controls = new Controls(camera, host);
  const resolver = new CameraResolver({
    bindings: defaultBindings,
    platform: 'other',
    preparePress: (press) => controls.preparePress(press),
  });
  const send = (event, now) => {
    const input = {
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
      ...event,
      ...(event.type.startsWith('pointer')
        ? {
            buttons:
              event.type === 'pointerup' ? 0 : event.button === 2 ? 2 : event.button === 1 ? 4 : 1,
          }
        : {}),
    };
    for (const command of resolver.handle(input, now)) controls.action(command, now);
  };
  const cursorX = (a.x + b.x) / 2;
  const surface = host.cursorHit(cursorX, y);
  check(surface, 'no cursor surface before dolly');
  const lens = camera.fov;
  send({ type: 'wheel', x: cursorX, y, deltaY: -100 }, 1000);
  check(camera.fov === lens, 'wheel changed the lens');
  let point = project(cameraState(camera), { width, height }, surface);
  check(Math.hypot(point.x - cursorX, point.y - y) < 0.01, 'wheel moved cursor surface');
  const pointer = {
    id: 1,
    device: 'mouse',
    button: 1,
    shiftKey: false,
    ctrlKey: false,
    altKey: false,
    metaKey: false,
  };
  send({ ...pointer, type: 'pointerdown', x: cursorX, y }, 1010);
  send({ ...pointer, type: 'pointermove', x: cursorX + 20, y: y + 10 }, 1020);
  send({ ...pointer, type: 'pointerup', x: cursorX + 20, y: y + 10 }, 1030);
  point = project(cameraState(camera), { width, height }, surface);
  check(Math.hypot(point.x - cursorX - 20, point.y - y - 10) < 0.01, 'pan moved cursor surface');
  const orbitPointer = { ...pointer, button: 2 };
  send({ ...orbitPointer, type: 'pointerdown', x: cursorX + 20, y: y + 10 }, 1040);
  const orbitPoint = project(cameraState(camera), { width, height }, [0, 0, 0]);
  send({ ...orbitPointer, type: 'pointermove', x: cursorX + 50, y: y + 20 }, 1050);
  const afterOrbit = project(cameraState(camera), { width, height }, [0, 0, 0]);
  check(
    Math.hypot(orbitPoint.x - afterOrbit.x, orbitPoint.y - afterOrbit.y) < 0.01,
    'orbit moved pivot',
  );
  scene.setCamera(cameraState(camera));
  check((await capture(scene, { camera, width, height })).size > 0, 'controlled view did not draw');
  // Swapping projections must not leave either renderer or tools on the old camera.
  camera.projection = 'orthographic';
  scene.setCamera(cameraState(camera));
  check(scene.camera.isOrthographicCamera, 'live projection did not switch back');
  camera.projection = 'perspective';
  scene.setCamera(cameraState(camera));
  check(scene.camera.isPerspectiveCamera, 'live projection did not switch again');
  window.__result = { ok: true };
} catch (error) {
  window.__result = { ok: false, error: String(error?.stack ?? error) };
} finally {
  scene?.dispose();
}
