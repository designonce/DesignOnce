// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { Scene, type WebGLRenderer } from 'three';
import { type SectionDraw, Sections } from '../../src/render/sections.ts';

const section = (plane: number[], extra: Partial<SectionDraw> = {}): SectionDraw => ({
  plane,
  models: null,
  cap: '#7d8f9c',
  keepEdges: false,
  show: false,
  outline: null,
  ...extra,
});

// A diagonal view divides by a rounded √½, which can move the last bit.
const ROUNDING = 1e-12;
const near = (
  actual: { index: number; distance: number } | null,
  index: number,
  distance: number,
) =>
  assert.ok(
    actual !== null && actual.index === index && Math.abs(actual.distance - distance) <= ROUNDING,
    `${JSON.stringify(actual)} ≠ ${index}, ${distance}`,
  );

const sections = (list: SectionDraw[]) => {
  const out = new Sections(new Scene(), {} as WebGLRenderer, () => '#ffffff');
  out.set(list);
  return out;
};

test('a cap hides a face seen through it, at the distance to its plane', () => {
  const s = sections([section([0, 0, 1, 0])]);
  assert.deepEqual(s.capAt('m', [2, 0, 5], [0, 0, -1]), { index: 0, distance: 5 });
  // Looking from the side that is kept, the plane is behind the face.
  assert.equal(s.capAt('m', [2, 0, 5], [0, 0, 1]), null);
});

test('a section with no cap hides nothing', () => {
  const s = sections([section([0, 0, 1, 0], { cap: null })]);
  assert.equal(s.capAt('m', [2, 0, 5], [0, 0, -1]), null);
});

test('of two sections, the plane the view leaves what is kept through has the cap', () => {
  const s = sections([section([0, 0, 1, 0]), section([1, 0, 0, 0], { cap: null })]);
  assert.deepEqual(s.capAt('m', [2, 0, 5], [0, 0, -1]), { index: 0, distance: 5 });
  assert.equal(s.capAt('m', [2, 0, 5], [-1, 0, 0]), null);
  near(s.capAt('m', [2, 0, 1], [-Math.SQRT1_2, 0, -Math.SQRT1_2]), 0, Math.SQRT2);
});

test('union sections cap only where the view leaves all they keep', () => {
  const s = sections([
    section([0, 0, 1, 0], { union: true }),
    section([1, 0, 0, 0], { union: true }),
  ]);
  // Past the x plane, the z plane still keeps the point.
  assert.equal(s.capAt('m', [2, 0, 5], [-1, 0, 0]), null);
  near(s.capAt('m', [2, 0, 5], [-Math.SQRT1_2, 0, -Math.SQRT1_2]), 0, 5 * Math.SQRT2);
});

test('sections that name other models do not cap this one', () => {
  const s = sections([section([0, 0, 1, 0], { models: ['other'] })]);
  assert.equal(s.capAt('m', [2, 0, 5], [0, 0, -1]), null);
});
