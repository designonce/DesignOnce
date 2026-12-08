// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The ground grid's layout, as Cinema's Bevy grid laid it out at `bevy-web-last`.

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { GRID_AXIS_COLORS, gridPlane, gridSpacing } from '../../src/core/grid.ts';

const near = (a: number, b: number) => Math.abs(a - b) < 1e-9;

test('the grid spacing is the smallest round length of at least 40 CSS px', () => {
  // 100 mm over 300 px: 40 px is 13.3 mm, so 20 mm.
  assert.equal(gridSpacing(100, 300), 20);
  // Exactly 40 px stays.
  assert.equal(gridSpacing(100, 400), 10);
  assert.equal(gridSpacing(1000, 300), 200);
  assert.equal(gridSpacing(100, 800), 5);
  assert.ok(near(gridSpacing(1, 500) ?? 0, 0.1));
  // The camera's height sets it; perspective cameras give their target-plane height.
  assert.equal(gridSpacing(0, 300), null);
  assert.equal(gridSpacing(100, 0), null);
  assert.equal(gridSpacing(Number.POSITIVE_INFINITY, 300), null);
});

test('the ground plane is XY for Z up and XZ for Y up, with the axes in their colours', () => {
  assert.deepEqual(gridPlane('z'), {
    normal: [0, 0, 1],
    u: [1, 0, 0],
    v: [0, 1, 0],
    uColor: GRID_AXIS_COLORS.x,
    vColor: GRID_AXIS_COLORS.y,
  });
  assert.deepEqual(gridPlane('y'), {
    normal: [0, 1, 0],
    u: [1, 0, 0],
    v: [0, 0, 1],
    uColor: GRID_AXIS_COLORS.x,
    vColor: GRID_AXIS_COLORS.z,
  });
  assert.deepEqual(GRID_AXIS_COLORS, { x: '#d94848', y: '#398b49', z: '#427bc4' });
});
