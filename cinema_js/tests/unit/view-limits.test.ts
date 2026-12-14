// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The zoom limits: out, until the model covers 1% of the view; in, until float32 rounding reaches a
// quarter of a device pixel, as Cinema allows.

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { Camera, cameraState } from '../../src/core/camera.ts';
import { f32Step, heightLimits, keepInPanArea } from '../../src/core/view-limits.ts';
import { Controls } from './action-controls.ts';
import { wheelInput } from './input.ts';

const cube = { min: [-5, -5, -5] as const, max: [5, 5, 5] as const };

test('float32 steps', () => {
  assert.equal(f32Step(1), 2 ** -23);
  assert.equal(f32Step(20), 2 ** -19);
  assert.equal(f32Step(-0.75), 2 ** -24);
});

test('zoomed out furthest, the model covers 1% of the view; in, a pixel is four roundings', () => {
  const limits = heightLimits(cube, [0, 0, 0], { width: 200, height: 100 }, 2, 0.01);
  const radius = Math.sqrt(300) / 2;
  const share = (Math.PI * radius * radius) / (limits.max * limits.max * 2);
  assert.ok(Math.abs(share - 0.01) < 1e-12, `${share}`);
  // The depth range's float32 resolution outweighs the rounding of 5 mm coordinates here.
  const resolution = 2 ** -23 * (2 * radius + 2);
  assert.ok(Math.abs(limits.quantization - resolution) < 1e-18, `${limits.quantization}`);
  assert.ok(Math.abs(limits.min - (limits.quantization / 0.25) * 200) < 1e-15);
  // A camera far from the origin rounds more coarsely, and the least height grows with it.
  const far = heightLimits(cube, [0, 0, 1e5], { width: 200, height: 100 }, 2, 0.01);
  assert.equal(far.quantization, f32Step(1e5));
  assert.ok(far.min > limits.min * 10);
});

test('the wheel stops at the limits, and the options narrow them further', () => {
  const run = (options: { minHeight: number; maxHeight: number }) => {
    const camera = new Camera();
    camera.attach({ bounds: () => cube, aspect: () => 1, upAxis: () => 'z', changed: () => {} });
    camera.setView('front');
    const controls = new Controls(camera, {
      viewport: () => ({ width: 100, height: 100 }),
      options: () => ({
        orbitSensitivity: 1,
        orbitPivot: 'modelCenter' as const,
        modelClickPivot: false,
        zoomToCursor: true,
        navigationAnimation: 0,
        upAxis: 'z' as const,
        motionSmoothing: 'none' as const,
        zoomOutLimit: 0.01,
        panLimit: 4,
        ...options,
      }),
      reducedMotion: () => false,
      pixelRatio: () => 1,
      bounds: () => cube,
      centreHit: () => null,
      cursorHit: () => null,
      pivot: () => {},
    });
    const heights: number[] = [];
    let now = 1000;
    const tick = (ms: number) => {
      now += ms;
      return now;
    };
    for (const deltaY of [100, -100]) {
      for (let i = 0; i < 400; i += 1) {
        controls.handle(wheelInput(50, 50, deltaY), tick(50));
      }
      heights.push(camera.height);
    }
    return { heights, limits: controls.limits() };
  };
  const open = run({ minHeight: 1e-9, maxHeight: 1e12 });
  assert.ok(open.limits);
  assert.ok(
    Math.abs(open.heights[0] - open.limits.max) < 1e-9 * open.limits.max,
    `${open.heights}`,
  );
  assert.ok(Math.abs(open.heights[1] - open.limits.min) < 1e-9, `${open.heights}`);
  const narrow = run({ minHeight: 2, maxHeight: 50 });
  assert.deepEqual(narrow.heights, [50, 2]);
});

/** How far the cube's box is outside the pan area on the screen, in mm; 0 when it touches it. */
const outside = (camera: Camera, aspect = 1) => {
  const state = cameraState(camera);
  const kept = keepInPanArea(state, cube, aspect, 4);
  return Math.hypot(...kept.target.map((v, i) => v - state.target[i]));
};

