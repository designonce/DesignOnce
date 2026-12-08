// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { relativeOrientation } from '../../src/core/link-rotation.ts';

const near = (a: readonly number[], b: readonly number[]) =>
  a.every((v, i) => Math.abs(v - b[i]) < 1e-9);

test('camera basis applies a rotation in the source frame to the original top view', () => {
  const front = { direction: [0, 1, 0] as const, up: [0, 0, 1] as const };
  const top = { direction: [0, 0, -1] as const, up: [0, 1, 0] as const };
  const turned = { direction: [1, 0, 0] as const, up: [0, 0, 2] as const };
  const result = relativeOrientation(turned, front, top);
  assert.ok(near(result.direction, [0, 0, -1]));
  assert.ok(near(result.up, [1, 0, 0]));
  assert.ok(Math.abs(Math.hypot(...result.direction) - 1) < 1e-9);
  assert.ok(Math.abs(Math.hypot(...result.up) - 1) < 1e-9);
  assert.ok(near(relativeOrientation(front, front, top).direction, top.direction));
});

test('repeated relative rotations keep direction and up perpendicular and unit length', () => {
  const front = { direction: [0, 1, 0] as const, up: [0, 0, 1] as const };
  const top = { direction: [0, 0, -1] as const, up: [0, 1, 0] as const };
  let view = {
    direction: [...top.direction] as [number, number, number],
    up: [...top.up] as [number, number, number],
  };
  for (let i = 0; i < 200; i++) {
    view = relativeOrientation({ direction: [1, 0, 0], up: [0, 0, 1] }, front, view);
    assert.ok(Math.abs(Math.hypot(...view.direction) - 1) < 1e-9);
    assert.ok(Math.abs(Math.hypot(...view.up) - 1) < 1e-9);
    assert.ok(Math.abs(view.direction.reduce((sum, v, k) => sum + v * view.up[k], 0)) < 1e-9);
  }
});
