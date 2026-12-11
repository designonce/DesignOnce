// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { sphereInsideViewport } from '../../src/core/box-viewport.ts';
import { Camera, cameraState } from '../../src/core/camera.ts';
import type { NavigationView } from '../../src/core/navigation.ts';
import { project, unproject } from '../../src/core/projection.ts';
import { interpolateView } from '../../src/core/smoothing.ts';
import { Controls, NavigationInput as Navigation } from './action-controls.ts';

const viewport = { width: 400, height: 300 };
const box = { min: [-5, -5, -5] as const, max: [5, 5, 5] as const };
const pointer = {
  id: 1,
  device: 'mouse' as const,
  button: 2,
  buttons: 2,
  shiftKey: false,
  ctrlKey: false,
  altKey: false,
  metaKey: false,
};
const close = (a: number, b: number, message: string) =>
  assert.ok(Math.abs(a - b) < 1e-7, `${message}: ${a} != ${b}`);
function setup() {
  const camera = new Camera({
    projection: 'perspective',
    fov: 60,
    target: [0, 0, 0],
    position: [0, -80, 0],
    up: [0, 0, 1],
  });
  const view = (hit: [number, number, number] | null = null): NavigationView => ({
    camera: cameraState(camera),
    ...viewport,
    bounds: box,
    upAxis: 'z',
    reducedMotion: false,
    orbitSensitivity: 1,
    zoomToCursor: true,
    minHeight: 1,
    maxHeight: 1000,
    navigationAnimation: 0,
    pivotHit: null,
    cursorHit: hit,
  });
  const nav = new Navigation();
  const apply = (
    event: Parameters<Navigation['handle']>[0],
    hit: [number, number, number] | null = null,
  ) => {
    const next = nav.handle(event, view(hit), 1000).camera;
    if (next) camera.setState(next);
  };
  return { camera, apply };
}

test('perspective pan keeps a point at the pivot depth under the pointer', () => {
  const { camera, apply } = setup();
  const point = unproject(cameraState(camera), viewport, 230, 120, 80);
  apply({ ...pointer, type: 'pointerdown', button: 1, buttons: 4, x: 230, y: 120 });
  apply({ ...pointer, type: 'pointermove', button: 1, buttons: 4, x: 260, y: 140 });
  const after = project(cameraState(camera), viewport, point);
  close(after.x, 260, 'pan x');
  close(after.y, 140, 'pan y');
});

test('wheel dolly has a fixed lens, anchors a picked surface and stops before it', () => {
  const { camera, apply } = setup();
  const surface = unproject(cameraState(camera), viewport, 270, 120, 70);
  const fov = camera.fov;
  for (let i = 0; i < 500; i++) apply({ type: 'wheel', x: 270, y: 120, deltaY: -100 }, surface);
  const image = project(cameraState(camera), viewport, surface);
  close(image.x, 270, 'surface x');
  close(image.y, 120, 'surface y');
  assert.equal(camera.fov, fov);
  assert.ok(Math.hypot(...camera.position.toArray().map((v, i) => v - surface[i])) >= 0.01 - 1e-7);
});

test('infinity dolly advances target at minimum distance without changing fov', () => {
  const { camera, apply } = setup();
  const fov = camera.fov;
  for (let i = 0; i < 600; i++) apply({ type: 'wheel', x: 200, y: 150, deltaY: -100 });
  assert.ok(camera.target.y > 0, 'the target goes through its old position');
  assert.ok(camera.position.y > camera.target.y - 1);
  assert.equal(camera.fov, fov);
});

test('an orbit about an off-axis hit keeps it at the same screen pixel', () => {
  const { camera, apply } = setup();
  const pivot = unproject(cameraState(camera), viewport, 260, 130, 70);
  const before = project(cameraState(camera), viewport, pivot);
  // The navigation takes a hit on the press.
  const nav = new Navigation();
  const view: NavigationView = {
    camera: cameraState(camera),
    ...viewport,
    bounds: box,
    upAxis: 'z',
    reducedMotion: false,
    orbitSensitivity: 1,
    zoomToCursor: true,
    minHeight: 1,
    maxHeight: 1000,
    navigationAnimation: 0,
    pivotHit: pivot,
  };
  nav.handle({ ...pointer, type: 'pointerdown', x: 260, y: 130 }, view, 0);
  const next = nav.handle({ ...pointer, type: 'pointermove', x: 300, y: 150 }, view, 1).camera;
  assert.ok(next);
  camera.setState(next);
  const after = project(cameraState(camera), viewport, pivot);
  close(after.x, before.x, 'orbit x');
  close(after.y, before.y, 'orbit y');
  void apply;
});

test('auto pivot checks perspective side planes including a cropped view', () => {
  const { camera } = setup();
  assert.equal(sphereInsideViewport(box, cameraState(camera), viewport), true);
  camera.setViewOffset(800, 600, 0, 0, 200, 150);
  assert.equal(sphereInsideViewport(box, cameraState(camera), viewport), false);
});

test('two fingers pan, roll and dolly together without changing fov', () => {
  const { camera, apply } = setup();
  apply({ ...pointer, type: 'pointerdown', device: 'touch', x: 170, y: 150 });
  apply({ ...pointer, type: 'pointerdown', device: 'touch', id: 2, x: 230, y: 150 });
  const anchor = unproject(cameraState(camera), viewport, 200, 150, 80);
  apply({
    type: 'touchpair',
    contacts: [
      { id: 1, x: 170, y: 150 },
      { id: 2, x: 230, y: 150 },
    ],
  });
  apply({
    type: 'touchpair',
    contacts: [
      { id: 1, x: 165, y: 155 },
      { id: 2, x: 245, y: 175 },
    ],
  });
  const after = project(cameraState(camera), viewport, anchor);
  close(after.x, 205, 'pinch pan x');
  close(after.y, 165, 'pinch pan y');
  assert.equal(camera.fov, 60);
  assert.ok(camera.height < 2 * 80 * Math.tan(Math.PI / 6));
  assert.notDeepEqual(camera.up.toArray(), [0, 0, 1]);
});

