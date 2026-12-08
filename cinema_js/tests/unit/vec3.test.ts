// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { Color } from 'three';
import { parseColor } from '../../src/core/color.ts';
import { CSS_COLORS } from '../../src/core/css-colors.ts';
import { ViewerError } from '../../src/core/errors.ts';
import { toVec3, Vec3 } from '../../src/core/vec3.ts';

test('a Vec3 is an array of three numbers with x, y and z', () => {
  const v = new Vec3(1, 2, 3);
  assert.equal(v.length, 3);
  assert.deepEqual([...v], [1, 2, 3]);
  assert.equal(v.x, 1);
  assert.ok(Array.isArray(v));
  assert.deepEqual(v.toArray(), [1, 2, 3]);
});

test('every write to a Vec3 calls onChange', () => {
  const v = new Vec3(0, 0, 0);
  let calls = 0;
  v.onChange = () => {
    calls += 1;
  };
  v.set(4, 5, 6);
  assert.equal(calls, 1);
  v[0] = 7;
  v.x = 8;
  assert.equal(calls, 3);
  assert.deepEqual([...v], [8, 5, 6]);
});

test('toVec3 takes arrays and objects, and refuses numbers that are not finite', () => {
  assert.deepEqual([...toVec3({ x: 1, y: 2, z: 3 }, 'p')], [...toVec3([1, 2, 3], 'p')]);
  assert.throws(
    () => toVec3([Number.NaN, 0, 0], 'position'),
    (e: unknown) =>
      e instanceof ViewerError && e.code === 'InvalidValue' && e.message.includes('position'),
  );
});

test('the CSS colour table is the one Three.js has', () => {
  assert.deepEqual({ ...CSS_COLORS }, { ...Color.NAMES });
});

test('parseColor takes CSS colours, numbers and Three.js colours', () => {
  const names = CSS_COLORS;
  assert.equal(parseColor('#d33', 'color', names), '#dd3333');
  assert.equal(parseColor(0xdd3333, 'color', names), '#dd3333');
  assert.equal(parseColor(new Color(1, 0, 0), 'color', names), '#ff0000');
  assert.equal(parseColor('red', 'color', names), '#ff0000');
  assert.equal(parseColor('rgb(0, 128, 255)', 'color', names), '#0080ff');
  assert.throws(
    () => parseColor('nope', 'color', names),
    (e: unknown) => e instanceof ViewerError && e.code === 'InvalidValue',
  );
});
