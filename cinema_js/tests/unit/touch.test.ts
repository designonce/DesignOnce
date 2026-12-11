// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Touch: one finger orbits as far as the mouse; two fingers pan, pinch to zoom and twist to roll in
// one gesture, through Cinema's touch pairs.

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { Camera, type CameraState, cameraState } from '../../src/core/camera.ts';
import { project, unproject } from '../../src/core/projection.ts';
import { Controls, type PointerInput } from './action-controls.ts';

const box = { min: [-5, -5, -5] as const, max: [5, 5, 5] as const };

const setup = (
  orbitPivot: 'viewCenter' | 'modelCenter' = 'modelCenter',
  centreHit: () => [number, number, number] | null = () => null,
  motionSmoothing: 'none' | 'light' | 'full' = 'full',
) => {
  const camera = new Camera();
  camera.attach({ bounds: () => box, aspect: () => 1, upAxis: () => 'z', changed: () => {} });
  camera.setView('front');
  const controls = new Controls(camera, {
    viewport: () => ({ width: 400, height: 400 }),
    options: () => ({
      orbitSensitivity: 1,
      orbitPivot,
      modelClickPivot: false,
      zoomToCursor: true,
      minHeight: 1e-9,
      maxHeight: 1e12,
      zoomOutLimit: 0,
      panLimit: 0,
      navigationAnimation: 0,
      upAxis: 'z' as const,
      motionSmoothing,
    }),
    reducedMotion: () => false,
    pixelRatio: () => 1,
    bounds: () => box,
    centreHit,
    cursorHit: () => null,
    pivot: (point: [number, number, number] | null) => pivots.push(point),
  });
  const pivots: Array<[number, number, number] | null> = [];
  let now = 1000;
  const send = (
    type: PointerInput['type'],
    id: number,
    x: number,
    y: number,
    device: PointerInput['device'] = 'touch',
    button = 0,
  ) => {
    now += 8;
    controls.handle(
      {
        type,
        id,
        device,
        x,
        y,
        button,
        buttons: type === 'pointerup' || type === 'pointercancel' ? 0 : 1 << button,
        shiftKey: false,
        ctrlKey: false,
        altKey: false,
        metaKey: false,
      },
      now,
    );
  };
  const settle = () => {
    for (let i = 0; i < 300 && controls.running; i += 1) {
      now += 16;
      controls.step(now);
    }
  };
  /** One frame, 16 ms on. */
  const frame = () => {
    now += 16;
    controls.step(now);
  };
  return { camera, send, settle, frame, pivots };
};

const angle = (a: readonly number[], b: readonly number[]) =>
  (Math.acos(Math.max(-1, Math.min(1, a[0] * b[0] + a[1] * b[1] + a[2] * b[2]))) * 180) / Math.PI;

/** A 120 px drag right in 12 steps by `device`, from (200, 200). */
const drag = (device: PointerInput['device'], button = 2) => {
  const { camera, send, settle } = setup('modelCenter', () => null, 'full');
  const start = cameraState(camera);
  send('pointerdown', 7, 200, 200, device, button);
  for (let i = 1; i <= 12; i += 1) send('pointermove', 7, 200 + i * 10, 200, device, button);
  send('pointerup', 7, 320, 200, device, button);
  settle();
  return angle(cameraState(camera).direction, start.direction);
};

test('fixed touch reproduces main select camera results for one and two fingers', () => {
  // Main's select one-finger path forwards a right-button orbit (0.003 rad/px).
  const single = setup('modelCenter', () => null, 'none');
  const start = cameraState(single.camera);
  single.send('pointerdown', 1, 200, 200);
  single.send('pointermove', 1, 320, 200);
  const turned = cameraState(single.camera);
  const expected = [Math.sin(0.36), Math.cos(0.36), 0];
  for (const [i, v] of expected.entries()) {
    assert.ok(Math.abs(turned.direction[i] - v) < 1e-9);
  }
  assert.deepEqual(turned.target, start.target);
  assert.equal(turned.height, start.height);
  single.send('pointerup', 1, 320, 200);

  // Main's pinch takes the old midpoint as its anchor; the two symmetric
  // contact moves finish at the original midpoint and 1.5 times the spread.
  const pair = setup('modelCenter', () => null, 'none');
  const original = cameraState(pair.camera);
  pair.send('pointerdown', 1, 150, 200);
  pair.send('pointerdown', 2, 250, 200);
  pair.send('pointermove', 1, 125, 200);
  pair.send('pointermove', 2, 275, 200);
  const pinched = cameraState(pair.camera);
  assert.ok(Math.abs(pinched.height - original.height / 1.5) < 1e-9);
  for (const [i, v] of pinched.target.entries()) {
    assert.ok(Math.abs(v - original.target[i]) < 1e-9);
  }
  assert.deepEqual(pinched.direction, original.direction);
  assert.deepEqual(pinched.up, original.up);
});

