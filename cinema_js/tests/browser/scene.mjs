// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The scene and per-body buffers in a browser: a face replaced in place, a whole replace, and
// instances drawn by one InstancedMesh.

import { loadGolf, meshByFace, Scene } from '/dist/internals.js';

const IDENTITY = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];

const change = (mesh, whole, faces) => ({
  model: 'm',
  body: 'box',
  whole,
  faces,
  removedFaces: [],
  edges: [],
  removedEdges: [],
  bounds: mesh.bounds,
  closed: mesh.closed,
  warnings: mesh.warnings,
});

const check = (ok, what) => {
  if (!ok) {
    throw new Error(what);
  }
};

try {
  const golf = await loadGolf();
  const mesh = meshByFace(golf.Part.cuboid(10, 20, 30), 0.12, 15);
  const scene = new Scene(document.getElementById('view'));
  scene.setCamera({ direction: [0, 1, 0], up: [0, 0, 1], target: [0, 0, 0], height: 40 });
  check(scene.applyChanges(change(mesh, true, mesh.faces)).rebuilt, 'the first change rebuilds');
  scene.setInstances('m', 'box', [IDENTITY]);
  scene.draw();

  const gl = scene.renderer.getContext();
  const centre = () => {
    const pixel = new Uint8Array(4);
    gl.readPixels(
      gl.drawingBufferWidth >> 1,
      gl.drawingBufferHeight >> 1,
      1,
      1,
      gl.RGBA,
      gl.UNSIGNED_BYTE,
      pixel,
    );
    return pixel;
  };
  const pixel = centre();
  const [r, g, b] = pixel;
  check(r < 250 && Math.max(r, g, b) - Math.min(r, g, b) < 40, `centre pixel ${[...pixel]}`);

  // A body drawn opaque, then given an opacity below 1, is drawn see-through: its shader is rebuilt.
  scene.setFaceStyle('m', 'box', {}, { color: '#d02020', opacity: 1, visible: true });
  scene.draw();
  const opaque = [...centre()];
  scene.setFaceStyle('m', 'box', {}, { color: '#d02020', opacity: 0.2, visible: true });
  scene.draw();
  const faded = [...centre()];
  check(
    opaque.slice(0, 3).reduce((sum, v, i) => sum + Math.abs(v - faded[i]), 0) > 60,
    `an opaque body faded to 0.2 is drawn see-through: ${opaque} then ${faded}`,
  );
  scene.setFaceStyle('m', 'box', {}, { color: '', opacity: 1, visible: true });

  // One face replaced by a face of the same size: written in place, nothing else.
  const face = mesh.faces[2];
  const moved = { ...face, positions: face.positions.map((v) => v * 1.0001) };
  const result = scene.applyChanges(change(mesh, false, [moved]));
  const slot = scene.buffers('m', 'box').faces().get(face.id);
  check(!result.rebuilt, 'a face change does not rebuild');
  check(
    JSON.stringify(result.uploaded) ===
      JSON.stringify([
        [slot.vStart, slot.vCount],
        [slot.iStart, slot.iCount],
      ]),
    `uploaded ${JSON.stringify(result.uploaded)}`,
  );
  check(scene.applyChanges(change(mesh, true, mesh.faces)).rebuilt, 'whole: true rebuilds');

  const shifted = [...IDENTITY];
  shifted[12] = 20;
  scene.setInstances('m', 'box', [IDENTITY, shifted]);
  const object = scene.object('m', 'box');
  check(object.isInstancedMesh && object.count === 2, 'two instances use one InstancedMesh');
  scene.draw();
  window.__result = { ok: true };
} catch (error) {
  window.__result = { ok: false, error: String(error?.stack ?? error) };
}
