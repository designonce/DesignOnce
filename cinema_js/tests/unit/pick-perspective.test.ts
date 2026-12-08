// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { Camera, cameraState } from '../../src/core/camera.ts';
import { pixelRay, project } from '../../src/core/projection.ts';
import { PickScene, pickAt } from '../../src/render/pick.ts';

const identity = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];
test('off-centre perspective rays share the eye and pick the front face and edge', () => {
  const camera = new Camera({
    projection: 'perspective',
    position: [0, -40, 0],
    target: [0, 0, 0],
    up: [0, 0, 1],
    fov: 60,
  });
  camera.setViewOffset(800, 600, 100, 40, 400, 300);
  const state = cameraState(camera);
  const size = { width: 400, height: 300 };
  const scene = new PickScene();
  scene.updateBody({
    model: 'm',
    body: 'square',
    whole: true,
    faces: [
      {
        id: 'front',
        positions: new Float32Array([-10, 0, -10, 10, 0, -10, 10, 0, 10, -10, 0, 10]),
        normals: new Float32Array(12),
        triangles: new Uint32Array([0, 1, 2, 0, 2, 3]),
      },
    ],
    edges: [
      {
        id: 'right',
        points: new Float32Array([10, 0, -10, 10, 0, 10]),
        vertices: ['bottom', 'top'],
      },
    ],
    removedFaces: [],
    removedEdges: [],
    bounds: { min: [-10, 0, -10], max: [10, 0, 10] },
    closed: false,
    warnings: [],
  });
  scene.setInstances('m', 'square', [{ path: '/square', matrix: identity }]);
  const centre = project(state, size, [0, 0, 0]);
  const ray = pixelRay(state, size, centre.x, centre.y);
  assert.deepEqual(ray.origin, [0, -40, 0]);
  assert.ok(Math.abs(ray.direction[0]) < 1e-12);
  assert.ok(
    pickAt(scene, state, centre.x, centre.y, { left: 0, top: 0, ...size }).some(
      (h) => h.kind === 'face' && h.id === 'front',
    ),
  );
  const corner = project(state, size, [10, 0, 10]);
  const hits = pickAt(scene, state, corner.x, corner.y, { left: 0, top: 0, ...size });
  assert.ok(hits.some((h) => h.kind === 'vertex' && h.id === 'top'));
  assert.ok(hits.some((h) => h.kind === 'edge' && h.id === 'right'));
});

test('projected edge hierarchy skips distant segments, but keeps an edge crossing the eye', () => {
  const camera = new Camera({
    projection: 'perspective',
    position: [0, -40, 0],
    target: [0, 0, 0],
    up: [0, 0, 1],
    fov: 60,
  });
  const state = cameraState(camera);
  const size = { width: 400, height: 300 };
  const scene = new PickScene();
  const far = Array.from({ length: 500 }, (_, i) => [500 + i, 0, 0]).flat();
  scene.updateBody({
    model: 'm',
    body: 'edges',
    whole: true,
    faces: [],
    edges: [
      { id: 'far', points: new Float32Array(far), vertices: ['a', 'b'] },
      { id: 'eye', points: new Float32Array([0, -50, 0, 0, 0, 0]), vertices: ['behind', 'front'] },
      { id: 'point', points: new Float32Array([0, 0, 0]), vertices: ['front'] },
    ],
    removedFaces: [],
    removedEdges: [],
    bounds: { min: [0, -50, 0], max: [999, 0, 0] },
    closed: false,
    warnings: [],
  });
  scene.setInstances('m', 'edges', [{ path: '/one', matrix: identity }]);
  const hits = pickAt(scene, state, 200, 150, { left: 0, top: 0, ...size });
  assert.ok(hits.some((h) => h.kind === 'edge' && h.id === 'eye'));
  assert.ok(hits.some((h) => h.kind === 'vertex' && h.id === 'front'));
  assert.equal(hits.filter((h) => h.kind === 'vertex' && h.id === 'front').length, 1);
  assert.ok(!hits.some((h) => h.id === 'far'));
  const body = scene.bodies.get('m\u0000edges');
  assert.ok(body?.edgeTree);
  let reads = 0;
  const distant = body.edges.get('far');
  assert.ok(distant);
  distant.points = new Proxy(distant.points, {
    get(target, property) {
      if (typeof property === 'string' && /^\d+$/.test(property)) reads++;
      return Reflect.get(target, property, target);
    },
  });
  pickAt(scene, state, 200, 150, { left: 0, top: 0, ...size });
  assert.equal(reads, 0, 'distant segments must be rejected before reading their endpoints');
});