test('second finger ends the first orbit at the model depth as on main', () => {
  const pivot: [number, number, number] = [3, -5, 2];
  const { camera, send } = setup('viewCenter', () => pivot, 'none');
  send('pointerdown', 1, 200, 200);
  send('pointermove', 1, 260, 200);
  const before = cameraState(camera);
  // Main settles the camera target at the model centre's depth on that release.
  const depth = (state: CameraState) =>
    state.direction.reduce((sum, d, i) => sum - d * state.target[i], 0);
  assert.ok(Math.abs(depth(before)) > 0.01);
  send('pointerdown', 2, 250, 200);
  const after = cameraState(camera);
  assert.ok(Math.abs(depth(after)) < 1e-9, 'main ends an active orbit before starting the pair');
  assert.deepEqual(after.direction, before.direction);
});

test('one finger turns the view as far as the mouse does for the same drag', () => {
  const mouse = drag('mouse');
  const finger = drag('touch');
  assert.ok(mouse > 5, `the mouse turns the view: ${mouse}`);
  assert.ok(Math.abs(finger - mouse) < 1e-6, `finger ${finger} against mouse ${mouse}`);
});

test('left selects, middle pans, right orbits, and one finger also orbits', () => {
  assert.equal(drag('mouse', 0), 0, 'a left drag does not turn the view');
  const right = drag('mouse', 2);
  assert.ok(right > 5, `a right drag turns the view: ${right}`);
  assert.equal(drag('mouse', 1), 0, 'a middle drag pans: it does not turn the view');
  const finger = drag('touch');
  assert.ok(Math.abs(finger - right) < 1e-6, `finger ${finger} against right ${right}`);
});

test('two fingers pan, pinch to zoom and twist to roll in one gesture', () => {
  const { camera, send, settle } = setup();
  const start: CameraState = cameraState(camera);
  send('pointerdown', 1, 150, 200);
  send('pointerdown', 2, 250, 200);
  // Both fingers 30 px right: a pan.
  send('pointermove', 1, 180, 200);
  send('pointermove', 2, 280, 200);
  settle();
  const panned = cameraState(camera);
  assert.ok(Math.abs(panned.target[0] - start.target[0]) > 0.1, 'the target moved');
  assert.ok(angle(panned.direction, start.direction) < 1e-9, 'a pan does not turn the view');
  // The fingers twice as far apart, about the same centre: zoomed in twofold.
  send('pointermove', 1, 130, 200);
  send('pointermove', 2, 330, 200);
  settle();
  const pinched = cameraState(camera);
  assert.ok(
    Math.abs(pinched.height / panned.height - 0.5) < 0.05,
    `${pinched.height / panned.height}`,
  );
  // The pair turned 30 degrees about its centre: the view rolls by as much.
  const turn = Math.PI / 6;
  const [cx, cy, r] = [230, 200, 100];
  send('pointermove', 1, cx - r * Math.cos(turn), cy - r * Math.sin(turn));
  send('pointermove', 2, cx + r * Math.cos(turn), cy + r * Math.sin(turn));
  settle();
  const rolled = cameraState(camera);
  const roll = angle(rolled.up, pinched.up);
  assert.ok(roll > 20 && roll < 40, `rolled ${roll} degrees`);
  assert.ok(angle(rolled.direction, start.direction) < 1e-9, 'rolling keeps the direction');
  send('pointerup', 1, 0, 0);
  send('pointerup', 2, 0, 0);
});

test('two-finger perspective pan picks the old midpoint even when both midpoints hit', () => {
  const camera = new Camera({ projection: 'perspective', position: [0, -20, 0] });
  const viewport = { width: 400, height: 400 };
  const controls = new Controls(camera, {
    viewport: () => viewport,
    bounds: () => box,
    pixelRatio: () => 1,
    reducedMotion: () => false,
    centreHit: () => null,
    cursorHit: (x, y) =>
      unproject(cameraState(camera), viewport, x, y, (cameraState(camera).distance as number) - 5),
    pivot: () => {},
    options: () => ({
      orbitSensitivity: 1,
      orbitPivot: 'modelCenter',
      modelClickPivot: false,
      zoomToCursor: true,
      minHeight: 1e-9,
      maxHeight: 1e12,
      zoomOutLimit: 0,
      panLimit: 0,
      navigationAnimation: 0,
      upAxis: 'z',
      motionSmoothing: 'none',
    }),
  });
  const anchor = unproject(cameraState(camera), viewport, 200, 200, 15);
  const send = (type: PointerInput['type'], id: number, x: number) =>
    controls.handle(
      {
        type,
        id,
        device: 'touch',
        x,
        y: 200,
        button: 0,
        buttons: type === 'pointerup' || type === 'pointercancel' ? 0 : 1,
        shiftKey: false,
        ctrlKey: false,
        altKey: false,
        metaKey: false,
      },
      1000 + id + x,
    );
  send('pointerdown', 1, 180);
  send('pointerdown', 2, 220);
  send('pointermove', 1, 200);
  send('pointermove', 2, 240);
  assert.ok(Math.abs(project(cameraState(camera), viewport, anchor).x - 220) < 1e-8);
});

