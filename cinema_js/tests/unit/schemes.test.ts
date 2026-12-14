// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { compileBindings, matchBinding } from '../../src/core/bindings.ts';
import { defaultBindings } from '../../src/core/schemes.ts';

const none = { shiftKey: false, ctrlKey: false, altKey: false, metaKey: false };
test('the select bindings alone supply mouse navigation, selection and wheel', () => {
  const bindings = compileBindings(defaultBindings, {});
  const sample = (
    phase: 'drag' | 'tap' | 'wheel',
    buttons: number,
    context: 'canvas' | 'selection' = 'canvas',
    shiftKey = false,
  ) =>
    matchBinding(bindings, {
      device: phase === 'wheel' ? 'wheel' : 'mouse',
      phase,
      buttons,
      pointerCount: 0,
      modifiers: { ...none, shiftKey },
      context,
      platform: 'other',
      repeat: false,
    })?.command.action ?? null;
  assert.equal(sample('drag', 2), 'orbit');
  assert.equal(sample('drag', 2, 'canvas', true), 'roll');
  assert.equal(sample('drag', 4), 'pan');
  assert.equal(sample('drag', 1), null);
  assert.equal(sample('drag', 1, 'selection'), 'selectBox');
  assert.equal(sample('tap', 1, 'selection'), 'selectFace');
  assert.equal(sample('wheel', 0), 'zoom');
  assert.deepEqual(
    new Set(bindings.map((binding) => binding.device)),
    new Set(['mouse', 'wheel', 'keyboard']),
  );
});
