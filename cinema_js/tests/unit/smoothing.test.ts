// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The default right-button orbit and Shift+right roll ease; middle-button pan is immediate.
// The controls' moves turn by the shortest way.

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { Camera, type CameraState, cameraState } from '../../src/core/camera.ts';
import { catchUp, interpolateView, type MotionSmoothing } from '../../src/core/smoothing.ts';
import { Controls } from './action-controls.ts';
import { noModifiers, wheelInput } from './input.ts';

const box = { min: [-5, -5, -5] as const, max: [5, 5, 5] as const };
const near = (a: readonly number[], b: readonly number[], what: string, tolerance = 1e-9) =>
  assert.ok(
    a.every((v, i) => Math.abs(v - b[i]) < tolerance),
    `${what}: ${a} against ${b}`,
  );
const angle = (a: readonly number[], b: readonly number[]) =>
  (Math.acos(Math.max(-1, Math.min(1, a[0] * b[0] + a[1] * b[1] + a[2] * b[2]))) * 180) / Math.PI;

test('a move turns by the shortest way, moves the target straight and the height by ratio', () => {
  const from: CameraState = { direction: [0, 1, 0], up: [0, 0, 1], target: [0, 0, 0], height: 10 };
  const to: CameraState = { direction: [-1, 0, 0], up: [0, 0, 1], target: [4, 0, 2], height: 40 };
  const start = interpolateView(from, to, 0);
  near(start.direction, from.direction, 'start direction');
  const end = interpolateView(from, to, 1);
  near(end.direction, to.direction, 'end direction');
  near(end.up, to.up, 'end up');
  near(end.target, to.target, 'end target');
  assert.ok(Math.abs(end.height - 40) < 1e-9);
  const half = interpolateView(from, to, 0.5);
  assert.ok(Math.abs(angle(half.direction, from.direction) - 45) < 1e-9, 'half the 90 degrees');
  near(half.target, [2, 0, 1], 'half the target');
  assert.ok(Math.abs(half.height - 20) < 1e-9, 'the same ratio each half');
  // A half turn, as from the top to the bottom view, still ends where it should.
  const flip = interpolateView(
    { direction: [0, 0, -1], up: [0, 1, 0], target: [0, 0, 0], height: 1 },
    { direction: [0, 0, 1], up: [0, -1, 0], target: [0, 0, 0], height: 1 },
    1,
  );
  near(flip.direction, [0, 0, 1], 'flip direction');
  near(flip.up, [0, -1, 0], 'flip up');
});

test("catchUp covers 1 - e^(-dt/tc) of what is left; 'none' covers it all", () => {
  assert.equal(catchUp(16, 0), 1);
  assert.ok(Math.abs(catchUp(45, 45) - (1 - Math.exp(-1))) < 1e-12);
  assert.equal(catchUp(500, 45), catchUp(50, 45), 'a long frame counts as 50 ms');
});

const setup = (motionSmoothing: MotionSmoothing, reducedMotion = false) => {
  const camera = new Camera();
  camera.attach({ bounds: () => box, aspect: () => 1, upAxis: () => 'z', changed: () => {} });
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
      motionSmoothing,
    }),
    reducedMotion: () => reducedMotion,
    pixelRatio: () => 1,
    bounds: () => box,
    centreHit: () => null,
    cursorHit: () => null,
    pivot: () => {},
  });
  return { camera, controls };
};

const keys = {
  id: 1,
  device: 'mouse' as const,
  shiftKey: false,
  ctrlKey: false,
  altKey: false,
  metaKey: false,
};

/** A 40 px drag in two moves, then frames every 16 ms until the controls stop. */
const drag = (controls: Controls, camera: Camera, button: number, shiftKey = false) => {
  const seen: CameraState[] = [];
  let now = 1000;
  const tick = (ms: number) => {
    now += ms;
    return now;
  };
  const pointer = { ...keys, shiftKey, button, buttons: [1, 4, 2][button] };
  controls.handle({ type: 'pointerdown', x: 50, y: 50, ...pointer }, now);
  controls.handle({ type: 'pointermove', x: 70, y: 50, ...pointer }, tick(8));
  seen.push(cameraState(camera));
  controls.handle({ type: 'pointermove', x: 90, y: 50, ...pointer }, tick(8));
  controls.handle({ type: 'pointerup', x: 90, y: 50, ...pointer, buttons: 0 }, tick(1));
  seen.push(cameraState(camera));
  let frames = 0;
  while (controls.running && frames < 500) {
    controls.step(tick(16));
    frames += 1;
  }
  return { seen, frames, end: cameraState(camera) };
};

