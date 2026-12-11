// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import type { InputBinding } from '../../src/core/binding-types.ts';
import {
  type BindingSample,
  compileBindings,
  matchBinding,
  resolveHolds,
} from '../../src/core/bindings.ts';
import { ModeState } from '../../src/core/modes.ts';

const none = { shiftKey: false, ctrlKey: false, altKey: false, metaKey: false };
const hold = (
  id: string,
  mode: 'axis' | 'plane' | 'chain' | 'inclusiveSelect',
  modifiers: InputBinding['modifiers'],
  platform?: InputBinding['platform'],
): InputBinding => ({
  id,
  device: 'keyboard',
  phase: 'key',
  key: 'Alt',
  modifiers,
  platform,
  context: 'reference',
  command: { action: 'setMode', mode, activation: 'hold' },
});

test('held and toggled modes have separate lifetimes', () => {
  const modes = new ModeState();
  modes.set('axis', true, 'toggle');
  modes.set('axis', true, 'held');
  modes.clearHeld();
  assert.equal(modes.effective('axis'), true);
  modes.set('axis', false, 'toggle');
  assert.equal(modes.effective('axis'), false);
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
});

test('inclusive combines platform holds before inversion', () => {
  const entries: InputBinding[] = [
    {
      ...hold('ctrl', 'inclusiveSelect', { ctrl: true, meta: 'ignore' }),
      context: 'boxSelection',
      key: 'Control',
    },
    {
      ...hold('meta', 'inclusiveSelect', { meta: true, ctrl: 'ignore' }, 'macos'),
      context: 'boxSelection',
      key: 'Meta',
    },
  ];
  const modifiers = { ...none, ctrlKey: true, metaKey: true };
  assert.deepEqual(
    [...resolveHolds(entries, modifiers, 'boxSelection', 'macos')],
    ['inclusiveSelect'],
  );
  assert.deepEqual(
    [...resolveHolds(entries, { ...none, metaKey: true }, 'boxSelection', 'other')],
    [],
  );
  const modes = new ModeState();
  modes.set('inclusiveSelect', true, 'toggle');
  modes.held(resolveHolds(entries, modifiers, 'boxSelection', 'macos'));
  assert.equal(modes.boxModes().inclusive, false);
});

test('Alt+Click toggle combines with remapped axis hold and plane precedence', () => {
  const bindings = compileBindings(
    [
      { ...hold('axis', 'axis', { shift: true }), key: 'Shift' },
      { ...hold('plane', 'plane', { shift: true, alt: true }), key: 'Shift' },
      {
        id: 'alt-click',
        device: 'mouse',
        phase: 'tap',
        buttons: 1,
        context: 'reference',
        modifiers: { alt: true },
        command: { action: 'setMode', mode: 'axis', activation: 'toggle' },
      },
    ],
    {},
  );
  const modes = new ModeState();
  const click: BindingSample = {
    device: 'mouse',
    phase: 'tap',
    buttons: 1,
    pointerCount: 1,
    context: 'reference',
    platform: 'other',
    repeat: false,
    modifiers: { ...none, altKey: true },
  };
  const matched = matchBinding(bindings, click);
  assert.equal(matched?.command.action, 'setMode');
  if (matched?.command.action !== 'setMode') return;
  assert.equal(matched.command.activation, 'toggle');
  modes.set(matched.command.mode, true, 'toggle');
  assert.equal(modes.effective('axis'), true);
  const held = resolveHolds(
    bindings,
    { ...none, shiftKey: true, altKey: true },
    'reference',
    'other',
  );
  assert.deepEqual([...held], ['plane']);
  modes.held(held);
  assert.equal(modes.effective('plane'), true);
  assert.equal(modes.effective('axis'), false);
  modes.held(resolveHolds(bindings, none, 'reference', 'other'));
  assert.equal(modes.effective('axis'), true);
  modes.clearHeld(); // blur does not clear toggles
  assert.equal(modes.effective('axis'), true);
  modes.set(matched.command.mode, false, 'toggle');
  assert.equal(modes.effective('axis'), false);
});

test('remapped axis hold and plane precedence', () => {
  const bindings = [
    { ...hold('axis', 'axis', { shift: true }), key: 'Shift' },
    { ...hold('plane', 'plane', { shift: true, alt: true }), key: 'Shift' },
  ];
  const modes = new ModeState();
  modes.held(resolveHolds(bindings, { ...none, shiftKey: true }, 'reference', 'other'));
  assert.equal(modes.effective('axis'), true);
  modes.held(
    resolveHolds(bindings, { ...none, shiftKey: true, altKey: true }, 'reference', 'other'),
  );
  assert.equal(modes.effective('plane'), true);
  assert.equal(modes.effective('axis'), false);
  modes.set('chain', true, 'toggle');
  assert.equal(modes.effective('chain'), false);
  modes.clearHeld();
  assert.equal(modes.effective('chain'), true);
});
