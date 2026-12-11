// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The camera's depth range holds every shown box, wherever an orbit's pivot left the target.

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { depthRange, shownDepthRange } from '../../src/render/depth-range.ts';

const identity = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];
const cube = { min: [0, 0, 0] as const, max: [10, 10, 10] as const, matrices: [identity] };

test('a target at a corner, as a surface pivot leaves it, still holds the far corner', () => {
  // Looking along +x from the cube's near face: the cube runs 0 to 10 mm deep from the target.
  const { near, far } = depthRange([cube], [0, 0, 0], [1, 0, 0], 4);
  assert.equal(near, -4);
  assert.equal(far, 14);
  // Looking along the diagonal from one corner, the far corner is the whole diagonal away.
  const diagonal = depthRange([cube], [0, 0, 0], [1, 1, 1], 0.5);
  assert.ok(Math.abs(diagonal.far - (Math.sqrt(300) + 1)) < 1e-9, `${diagonal.far}`);
  assert.equal(diagonal.near, -1, 'a 1 mm margin at least');
});

test('every instance counts, and nothing shown gives a range about the target', () => {
  const moved = [...identity];
  moved[12] = -50;
  const two = { ...cube, matrices: [identity, moved] };
  const { near, far } = depthRange([two], [0, 0, 0], [1, 0, 0], 2);
  assert.equal(near, -52);
  assert.equal(far, 12);
  assert.deepEqual(depthRange([], [5, 5, 5], [0, 0, -1], 3), { near: -3, far: 3 });
  assert.deepEqual(shownDepthRange([two], [0, 0, 0], [1, 0, 0]), { near: -50, far: 10 });
  assert.deepEqual(shownDepthRange([], [0, 0, 0], [0, 0, -1]), { near: 0, far: 0 });
});
