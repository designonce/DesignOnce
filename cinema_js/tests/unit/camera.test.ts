// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { Camera, type CameraHost, cameraState } from '../../src/core/camera.ts';
import { namedView } from '../../src/core/navigation.ts';
import { type Box, VIEW_NAMES } from '../../src/core/views.ts';

const near = (a: readonly number[], b: readonly number[]) =>
  a.every((v, i) => Math.abs(v - b[i]) < 1e-9);

const cube: Box = { min: [-1, -1, -1], max: [1, 1, 1] };

function host(): CameraHost {
  return { bounds: () => cube, aspect: () => 1, upAxis: () => 'z', changed: () => {} };
}

test("named views follow Cinema's axes", () => {
  const front = namedView('front', 'z');
  assert.ok(near(front.direction, [0, 1, 0]) && near(front.up, [0, 0, 1]));
  const top = namedView('top', 'z');
  assert.ok(near(top.direction, [0, 0, -1]) && near(top.up, [0, 1, 0]));
  const iso = namedView('iso', 'z');
  const corner = namedView('front-top-right', 'z');
  assert.ok(near(iso.direction, corner.direction) && near(iso.up, corner.up));
  assert.equal(VIEW_NAMES.length, 27);
});

test('position and lookAt set the direction', () => {
  const camera = new Camera();
  camera.attach(host());
  camera.position.set(0, -10, 0);
  camera.lookAt([0, 0, 0]);
  assert.ok(near(cameraState(camera).direction, [0, 1, 0]));
});

test('camera revision tracks observable changes, including atomic setState', () => {
  const camera = new Camera();
  const initial = camera.revision;
  camera.target.x = 4;
  assert.equal(camera.revision, initial + 1);
  camera.setState({ ...cameraState(camera), target: [1, 2, 3] });
  assert.equal(camera.revision, initial + 2);
  camera.setViewOffset(400, 300, 0, 0, 200, 150);
  assert.equal(camera.revision, initial + 3);
});

test('zoom is the fitted height divided by the height', () => {
  const camera = new Camera();
  camera.attach(host());
  camera.height = 50;
  camera.fit();
  assert.equal(camera.zoom, 1);
  camera.height /= 2;
  assert.ok(Math.abs(camera.zoom - 2) < 1e-9);
});

test('a camera saves and restores as JSON', () => {
  const camera = new Camera({ target: [1, 2, 3], height: 40 });
  const copy = Camera.fromJSON(JSON.parse(JSON.stringify(camera)));
  assert.ok(near(cameraState(copy).target, [1, 2, 3]));
  assert.equal(copy.height, 40);
  assert.ok(near(cameraState(copy).direction, cameraState(camera).direction));
});

test('the position is where nothing shown is behind the camera', () => {
  const camera = new Camera();
  camera.attach(host());
  camera.set({ target: [0, 0, 0], height: 10 });
  const p = camera.position;
  const distance = Math.hypot(p.x, p.y, p.z);
  assert.ok(Math.abs(distance - (Math.sqrt(3) + 1)) < 1e-9);
});
