// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The ruler's layout, as Cinema's `ruler_layout` lays it out.

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { rulerLabel, rulerLayout } from '../../src/core/ruler.ts';

test('the ruler is the longest round length that fits 160 px, in its unit', () => {
  // 100 mm over 500 px: 0.2 mm a px, so 160 px is 32 mm, and the ruler 20 mm, 100 px long.
  const mm = rulerLayout('mm', 100, 800, 500);
  assert.equal(mm?.value, 20);
  assert.deepEqual(
    [mm?.start, mm?.end],
    [
      [16, 476],
      [116, 476],
    ],
  );
  assert.equal(rulerLabel(mm as NonNullable<typeof mm>), '20 mm');
  // In centimetres, 3.2 cm fits: 2 cm.
  assert.equal(rulerLayout('cm', 100, 800, 500)?.value, 2);
  // In inches, 1.26 in fits: 1 in, 127 px.
  const inch = rulerLayout('in', 100, 800, 500);
  assert.equal(inch?.value, 1);
  assert.ok(Math.abs((inch?.end[0] ?? 0) - (16 + 127)) < 1e-9);
  // In metres, 0.032 m fits: 0.02 m.
  assert.equal(rulerLabel(rulerLayout('m', 100, 800, 500) as NonNullable<typeof mm>), '0.02 m');
});

test('a viewer too narrow for 32 px of ruler, or a camera of no height, has none', () => {
  assert.equal(rulerLayout('mm', 100, 63, 500), null);
  assert.notEqual(rulerLayout('mm', 100, 64, 500), null);
  assert.equal(rulerLayout('mm', 0, 800, 500), null);
});