test('the model always touches an area four times the viewport; inside it nothing moves', () => {
  // Looking along +y with z up: right is +x. The area reaches 2 view heights either side.
  const state = { direction: [0, 1, 0], up: [0, 0, 1], target: [100, 0, 0], height: 10 } as const;
  const kept = keepInPanArea(state, cube, 1, 4);
  assert.deepEqual(kept.target, [25, 0, 0], "the cube's near side on the area's edge");
  const inside = { ...state, target: [24, 0, 3] as const };
  assert.equal(keepInPanArea(inside, cube, 1, 4), inside);
  // A wide viewport's area is wider, not taller.
  assert.deepEqual(keepInPanArea(state, cube, 2, 4).target, [45, 0, 0]);
  assert.deepEqual(keepInPanArea({ ...state, target: [0, 0, 100] }, cube, 2, 4).target, [0, 0, 25]);
});

test('a long pan stops with the model at the area edge, and a zoom in keeps it there', () => {
  const camera = new Camera();
  camera.attach({ bounds: () => cube, aspect: () => 1, upAxis: () => 'z', changed: () => {} });
  camera.setView('front');
  const controls = new Controls(camera, {
    viewport: () => ({ width: 100, height: 100 }),
    options: () => ({
      orbitSensitivity: 1,
      orbitPivot: 'modelCenter' as const,
      modelClickPivot: false,
      zoomToCursor: true,
      minHeight: 1e-9,
      maxHeight: 1e12,
      zoomOutLimit: 0.01,
      panLimit: 4,
      navigationAnimation: 0,
      upAxis: 'z' as const,
      motionSmoothing: 'none' as 'none' | 'light' | 'full',
    }),
    reducedMotion: () => false,
    pixelRatio: () => 1,
    bounds: () => cube,
    centreHit: () => null,
    cursorHit: () => null,
    pivot: () => {},
  });
  const pointer = {
    id: 1,
    device: 'mouse' as const,
    button: 1,
    buttons: 4,
    shiftKey: false,
    ctrlKey: false,
    altKey: false,
    metaKey: false,
  };
  let now = 1000;
  const tick = (ms: number) => {
    now += ms;
    return now;
  };
  for (let i = 0; i < 20; i += 1) {
    controls.handle({ type: 'pointerdown', x: 5, y: 50, ...pointer }, tick(100));
    controls.handle({ type: 'pointermove', x: 50, y: 50, ...pointer }, tick(16));
    controls.handle({ type: 'pointermove', x: 95, y: 50, ...pointer }, tick(16));
    controls.handle({ type: 'pointerup', x: 95, y: 50, ...pointer, buttons: 0 }, tick(16));
    assert.equal(outside(camera), 0, `pan ${i}`);
  }
  // The model is wholly off the viewport, to one side (right is +x).
  const { target, height } = cameraState(camera);
  const toRight = -5 - target[0] > height / 2;
  assert.ok(toRight || 5 - target[0] < -height / 2, `${target} ${height}`);
  // Zooming in about the far side of the view carries the model outwards past the area's edge.
  for (let i = 0; i < 30; i += 1) {
    controls.handle(wheelInput(toRight ? 1 : 99, 50, -100), tick(50));
    assert.equal(outside(camera), 0, `zoom ${i}`);
  }
  // The model's near side is on the area's edge, two view heights from the middle, both after the
  // pans (they went past it) and after the zooms (which carried it past it).
  const gap = (state: { target: readonly number[]; height: number }) =>
    (toRight ? -5 - state.target[0] : state.target[0] - 5) / state.height;
  assert.ok(
    Math.abs(gap({ target, height }) - 2) < 1e-9,
    `after the pans: ${gap({ target, height })}`,
  );
  const zoomed = cameraState(camera);
  assert.ok(zoomed.height < height / 2, 'zoomed in');
  assert.ok(Math.abs(gap(zoomed) - 2) < 1e-9, `after the zooms: ${gap(zoomed)}`);
});
