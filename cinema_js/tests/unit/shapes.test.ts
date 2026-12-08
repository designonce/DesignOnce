// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { boxTriangles, polygonTriangles, tubeTriangles } from '../../src/core/shapes.ts';

test('a box has six outward faces and stays at its supplied bounds', () => {
  const { positions, triangles } = boxTriangles([1, 2, 3], [4, 6, 8]);
  assert.equal(positions.length, 72);
  assert.equal(triangles.length, 36);
  for (let axis = 0; axis < 3; axis++) {
    const values = Array.from(positions).filter((_, i) => i % 3 === axis);
    assert.equal(Math.min(...values), [1, 2, 3][axis]);
    assert.equal(Math.max(...values), [4, 6, 8][axis]);
  }
  const face = [...triangles.slice(0, 3)].map((i) => Array.from(positions.slice(i * 3, i * 3 + 3)));
  const a = face[0],
    b = face[1],
    c = face[2];
  assert.ok((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]) < 0);
});

test('a concave polygon has three nondegenerate triangles inside its outline', () => {
  const { positions, triangles } = polygonTriangles([
    [0, 0, 0],
    [3, 0, 0],
    [3, 3, 0],
    [1, 1, 0],
    [0, 3, 0],
  ]);
  assert.equal(triangles.length, 9);
  const area = (a: number, b: number, c: number) => {
    const xy = (i: number) => [positions[i * 3], positions[i * 3 + 1]];
    const [p, q, r] = [xy(a), xy(b), xy(c)];
    return ((q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0])) / 2;
  };
  const areas = [0, 3, 6].map((j) => area(triangles[j], triangles[j + 1], triangles[j + 2]));
  assert.ok(areas.every((value) => value > 0));
  assert.equal(
    areas.reduce((a, b) => a + b, 0),
    6,
  );
});

test('a centripetal tube has one ring per sample and no nonfinite positions', () => {
  const { positions, triangles } = tubeTriangles(
    [
      [0, 0, 0],
      [10, 0, 0],
      [10, 10, 0],
    ],
    2,
  );
  assert.equal(positions.length, 33 * 10 * 3);
  assert.equal(triangles.length, 32 * 10 * 6);
  assert.ok([...positions].every(Number.isFinite));
  assert.deepEqual(tubeTriangles([], 2).triangles, new Uint32Array());
});
