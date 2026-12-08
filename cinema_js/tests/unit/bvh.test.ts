// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The hierarchy against a scan of every box, as golf_bvh's contract tests check golf_bvh.

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { Bvh, boxDistanceSquared, rayEnters } from '../../src/core/bvh.ts';

/** A small random generator, so a failure repeats. */
const random = (seed: number) => () => {
  seed = (seed * 1664525 + 1013904223) >>> 0;
  return seed / 2 ** 32;
};

/** `count` boxes of up to `size` across, scattered over a cube `spread` across at `offset`. */
const scatter = (count: number, seed: number, offset = 0, spread = 100, size = 5) => {
  const r = random(seed);
  const boxes = new Float64Array(count * 6);
  for (let i = 0; i < count; i++) {
    for (let k = 0; k < 3; k++) {
      const at = offset + r() * spread;
      boxes[i * 6 + k] = at;
      boxes[i * 6 + 3 + k] = at + r() * size;
    }
  }
  return boxes;
};

const contains = (outer: ArrayLike<number>, inner: ArrayLike<number>) =>
  [0, 1, 2].every((k) => outer[k] <= inner[k] && outer[3 + k] >= inner[3 + k]);

test('a stored box holds the box it was made from, near the origin and far from it', () => {
  for (const offset of [0, 1e7, -3e9]) {
    const boxes = scatter(300, 1, offset, 50, 1e-3);
    const bvh = new Bvh(boxes);
    for (let i = 0; i < 300; i++) {
      assert.ok(contains(bvh.aabb(i), boxes.subarray(i * 6, i * 6 + 6)), `box ${i} at ${offset}`);
    }
  }
});

test('every query agrees with a scan of every box', () => {
  for (const [count, seed] of [
    [1, 2],
    [4, 3],
    [5, 4],
    [17, 5],
    [64, 6],
    [1000, 7],
  ]) {
    const boxes = scatter(count, seed);
    const bvh = new Bvh(boxes);
    const r = random(seed + 100);
    for (let q = 0; q < 40; q++) {
      const p = [r() * 120 - 10, r() * 120 - 10, r() * 120 - 10];
      const slack = r() * 8;
      const within: number[] = [];
      bvh.visitWithin(p, slack, (i) => within.push(i));
      const stored = (i: number) => bvh.aabb(i);
      const want = [...Array(count).keys()].filter(
        (i) => boxDistanceSquared(stored(i), p) <= slack * slack,
      );
      assert.deepEqual(
        within.sort((a, b) => a - b),
        want,
        `within ${count}`,
      );

      const query = [p[0], p[1], p[2], p[0] + slack * 3, p[1] + slack * 3, p[2] + slack * 3];
      const over: number[] = [];
      bvh.overlapping(query, (i) => over.push(i));
      const overlaps = (i: number) => {
        const b = stored(i);
        return [0, 1, 2].every((k) => b[k] <= query[3 + k] && query[k] <= b[3 + k]);
      };
      assert.deepEqual(
        over.sort((a, b) => a - b),
        [...Array(count).keys()].filter(overlaps),
        `overlapping ${count}`,
      );

      const nearest = bvh.nearest(p);
      const best = Math.min(
        ...[...Array(count).keys()].map((i) => boxDistanceSquared(stored(i), p)),
      );
      assert.equal(boxDistanceSquared(stored(nearest as number), p), best, `nearest ${count}`);

      // By the distance to the box's centre, never less than to the box.
      const centre = (i: number) =>
        [0, 1, 2].reduce(
          (s, k) => s + ((boxes[i * 6 + k] + boxes[i * 6 + 3 + k]) / 2 - p[k]) ** 2,
          0,
        );
      const by = bvh.nearestBy(p, centre);
      assert.equal(centre(by as number), Math.min(...[...Array(count).keys()].map(centre)));

      const direction = [r() - 0.5, r() - 0.5, r() - 0.5];
      const enter = (i: number) => rayEnters(stored(i), p, direction);
      const cast = bvh.castRay(p, direction, enter);
      const first = Math.min(...[...Array(count).keys()].map(enter));
      assert.equal(cast?.t ?? Infinity, first, `cast ${count}`);
    }
  }
});

test('infinite boxes are found and empty boxes never', () => {
  const boxes = new Float64Array([
    -Infinity,
    -Infinity,
    -Infinity,
    Infinity,
    Infinity,
    Infinity,
    1,
    1,
    1,
    0,
    0,
    0,
    0,
    0,
    0,
    1,
    1,
    1,
  ]);
  const bvh = new Bvh(boxes);
  const found: number[] = [];
  bvh.visitWithin([5, 5, 5], 0, (i) => found.push(i));
  assert.deepEqual(found, [0]);
  assert.notEqual(bvh.nearest([0.5, 0.5, 0.5]), 1);
  assert.equal(new Bvh(new Float64Array([1, 1, 1, 0, 0, 0])).nearest([0, 0, 0]), undefined);
});

test('a NaN distance counts as infinite, and a NaN point has no nearest item', () => {
  const bvh = new Bvh(scatter(20, 9));
  assert.equal(
    bvh.nearestBy([1, 2, 3], (i) => (i === 7 ? 0 : Number.NaN)),
    7,
  );
  assert.equal(bvh.nearest([Number.NaN, 0, 0]), undefined);
});

test('find stops at the first item that passes, and an empty hierarchy reports nothing', () => {
  const bvh = new Bvh(scatter(50, 10));
  const tested: number[] = [];
  const found = bvh.find(
    () => true,
    (i) => {
      tested.push(i);
      return tested.length === 3;
    },
  );
  assert.equal(found, tested[2]);
  assert.equal(tested.length, 3);
  const empty = new Bvh(new Float64Array());
  let calls = 0;
  empty.visit(
    () => true,
    () => calls++,
  );
  assert.equal(calls, 0);
  assert.equal(empty.nearest([0, 0, 0]), undefined);
  assert.equal(
    empty.castRay([0, 0, 0], [1, 0, 0], () => 0),
    undefined,
  );
});
