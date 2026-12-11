// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { compileBindings } from '../../src/core/bindings.ts';
import { CameraResolver } from '../../src/core/resolve-camera.ts';
import { defaultBindings } from '../../src/core/schemes.ts';

const none = { shiftKey: false, ctrlKey: false, altKey: false, metaKey: false };
const resolver = () =>
  new CameraResolver({
    bindings: defaultBindings,
    platform: 'other',
    preparePress: (press) => ({ ...press, pivot: [1, 2, 3], cursorHit: null }),
  });
const pointer = (
  type: 'pointerdown' | 'pointermove' | 'pointerup',
  device: 'mouse' | 'touch',
  id: number,
  x: number,
  button = 0,
) => ({
  type,
  id,
  device,
  x,
  y: 120,
  button,
  buttons: type === 'pointerup' ? 0 : [1, 4, 2][button],
  ...none,
});

test('default mouse and fixed touch map to the same right-button orbit', () => {
  const mouse = resolver();
  const touch = resolver();
  mouse.handle(pointer('pointerdown', 'mouse', 1, 170, 2), 1);
  touch.handle(pointer('pointerdown', 'touch', 1, 170), 1);
  const right = mouse.handle(pointer('pointermove', 'mouse', 1, 190, 2), 2)[0];
  const finger = touch.handle(pointer('pointermove', 'touch', 1, 190), 2)[0];
  assert.equal(right?.type, 'orbit');
  assert.equal(finger?.type, right?.type);
  if (finger?.type === 'orbit' && right?.type === 'orbit') {
    assert.equal(finger.payload.gesture.policy.smoothing, right.payload.gesture.policy.smoothing);
    assert.deepEqual(finger.payload.at, right.payload.at);
  }
  assert.equal(touch.handle(pointer('pointerdown', 'touch', 2, 230), 3)[0]?.type, 'transformTouch');
  const pair = touch.handle(pointer('pointermove', 'touch', 1, 160), 4)[0];
  assert.equal(pair?.type, 'transformTouch');
  if (pair?.type === 'transformTouch')
    assert.deepEqual(pair.payload.components, ['pan', 'zoom', 'roll']);
  touch.handle(pointer('pointerup', 'touch', 2, 230), 5);
  assert.equal(touch.handle(pointer('pointermove', 'touch', 1, 180), 6)[0]?.type, 'orbit');
});

test('one-finger touch orbits independently of the right mouse binding', () => {
  for (const right of [null, 'pan'] as const) {
    const custom = new CameraResolver({
      bindings: compileBindings(defaultBindings, { mouseButtons: { RIGHT: right } }),
      platform: 'other',
      preparePress: (press) => ({ ...press, pivot: [1, 2, 3], cursorHit: null }),
    });
    custom.handle(pointer('pointerdown', 'touch', 1, 170), 0);
    assert.equal(custom.handle(pointer('pointermove', 'touch', 1, 190), 16)[0]?.type, 'orbit');
    custom.handle(pointer('pointerdown', 'touch', 2, 230), 20);
    custom.handle(pointer('pointerup', 'touch', 2, 230), 24);
    assert.equal(custom.handle(pointer('pointermove', 'touch', 1, 210), 32)[0]?.type, 'orbit');
  }
});

test('a custom middle-button camera binding replaces the default pan', () => {
  const custom = new CameraResolver({
    bindings: compileBindings(defaultBindings, { mouseButtons: { MIDDLE: 'orbit' } }),
    platform: 'other',
    preparePress: (press) => ({ ...press, pivot: [1, 2, 3], cursorHit: null }),
  });
  const middle = pointer('pointerdown', 'mouse', 1, 170, 1);
  custom.handle(middle, 0);
  const action = custom.handle({ ...middle, type: 'pointermove', x: 190 }, 16)[0];
  assert.equal(action?.type, 'orbit');
  if (action?.type === 'orbit') assert.deepEqual(action.payload.gesture.pivot, [1, 2, 3]);
  const defaultMiddle = resolver();
  defaultMiddle.handle(middle, 0);
  assert.equal(
    defaultMiddle.handle({ ...middle, type: 'pointermove', x: 190 }, 16)[0]?.type,
    'pan',
  );
});

test('wheel and keyboard still resolve through default bindings', () => {
  const resolve = resolver();
  assert.equal(
    resolve.handle({ type: 'wheel', x: 100, y: 120, deltaY: 100, ...none }, 0)[0]?.type,
    'zoom',
  );
  assert.equal(
    resolve.handle({ type: 'keydown', key: '1', code: 'Digit1', repeat: false, ...none }, 0)[0]
      ?.type,
    'setView',
  );
});
