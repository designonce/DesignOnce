// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The camera cases shared with Cinema's fog_view (live-controls-cases.json) through `navigation.ts`.

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { namedView } from '../../src/core/navigation.ts';
import { VIEW_NAMES, type ViewName } from '../../src/core/views.ts';

type Cases = {
  cube: Array<{ axis: 'z' | 'y'; views: ViewName[] }>;
  grid: Array<{ axis: 'z' | 'y'; direction: number[]; up: number[]; normal: number[] }>;
};
const cases = JSON.parse(
  readFileSync(new URL('./live-controls-cases.json', import.meta.url), 'utf8'),
) as Cases;

const dot = (a: readonly number[], b: readonly number[]) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];

test('Cinema has 27 named views', () => {
  assert.equal(VIEW_NAMES.length, 27);
});

test('every view of the cube cases is an orthonormal view', () => {
  for (const { axis, views } of cases.cube) {
    for (const name of views) {
      const { direction, up } = namedView(name, axis);
      assert.ok(Math.abs(dot(direction, direction) - 1) < 1e-12, `${axis} ${name}`);
      assert.ok(Math.abs(dot(up, up) - 1) < 1e-12, `${axis} ${name}`);
      assert.ok(Math.abs(dot(direction, up)) < 1e-12, `${axis} ${name}`);
    }
  }
});

// With z up, each grid plane is seen along a named view; with y up the grid cameras are not named views.
test('the camera of each z-up grid case is a named view', () => {
  for (const grid of cases.grid.filter((g) => g.axis === 'z')) {
    const found = VIEW_NAMES.filter((name) => {
      const view = namedView(name, grid.axis);
      return dot(view.direction, grid.direction) > 1 - 1e-12 && dot(view.up, grid.up) > 1 - 1e-12;
    });
    assert.ok(found.length > 0, `${grid.axis} ${grid.direction}`);
  }
});
