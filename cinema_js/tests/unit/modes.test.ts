// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import type { InputBinding } from '../../src/core/binding-types.ts';
import { compileBindings, resolveHolds } from '../../src/core/bindings.ts';
import { ModeState } from '../../src/core/modes.ts';
import { defaultBindings } from '../../src/core/schemes.ts';

const none = { shiftKey: false, ctrlKey: false, altKey: false, metaKey: false };

test('held and toggled modes have separate lifetimes', () => {
  const modes = new ModeState();
  modes.set('snap', true, 'toggle');
  modes.set('snap', true, 'held');
  modes.clearHeld();
  assert.equal(modes.effective('snap'), true);
  modes.set('snap', false, 'toggle');
  assert.equal(modes.effective('snap'), false);
  modes.held(new Set(['snap']));
  assert.equal(modes.effective('snap'), true);
  modes.held(new Set());
  assert.equal(modes.effective('snap'), false);
});

test('box holds invert persistent API options', () => {
  const modes = new ModeState();
  for (const toggled of [false, true])
    for (const held of [false, true]) {
      modes.set('xraySelect', toggled, 'toggle');
      modes.set('xraySelect', held, 'held');
      assert.equal(modes.boxModes().xray, toggled !== held);
    }
  assert.deepEqual(
    [...resolveHolds(defaultBindings, { ...none, altKey: true }, 'boxSelection', 'other')],
    ['xraySelect'],
  );
});

test('inclusive combines platform holds before inversion', () => {
  const modes = new ModeState();
  modes.set('inclusiveSelect', true, 'toggle');
  modes.held(resolveHolds(defaultBindings, { ...none, metaKey: true }, 'boxSelection', 'macos'));
  assert.equal(modes.boxModes().inclusive, false);
  assert.deepEqual(
    [...resolveHolds(defaultBindings, { ...none, metaKey: true }, 'boxSelection', 'other')],
    [],
  );
});

test('reference kind suppresses chains but keeps snapping and survives held-key cancellation', () => {
  const modes = new ModeState();
  modes.held(new Set(['chain', 'snap']));
  assert.deepEqual(modes.referenceModes(), { kind: 'point', chain: true, snap: true });
  for (const kind of ['axis', 'plane'] as const)
    assert.deepEqual(modes.referenceModes(kind), { kind, chain: false, snap: true });
  modes.clearHeld();
  assert.deepEqual(modes.referenceModes('plane'), { kind: 'plane', chain: false, snap: false });
  assert.deepEqual(
    [...resolveHolds(defaultBindings, { ...none, altKey: true }, 'reference', 'other')],
    [],
  );
});

test('bindings cannot restore removed axis and plane modes', () => {
  for (const mode of ['axis', 'plane']) {
    const entry = {
      id: 'old',
      device: 'keyboard',
      phase: 'key',
      key: 'Alt',
      modifiers: { alt: true },
      context: 'reference',
      command: { action: 'setMode', mode, activation: 'hold' },
    } as InputBinding;
    assert.throws(() => compileBindings([], { entries: { old: entry } }), { code: 'InvalidValue' });
  }
});
