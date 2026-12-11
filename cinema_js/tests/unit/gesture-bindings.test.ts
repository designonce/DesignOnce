// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import test from 'node:test';
import { compileBindings } from '../../src/core/bindings.ts';
import { GestureResolver } from '../../src/core/gestures.ts';
import { defaultBindings } from '../../src/core/schemes.ts';

test('toggle actions report the state after each press', () => {
  let on = false;
  const resolver = new GestureResolver({
    bindings: () => [
      {
        id: 'axis',
        device: 'keyboard',
        phase: 'key',
        key: 'g',
        context: 'reference',
        command: { action: 'setMode', mode: 'axis', activation: 'toggle' },
      },
    ],
    platform: 'other',
    group: () => 'orange',
    toggledMode: () => on,
    referenceModes: () => ({ chain: false, snap: false, axis: on, plane: false }),
    boxModes: () => ({ xray: false, inclusive: false }),
    contexts: () => ['reference'],
    cameraEnabled: () => false,
    preparePress: (press) => ({ ...press, pivot: [0, 0, 0], cursorHit: null }),
  });
  const key = {
    type: 'keydown' as const,
    key: 'g',
    code: 'KeyG',
    repeat: false,
    shiftKey: false,
    ctrlKey: false,
    altKey: false,
    metaKey: false,
  };
  assert.deepEqual(resolver.handle(key, 0), [
    { type: 'setMode', payload: { mode: 'axis', on: true, source: 'toggle' } },
  ]);
  on = true;
  assert.deepEqual(resolver.handle(key, 1), [
    { type: 'setMode', payload: { mode: 'axis', on: false, source: 'toggle' } },
  ]);
  resolver.dispose();
});

test('resolver returns camera motion, wheel and key actions with press-time data', () => {
  const bindings = compileBindings(defaultBindings, {});
  const resolver = new GestureResolver({
    bindings: () => bindings,
    platform: 'other',
    group: () => 'orange',
    referenceModes: () => ({ chain: false, snap: false, axis: false, plane: false }),
    boxModes: () => ({ xray: false, inclusive: false }),
    contexts: () => ['canvas'],
    cameraEnabled: () => true,
    preparePress: (press) => ({ ...press, pivot: [1, 2, 3], cursorHit: null }),
  });
  const down = {
    type: 'pointerdown' as const,
    id: 9,
    device: 'mouse' as const,
    x: 0,
    y: 0,
    button: 2,
    buttons: 2,
    shiftKey: false,
    ctrlKey: false,
    altKey: false,
    metaKey: false,
  };
  assert.deepEqual(resolver.handle(down, 10), []);
  const move = resolver.handle({ ...down, type: 'pointermove', x: 6 }, 11);
  assert.equal(move[0]?.type, 'orbit');
  if (move[0]?.type === 'orbit') {
    assert.deepEqual(move[0].payload.gesture.pivot, [1, 2, 3]);
    assert.equal(move[0].payload.gesture.pressedAt, 10);
    assert.equal(move[0].payload.step, 'update');
  }
  const end = resolver.handle({ ...down, type: 'pointerup', buttons: 0, x: 6 }, 12);
  assert.equal(end[0]?.type, 'orbit');
  if (end[0]?.type === 'orbit') assert.equal(end[0].payload.step, 'end');
  const wheel = resolver.handle(
    {
      type: 'wheel',
      x: 3,
      y: 4,
      deltaY: 2,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
    },
    13,
  );
  assert.equal(wheel[0]?.type, 'zoom');
  if (wheel[0]?.type === 'zoom') assert.deepEqual(wheel[0].payload.at, [3, 4]);
  const key = resolver.handle(
    {
      type: 'keydown',
      key: '1',
      code: 'Digit1',
      repeat: false,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
    },
    14,
  );
  assert.deepEqual(key, [{ type: 'setView', payload: { view: 'front', transition: 'keyboard' } }]);
  resolver.dispose();
});
