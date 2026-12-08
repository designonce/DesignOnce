// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Thickness under each vertex, through the triangle hierarchy.

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { BufferGeometry, Float32BufferAttribute } from 'three';
import { measureThickness, NO_THICKNESS, thicknessRange } from '../../src/render/thickness.ts';

/** A closed box from `min` to `max`, its faces' vertices apart, each with its face's outward normal. */
function box(min: number[], max: number[], open = false): BufferGeometry {
  const positions: number[] = [];
  const normals: number[] = [];
  const corner = (bits: number) => [0, 1, 2].map((k) => ((bits >> k) & 1 ? max[k] : min[k]));
  // Each face: an axis, a side, and its four corners anticlockwise from outside.
  const faces: Array<[number, number, number[]]> = [
    [0, 0, [0, 4, 6, 2]],
    [0, 1, [1, 3, 7, 5]],
    [1, 0, [0, 1, 5, 4]],
    [1, 1, [2, 6, 7, 3]],
    [2, 0, [0, 2, 3, 1]],
    [2, 1, [4, 5, 7, 6]],
  ];
  for (const [axis, side, quad] of open ? faces.slice(0, 5) : faces) {
    const n = [0, 0, 0];
    n[axis] = side ? 1 : -1;
    for (const i of [0, 1, 2, 0, 2, 3]) {
      positions.push(...corner(quad[i]));
      normals.push(...n);
    }
  }
  const g = new BufferGeometry();
  g.setAttribute('position', new Float32BufferAttribute(positions, 3));
  g.setAttribute('normal', new Float32BufferAttribute(normals, 3));
  return g;
}

test('a plate is as thick as it is across its thin axis, at every vertex of its broad faces', () => {
  const values = measureThickness(box([0, 0, 0], [40, 30, 2]));
  // The broad faces are the last two, z, of six faces of six vertices each.
  for (const v of values.slice(24)) assert.ok(Math.abs(v - 2) < 1e-4, `${v}`);
  // The side faces' vertices see across the plate's length or width, or along an edge.
  assert.deepEqual(
    thicknessRange(values)?.map((x) => Math.round(x)),
    [2, 40],
  );
});

test('a vertex whose ray meets nothing has no thickness', () => {
  const values = measureThickness(box([0, 0, 0], [10, 10, 10], true));
  // The open box has no top: a vertex of its floor sees through it.
  const floor = values.slice(24, 30);
  assert.ok(
    floor.every((v) => v === NO_THICKNESS),
    `${floor}`,
  );
  assert.equal(thicknessRange(new Float32Array([NO_THICKNESS])), null);
});

test('the automatic range leaves out the thinnest and thickest twentieth, over every body', () => {
  // 1 to 100 over two bodies, with vertices that have none: 5 and 96 are the 5th and 95th
  // percentiles, so one far vertex does not stretch the range.
  const a = Float32Array.from({ length: 50 }, (_, i) => i + 1);
  const b = Float32Array.from([...Array.from({ length: 50 }, (_, i) => i + 51), NO_THICKNESS]);
  assert.deepEqual(thicknessRange(a, b), [5, 96]);
  assert.deepEqual(thicknessRange(Float32Array.from([3, 3, 3])), [3, 3]);
  assert.equal(thicknessRange(), null);
});