test('a touch pair anchors the old midpoint even when the new midpoint also hits the face', () => {
  const { camera, apply } = setup();
  const old = unproject(cameraState(camera), viewport, 200, 150, 75);
  apply({ ...pointer, type: 'pointerdown', device: 'touch', x: 170, y: 150 });
  apply({ ...pointer, type: 'pointerdown', device: 'touch', id: 2, x: 230, y: 150 });
  apply({
    type: 'touchpair',
    contacts: [
      { id: 1, x: 170, y: 150 },
      { id: 2, x: 230, y: 150 },
    ],
  });
  apply(
    {
      type: 'touchpair',
      contacts: [
        { id: 1, x: 220, y: 150 },
        { id: 2, x: 280, y: 150 },
      ],
    },
    old,
  );
  close(project(cameraState(camera), viewport, old).x, 250, 'old midpoint anchor');
});

test('dolly caps eye travel at the minimum height before moving', () => {
  const { camera } = setup();
  camera.position = [0, -10, 0];
  camera.fov = 50;
  const nav = new Navigation();
  const next = nav.handle(
    { type: 'wheel', x: 200, y: 150, deltaY: -1800 },
    {
      camera: cameraState(camera),
      ...viewport,
      bounds: box,
      upAxis: 'z',
      reducedMotion: false,
      orbitSensitivity: 1,
      zoomToCursor: true,
      minHeight: 4,
      maxHeight: 1000,
      navigationAnimation: 0,
      pivotHit: null,
      cursorHit: [0, 0, 0],
    },
    1000,
  ).camera;
  assert.ok(next);
  const eyeY = next.target[1] - (next.distance as number);
  assert.ok(eyeY <= -4 / (2 * Math.tan((25 * Math.PI) / 180)) + 1e-7, `eye: ${eyeY}`);
});

test('perspective smoothing interpolates eye distance geometrically and keeps the lens', () => {
  const { camera } = setup();
  const start = cameraState(camera);
  const end = { ...start, distance: 5, height: 2 * 5 * Math.tan(Math.PI / 6) };
  const middle = interpolateView(start, end, 0.5);
  close(middle.distance as number, 20, 'geometric distance');
  close(middle.fov as number, 60, 'fixed lens');
  assert.ok((middle.distance as number) > 5);
});

test('auto pivot stays sticky through a perspective orbit and changes after zoom', () => {
  const camera = new Camera({
    projection: 'perspective',
    fov: 60,
    target: [0, 0, 0],
    position: [0, -80, 0],
  });
  const pivots: Array<readonly number[] | null> = [];
  const controls = new Controls(camera, {
    viewport: () => viewport,
    bounds: () => box,
    pixelRatio: () => 1,
    reducedMotion: () => false,
    centreHit: () => [1, 0, 0],
    cursorHit: () => null,
    pivot: (p) => pivots.push(p),
    options: () => ({
      orbitSensitivity: 1,
      orbitPivot: 'auto',
      modelClickPivot: false,
      zoomToCursor: false,
      minHeight: 0.01,
      maxHeight: 1000,
      zoomOutLimit: 0,
      panLimit: 0,
      navigationAnimation: 0,
      upAxis: 'z',
      motionSmoothing: 'none',
    }),
  });
  const drag = (now: number) => {
    controls.handle({ ...pointer, type: 'pointerdown', x: 200, y: 150 }, now);
    controls.handle({ ...pointer, type: 'pointermove', x: 230, y: 150 }, now + 1);
    controls.handle({ ...pointer, type: 'pointerup', buttons: 0, x: 230, y: 150 }, now + 2);
  };
  drag(0);
  drag(10);
  assert.deepEqual(pivots[0], [0, 0, 0]);
  assert.deepEqual(pivots[2], [0, 0, 0]);
  camera.height = 2;
  controls.handle({ type: 'wheel', x: 200, y: 150, deltaY: 100 }, 20);
  drag(30);
  assert.ok(
    pivots.some((p) => p?.[0] === 1),
    'zoom selects a new centre hit',
  );
});

test('settling depth keeps the image fixed and preserves the eye', () => {
  const camera = new Camera({
    projection: 'perspective',
    position: [0, -80, 0],
    target: [0, 10, 0],
  });
  const point = [4, 0, 3] as const;
  const before = project(cameraState(camera), viewport, point);
  const eye = camera.position.toArray();
  const controls = new Controls(camera, {
    viewport: () => viewport,
    bounds: () => box,
    pixelRatio: () => 1,
    reducedMotion: () => false,
    centreHit: () => null,
    cursorHit: () => null,
    pivot: () => {},
    options: () => ({
      scheme: 'default',
      orbitSensitivity: 1,
      orbitPivot: 'auto',
      modelClickPivot: false,
      zoomToCursor: true,
      minHeight: 1,
      maxHeight: 1000,
      zoomOutLimit: 0,
      panLimit: 0,
      navigationAnimation: 0,
      upAxis: 'z',
      motionSmoothing: 'none',
    }),
  });
  controls.handle({ type: 'keydown', key: 'not-a-key', shiftKey: false, repeat: false }, 0);
  assert.deepEqual(camera.position.toArray(), eye);
  const after = project(cameraState(camera), viewport, point);
  close(after.x, before.x, 'settle x');
  close(after.y, before.y, 'settle y');
});
