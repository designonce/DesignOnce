// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import {
  boxCentre,
  projectToPlane,
  SectionAngles,
  sectionRange,
} from '../../src/core/section-controls.ts';
import { dot } from '../../src/core/vec3.ts';
import type { Box } from '../../src/core/views.ts';

const near = (a: readonly number[], b: readonly number[]) =>
  a.forEach((v, i) => {
    assert.ok(Math.abs(v - b[i]) < 1e-8, `${a} != ${b}`);
  });

test('axis, flip and tilt/turn preserve the pivot and recover angles after handle rotations', () => {
  const angles = new SectionAngles();
  for (const axis of [0, 1, 2]) {
    angles.choose(axis);
    for (const tilt of [10, 60, 130, 179])
      for (const turn of [20, 80, 200, 350])
        for (const flip of [false, true]) {
          Object.assign(angles, { tilt, turn, flip });
          const normal = angles.normal();
          const pivot = [13, 27, -5];
          const plane = [...normal, dot(normal, pivot)];
          near(projectToPlane(pivot, plane), pivot);
          angles.read(normal);
          near([angles.tilt, angles.turn], [tilt, turn]);
        }
    angles.turn = 73;
    angles.tilt = 0;
    angles.read(angles.normal());
    assert.equal(angles.turn, 73);
    angles.choose(axis);
    assert.equal(angles.flip, false);
    assert.equal(angles.turn, 0);
    assert.equal(angles.tilt, 0);
  }
});

test('offset range projects all corners and expands to include a plane outside new bounds', () => {
  const bounds: Box = { min: [10, 20, 30], max: [30, 60, 90] };
  near(boxCentre(bounds), [20, 40, 60]);
  assert.deepEqual(sectionRange([0, 0, 1, 70], bounds), { min: -30, max: 30, value: 10 });
  assert.deepEqual(sectionRange([0, 0, 1, 120], bounds), { min: -30, max: 60, value: 60 });
  assert.deepEqual(sectionRange([0, 0, -1, -120], bounds), { min: -60, max: 30, value: -60 });
  const n = [Math.SQRT1_2, Math.SQRT1_2, 0];
  const range = sectionRange([...n, dot(n, boxCentre(bounds))], bounds);
  near([range.min, range.max, range.value], [-30 * Math.SQRT1_2, 30 * Math.SQRT1_2, 0]);
});