test('a second contact that comes and goes does not stop a one-finger orbit', () => {
  const { camera, send, settle } = setup();
  send('pointerdown', 1, 200, 200);
  send('pointermove', 1, 220, 200);
  send('pointerdown', 2, 50, 350);
  send('pointerup', 2, 50, 350);
  const before = cameraState(camera);
  send('pointermove', 1, 260, 200);
  send('pointermove', 1, 300, 200);
  settle();
  assert.ok(angle(cameraState(camera).direction, before.direction) > 2, 'the orbit went on');
  send('pointerup', 1, 300, 200);
});

test('a finger dragged down turns the view as the mouse does', () => {
  const down = (device: PointerInput['device']) => {
    const { camera, send, settle } = setup();
    send('pointerdown', 4, 200, 150, device, device === 'mouse' ? 2 : 0);
    for (let i = 1; i <= 8; i += 1)
      send('pointermove', 4, 200, 150 + i * 10, device, device === 'mouse' ? 2 : 0);
    send('pointerup', 4, 200, 230, device, device === 'mouse' ? 2 : 0);
    settle();
    return cameraState(camera).direction;
  };
  const mouse = down('mouse');
  const finger = down('touch');
  assert.ok(Math.abs(mouse[2]) > 0.05, `the drag turns the view: ${mouse}`);
  for (let i = 0; i < 3; i += 1) {
    assert.ok(Math.abs(finger[i] - mouse[i]) < 1e-9, `finger ${finger} against mouse ${mouse}`);
  }
});

test('after a two-finger gesture, the finger left orbits on', () => {
  const { camera, send, settle } = setup();
  send('pointerdown', 1, 150, 200);
  send('pointerdown', 2, 250, 200);
  send('pointermove', 1, 160, 200);
  send('pointerup', 2, 260, 200);
  const before = cameraState(camera);
  send('pointermove', 1, 200, 200);
  send('pointermove', 1, 240, 200);
  settle();
  assert.ok(angle(cameraState(camera).direction, before.direction) > 2, 'the orbit went on');
  send('pointerup', 1, 240, 200);
});

test("with 'viewCenter', a two-finger gesture moves the pivot, as a pan does", () => {
  const first: [number, number, number] = [3, -5, 2];
  const second: [number, number, number] = [-2, -5, 1];
  let middle = first;
  const { send, settle, pivots } = setup('viewCenter', () => middle);
  const orbit = (id: number) => {
    send('pointerdown', id, 200, 200);
    send('pointermove', id, 240, 200);
    send('pointerup', id, 240, 200);
    settle();
  };
  orbit(1);
  assert.deepEqual(pivots.at(0), first, 'the first orbit takes the point at the middle');
  middle = second;
  pivots.length = 0;
  send('pointerdown', 2, 150, 200);
  send('pointerdown', 3, 250, 200);
  send('pointermove', 2, 180, 210);
  send('pointermove', 3, 280, 210);
  assert.deepEqual(pivots.at(0), second, 'the rings show the next pivot during the gesture');
  send('pointerup', 2, 180, 210);
  send('pointerup', 3, 280, 210);
  settle();
  pivots.length = 0;
  orbit(4);
  assert.deepEqual(pivots.at(0), second, 'the next orbit turns about the new point');
});

test('motion smoothing eases touch: one finger runs on, a pinch eases, both end about where they would', () => {
  const pinch = (level: 'none' | 'full') => {
    const { camera, send, settle, frame } = setup('modelCenter', () => null, level);
    send('pointerdown', 1, 150, 200);
    send('pointerdown', 2, 250, 200);
    const start = camera.height;
    send('pointermove', 1, 100, 200);
    send('pointermove', 2, 300, 200);
    frame();
    const first = camera.height;
    settle();
    return { start, first, end: camera.height };
  };
  const sharp = pinch('none');
  const eased = pinch('full');
  assert.ok(
    Math.abs(sharp.first / sharp.start - 0.5) < 0.01,
    `'none' zooms at once: ${sharp.first}`,
  );
  assert.ok(eased.first > sharp.first * 1.05, `'full' has not zoomed all the way: ${eased.first}`);
  // Cinema takes a pinch step once the spread changes by more than a threshold, so the last eased
  // part can fall short of it: within 2%.
  assert.ok(
    Math.abs(eased.end - sharp.end) < 0.02 * sharp.end,
    `${eased.end} against ${sharp.end}`,
  );

  const orbit = (level: 'none' | 'full') => {
    const { camera, send, settle } = setup('modelCenter', () => null, level);
    send('pointerdown', 1, 200, 200);
    send('pointermove', 1, 320, 200);
    const held = cameraState(camera).direction;
    send('pointerup', 1, 320, 200);
    settle();
    return { held, end: cameraState(camera).direction };
  };
  const plain = orbit('none');
  const smooth = orbit('full');
  assert.ok(angle(smooth.held, plain.held) > 5, 'the default right-orbit finger eases');
  assert.ok(angle(smooth.end, plain.end) < 1e-6, 'and ends where it would');
});
