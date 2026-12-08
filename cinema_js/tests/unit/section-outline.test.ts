// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { BoxGeometry, Matrix4, Plane, Vector3 } from 'three';
import { cut, type Segments } from '../../src/render/section-outline.ts';

/** A 1 mm cube about the origin, as a body's triangles. */
const cube = () => {
  const box = new BoxGeometry(1, 1, 1);
  return {
    positions: box.getAttribute('position').array,
    index: box.getIndex()?.array ?? [],
    faceIndex: Float32Array.from({ length: box.getAttribute('position').count }, (_, v) =>
      Math.floor(v / 4),
    ),
  };
};

const length = (s: Segments) => {
  let sum = 0;
  for (let i = 0; i < s.starts.length; i += 3) {
    sum += Math.hypot(
      s.ends[i] - s.starts[i],
      s.ends[i + 1] - s.starts[i + 1],
      s.ends[i + 2] - s.starts[i + 2],
    );
  }
  return sum;
};

test('a plane through the middle of a cube cuts a square of side 1', () => {
  const out: Segments = { starts: [], ends: [] };
  cut(cube(), new Matrix4(), new Plane(new Vector3(1, 0, 0), -0.2), out, () => true, 0);
  assert.ok(Math.abs(length(out) - 4) < 1e-9, `length ${length(out)}`);
  for (let i = 0; i < out.starts.length; i += 3) {
    assert.ok(
      Math.abs(out.starts[i] - 0.2) < 1e-9 && Math.abs(out.ends[i] - 0.2) < 1e-9,
      'every point is on the plane',
    );
  }
});

test('a placed cube is cut where it is placed, and the points move to the kept side', () => {
  const out: Segments = { starts: [], ends: [] };
  const plane = new Plane(new Vector3(1, 0, 0), -10);
  cut(cube(), new Matrix4().makeTranslation(10, 3, 0), plane, out, () => true, 0.01);
  assert.ok(Math.abs(length(out) - 4) < 1e-9);
  assert.ok(
    out.starts.every((v, i) => i % 3 !== 0 || Math.abs(v - 10.01) < 1e-9),
    'x is 10, lifted 0.01',
  );
  assert.ok(
    out.starts.every((v, i) => i % 3 !== 1 || Math.abs(v - 3) <= 0.5 + 1e-9),
    'y is about 3',
  );
});

test('a plane that misses, and faces that are not drawn, add nothing', () => {
  const missed: Segments = { starts: [], ends: [] };
  cut(cube(), new Matrix4(), new Plane(new Vector3(1, 0, 0), -5), missed);
  assert.equal(missed.starts.length, 0);
  const hidden: Segments = { starts: [], ends: [] };
  cut(cube(), new Matrix4(), new Plane(new Vector3(1, 0, 0), 0), hidden, () => false);
  assert.equal(hidden.starts.length, 0);
});