test('right-button orbit and Shift+right roll ease, then reach the unsmoothed view', () => {
  for (const shift of [false, true]) {
    const plain = setup('none');
    const start = cameraState(plain.camera);
    const sharp = drag(plain.controls, plain.camera, 2, shift);
    const eased = setup('full');
    const smooth = drag(eased.controls, eased.camera, 2, shift);
    const axis = shift ? 'up' : 'direction';
    assert.ok(angle(sharp.end[axis], start[axis]) > 5, `${axis} turns`);
    near(smooth.seen[1][axis], start[axis], `${axis} waits for a frame`);
    assert.ok(smooth.frames > sharp.frames, `${axis} eases after release`);
    near(smooth.end[axis], sharp.end[axis], `${axis} reaches the same end`, 1e-6);
  }
});

test('middle-button pan follows the pointer in the same frame; none and reduced motion stay immediate', () => {
  const plain = setup('none');
  const sharp = drag(plain.controls, plain.camera, 1);
  const eased = setup('full');
  const smooth = drag(eased.controls, eased.camera, 1);
  near(smooth.seen[0].target, sharp.seen[0].target, 'first pan move');
  near(smooth.seen[1].target, sharp.seen[1].target, 'pan release');
  assert.equal(smooth.frames, sharp.frames);
  near(smooth.end.target, sharp.end.target, 'the same end');
  const reduced = setup('full', true);
  const reducedOrbit = drag(reduced.controls, reduced.camera, 2);
  const noSmoothing = setup('none');
  const noSmoothingOrbit = drag(noSmoothing.controls, noSmoothing.camera, 2);
  near(reducedOrbit.seen[0].direction, noSmoothingOrbit.seen[0].direction, 'reduced motion');
  near(reducedOrbit.end.direction, noSmoothingOrbit.end.direction, 'reduced motion end');
});

test('a direct camera view change cancels an orbit still easing after release', () => {
  const { camera, controls } = setup('full');
  const pointer = { ...keys, button: 2, buttons: 2 };
  controls.handle({ type: 'pointerdown', x: 50, y: 50, ...pointer }, 1000);
  controls.handle({ type: 'pointermove', x: 90, y: 50, ...pointer }, 1016);
  controls.handle({ type: 'pointerup', x: 90, y: 50, ...pointer, buttons: 0 }, 1032);
  assert.equal(controls.running, true);
  camera.setView('top');
  const target = cameraState(camera);
  for (let frame = 1; frame < 20; frame++) controls.step(1032 + frame * 16);
  near(camera.direction, target.direction, 'new view wins over old eased orbit');
  assert.equal(controls.running, false);
});

test('a direct camera change cancels wheel easing, even before its first frame', () => {
  for (const change of [
    (camera: Camera) => camera.setView('top'),
    (camera: Camera) => camera.set({ height: 25 }),
    (camera: Camera) => camera.fit(),
  ]) {
    const { camera, controls } = setup('full');
    controls.handle(wheelInput(50, 50, -300), 1000);
    assert.equal(controls.running, true);
    change(camera);
    const target = cameraState(camera);
    for (let frame = 1; frame < 20; frame++) controls.step(1000 + frame * 16);
    near(camera.direction, target.direction, 'direct direction');
    assert.equal(camera.height, target.height, 'direct height');
    assert.equal(controls.running, false);
  }
});

