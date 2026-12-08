// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { RangeAllocator } from '../../src/render/range-allocator.ts';

test('freed room is used again, and wasted counts it', () => {
  const ranges = new RangeAllocator(100);
  const a = ranges.allocate(10);
  const b = ranges.allocate(10);
  const c = ranges.allocate(10);
  assert.deepEqual([a, b, c], [0, 10, 20]);
  ranges.free(b, 10);
  assert.equal(ranges.wasted, 10);
  assert.equal(ranges.allocate(8), 10);
  assert.equal(ranges.wasted, 2);
  assert.equal(ranges.allocate(100), -1);
});

test('a resize that fits stays in place; one that does not moves and frees the old range', () => {
  const ranges = new RangeAllocator(100);
  const a = ranges.allocate(10);
  ranges.allocate(10);
  assert.equal(ranges.resize(a, 10, 6), a);
  assert.equal(ranges.wasted, 4);
  const moved = ranges.resize(a, 6, 12);
  assert.equal(moved, 20);
  assert.equal(ranges.wasted, 10);
  // The last range grows in place.
  assert.equal(ranges.resize(moved, 12, 20), moved);
});
