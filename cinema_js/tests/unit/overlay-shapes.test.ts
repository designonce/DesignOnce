// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import * as THREE from 'three';
import type { CameraState } from '../../src/core/camera.ts';
import { project } from '../../src/core/projection.ts';
import { drawShapes, fitToPixels } from '../../src/render/overlay-shapes.ts';
import { placeCamera } from '../../src/render/scene.ts';

const ortho = (group: THREE.Group, half: number) =>
  fitToPixels(
    group,
    { width: 500, height: 500 },
    new THREE.OrthographicCamera(-half, half, half, -half),
    { direction: [0, 0, -1], up: [0, 1, 0], target: [0, 0, 0], height: half * 2 },
  );

const arrow = (arrows: 'end' | 'both') =>
  drawShapes([
    {
      type: 'line',
      points: [
        [0, 0, 0],
        [20, 0, 0],
      ],
      arrows,
      style: { color: '#ff0000' },
    },
  ]);
const isCone = (c: THREE.Object3D): c is THREE.Mesh =>
  c instanceof THREE.Mesh && c.geometry instanceof THREE.ConeGeometry;

test('moving overlay lines retain their materials while colour changes replace them', () => {
  const shapes = (end: number, color: string): Parameters<typeof drawShapes>[0] => [
    {
      type: 'line',
      points: [
        [0, 0, 0],
        [end, 0, 0],
      ],
      style: { color, width: 2 },
    },
  ];
  const first = drawShapes(shapes(10, '#ff0000'));
  const moved = drawShapes(shapes(20, '#ff0000'), first);
  const recoloured = drawShapes(shapes(20, '#0000ff'), moved);
  const a = first.children[0] as THREE.Mesh;
  const b = moved.children[0] as THREE.Mesh;
  const c = recoloured.children[0] as THREE.Mesh;
  assert.equal(b.material, a.material);
  assert.notEqual(b.geometry, a.geometry);
  assert.equal(b.geometry.getAttribute('instanceEnd').getX(0), 20);
  assert.notEqual(c.material, b.material);
});

test('an arrowhead is 22 pixels long however far the camera is', () => {
  const group = arrow('end');
  const cone = group.children.find(isCone);
  assert.ok(cone, 'the arrow has a cone');
  for (const [half, scale] of [
    [50, 4.4],
    [500, 44],
  ]) {
    // An orthographic view `2 * half` millimetres tall on 500 pixels.
    ortho(group, half);
    assert.ok(Math.abs(cone.scale.x - scale) < 1e-9, `${cone.scale.x} for a view ${2 * half} tall`);
  }
});

test('perspective arrowheads and shortened lines stay 22 pixels at two depths in a cropped capture', () => {
  const viewport = { width: 400, height: 250 };
  const distance = 100;
  const state: CameraState = {
    projection: 'perspective',
    direction: [0, 0, -1],
    up: [0, 1, 0],
    target: [0, 0, 0],
    distance,
    fov: 50,
    height: 2 * distance * Math.tan((50 * Math.PI) / 360),
    filmGauge: 35,
    filmOffset: 4,
    viewOffset: { fullWidth: 800, fullHeight: 500, x: 170, y: 100, width: 400, height: 250 },
  };
  const camera = new THREE.PerspectiveCamera();
  placeCamera(camera, state, viewport.width / viewport.height);
  for (const z of [0, 45]) {
    const group = arrow('end');
    group.position.z = z;
    fitToPixels(group, viewport, camera, state);
    const cone = group.children.find(isCone);
    const line = group.children.find((c): c is THREE.Mesh => c instanceof THREE.Mesh && !isCone(c));
    assert.ok(cone && line);
    const tip = project(state, viewport, [20, 0, z]);
    const base = project(state, viewport, [20 - cone.scale.y, 0, z]);
    const trimmed = line.geometry.getAttribute('instanceEnd').getX(0);
    assert.ok(Math.abs(tip.x - base.x - 22) < 1e-5, `${z}: cone ${tip.x - base.x}`);
    assert.ok(Math.abs(trimmed - (20 - cone.scale.y)) < 1e-5, `${z}: line ${trimmed}`);
  }
});

test('an arrowed line ends at the base of each head, so its end never shows past a tip', () => {
  const group = arrow('both');
  const line = group.children.find((c): c is THREE.Mesh => c instanceof THREE.Mesh && !isCone(c));
  assert.ok(line, 'the arrow has a line');
  // 0.2 mm a pixel: each head is 4.4 mm long.
  ortho(group, 50);
  const start = line.geometry.getAttribute('instanceStart');
  const end = line.geometry.getAttribute('instanceEnd');
  assert.ok(
    Math.abs(start.getX(0) - 4.4) < 1e-6 && Math.abs(end.getX(0) - 15.6) < 1e-6,
    `${start.getX(0)} to ${end.getX(0)}`,
  );
});

test('a line shorter than its two heads ends at its middle from both ends', () => {
  const group = drawShapes([
    {
      type: 'line',
      points: [
        [0, 0, 0],
        [2, 0, 0],
      ],
      arrows: 'both',
      style: { color: '#ff0000' },
    },
  ]);
  const line = group.children.find((c): c is THREE.Mesh => c instanceof THREE.Mesh && !isCone(c));
  assert.ok(line, 'the arrow has a line');
  // 0.2 mm a pixel: each head is 4.4 mm long, longer than half the line.
  ortho(group, 50);
  const start = line.geometry.getAttribute('instanceStart');
  const end = line.geometry.getAttribute('instanceEnd');
  assert.ok(
    Math.abs(start.getX(0) - 1) < 1e-6 && Math.abs(end.getX(0) - 1) < 1e-6,
    `${start.getX(0)} to ${end.getX(0)}`,
  );
});