test('a direct camera view change cancels an active eased orbit', () => {
  const { camera, controls } = setup('full');
  const pointer = { ...keys, button: 2, buttons: 2 };
  controls.handle({ type: 'pointerdown', x: 50, y: 50, ...pointer }, 1000);
  controls.handle({ type: 'pointermove', x: 90, y: 50, ...pointer }, 1016);
  camera.setView('top');
  const target = cameraState(camera);
  for (let frame = 1; frame < 20; frame++) controls.step(1016 + frame * 16);
  near(camera.direction, target.direction, 'new view wins over active orbit');
  assert.equal(controls.running, false);
  controls.handle({ type: 'pointermove', x: 110, y: 50, ...pointer }, 1400);
  controls.step(1416);
  near(camera.direction, target.direction, 'old pointer cannot resume the orbit');
  assert.equal(controls.running, false);
});

test('a direct camera change cancels queued touch pair easing', () => {
  const { camera, controls } = setup('full');
  const touch = { ...noModifiers, device: 'touch' as const, button: 0, buttons: 1 };
  controls.handle({ type: 'pointerdown', id: 1, x: 30, y: 50, ...touch }, 1000);
  controls.handle({ type: 'pointerdown', id: 2, x: 70, y: 50, ...touch }, 1001);
  controls.handle({ type: 'pointermove', id: 2, x: 90, y: 50, ...touch }, 1016);
  assert.equal(controls.running, true);
  camera.setView('top');
  const target = cameraState(camera);
  for (let frame = 1; frame < 20; frame++) controls.step(1016 + frame * 16);
  near(camera.direction, target.direction, 'new view wins over queued pair');
  assert.equal(camera.height, target.height, 'pair zoom cancelled');
  assert.equal(controls.running, false);
  controls.handle({ type: 'pointermove', id: 2, x: 110, y: 50, ...touch }, 1400);
  controls.step(1416);
  assert.equal(camera.height, target.height, 'old pair cannot resume the pinch');
  assert.equal(controls.running, false);
});

test('wheel input zooms with and without Ctrl', () => {
  for (const level of ['none', 'light', 'full'] as const) {
    const { camera, controls } = setup(level);
    const initial = camera.height;
    const event = {
      type: 'wheel' as const,
      x: 50,
      y: 50,
      deltaY: 100,
      shiftKey: false,
      ctrlKey: true,
      altKey: false,
      metaKey: false,
    };
    controls.handle(event, 1000);
    controls.step(1100);
    assert.ok(camera.height > initial, `${level}: Ctrl zooms out`);
    for (let frame = 1; controls.running && frame < 500; frame++) controls.step(1100 + frame * 16);
    const zoomed = camera.height;
    controls.handle({ ...event, ctrlKey: false }, 1200);
    controls.step(1300);
    assert.ok(camera.height > zoomed, 'plain wheel also zooms');
  }
  const { camera, controls } = setup('full');
  const initial = camera.height;
  controls.handle(
    {
      type: 'wheel',
      x: 50,
      y: 50,
      deltaY: 100,
      shiftKey: false,
      ctrlKey: true,
      altKey: false,
      metaKey: false,
    },
    1000,
  );
  controls.handle(
    {
      type: 'wheel',
      x: 50,
      y: 50,
      deltaY: 100,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
    },
    1010,
  );
  controls.step(1100);
  assert.ok(camera.height > initial, 'both wheel inputs zoom after the next frame');
});

test('wheel zooms ease over frames to about the same height', () => {
  const run = (level: MotionSmoothing) => {
    const { camera, controls } = setup(level);
    controls.handle(wheelInput(50, 50, -300), 1000);
    const first = camera.height;
    let now = 1000;
    const tick = (ms: number) => {
      now += ms;
      return now;
    };
    let frames = 0;
    while (controls.running && frames < 500) {
      controls.step(tick(16));
      frames += 1;
    }
    return { first, end: camera.height, frames };
  };
  const sharp = run('none');
  const smooth = run('full');
  assert.ok(sharp.first < smooth.first, 'the smoothed zoom has not happened yet');
  assert.ok(smooth.frames >= 5);
  // Cinema's wheel zoom is not exactly a product of its steps, so many small steps end within 2%
  // of one large one.
  assert.ok(Math.abs(smooth.end - sharp.end) < 0.02 * sharp.end, `${smooth.end} ${sharp.end}`);
});
