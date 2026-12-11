// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import type { PortInput } from '../../src/api/port.ts';
import type { Action } from '../../src/core/actions.ts';
import { GestureResolver } from '../../src/core/gestures.ts';
import type { PointerInput } from '../../src/core/input.ts';

const pointer = (
  type: PointerInput['type'],
  id: number,
  x = 0,
  device: PointerInput['device'] = 'mouse',
): PointerInput => ({
  type,
  id,
  device,
  x,
  y: 0,
  button: 0,
  buttons: type === 'pointerup' ? 0 : 1,
  shiftKey: false,
  ctrlKey: false,
  altKey: false,
  metaKey: false,
});

function record(events: string[], withIds = false) {
  const resolver = new GestureResolver({
    bindings: () => [
      {
        id: 'tap',
        device: 'mouse',
        phase: 'tap',
        buttons: 1,
        context: 'selection',
        command: { action: 'pick' },
      },
      {
        id: 'drag',
        device: 'mouse',
        phase: 'drag',
        buttons: 1,
        context: 'selection',
        command: { action: 'selectBox' },
      },
      {
        id: 'end',
        device: 'mouse',
        phase: 'release',
        buttons: 1,
        context: 'selection',
        command: { action: 'cancel' },
      },
    ],
    platform: 'other',
    group: () => 'orange',
    referenceModes: () => ({ chain: false, snap: false, axis: false, plane: false }),
    boxModes: () => ({ xray: false, inclusive: false }),
    contexts: () => ['selection', 'canvas'],
    cameraEnabled: () => true,
    preparePress: (press) => ({ ...press, pivot: [0, 0, 0], cursorHit: null }),
  });
  const collect = (actions: readonly Action[], input: PortInput) => {
    for (const action of actions) {
      let phase: string | null = null;
      let ids = 'id' in input ? String(input.id) : '';
      if (action.type === 'pick') phase = 'tap';
      if (action.type === 'selectBox') phase = 'drag';
      if (action.type === 'pan' && action.payload.step === 'update') phase = 'drag';
      if (action.type === 'transformTouch') {
        phase =
          action.payload.step === 'begin'
            ? 'chord'
            : action.payload.step === 'update'
              ? 'drag'
              : null;
        ids = action.payload.ids.join(',');
      }
      if (action.type === 'cancel') phase = input.type === 'pointerup' ? 'release' : 'cancel';
      if (phase) events.push(withIds ? `${phase}:${ids}` : phase);
    }
  };
  return {
    resolver,
    handle(input: PortInput, now: number) {
      collect(resolver.handle(input, now), input);
    },
    cancelAll() {
      collect(resolver.cancel(), { type: 'blur' });
    },
  };
}

test('each pointer has one tap or drag; maximum travel wins', () => {
  const events: string[] = [];
  const sessions = record(events, true);
  sessions.handle(pointer('pointerdown', 1), 0);
  sessions.handle(pointer('pointerdown', 2, 20), 1);
  sessions.handle(pointer('pointermove', 1, 4), 2);
  sessions.handle(pointer('pointermove', 1), 3);
  sessions.handle(pointer('pointerup', 1), 4);
  sessions.handle(pointer('pointerup', 2, 20), 5);
  sessions.handle({ ...pointer('pointerup', 2, 20), type: 'click', clientX: 20, clientY: 0 }, 6);
  assert.deepEqual(events, ['drag:1', 'drag:1', 'release:1', 'tap:2']);
  sessions.resolver.dispose();
});

test('capture loss, blur and reconfiguration clear pointer sessions', () => {
  const events: string[] = [];
  const sessions = record(events);
  sessions.handle(pointer('pointerdown', 1), 0);
  sessions.handle(pointer('pointercancel', 1), 1);
  sessions.handle(pointer('pointerdown', 2), 2);
  sessions.cancelAll();
  sessions.handle(pointer('pointerdown', 3), 3);
  sessions.handle({ type: 'blur' }, 4);
  assert.deepEqual(events, ['cancel', 'cancel', 'cancel']);
  sessions.resolver.dispose();
});
