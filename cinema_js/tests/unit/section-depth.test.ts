// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The plane used to sample scene depth. Its field is now entirely in plane coordinates.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { BoxGeometry, Matrix4, Plane, Vector3 } from 'three';
import { type PlaneCut, type SectionField, sectionField } from '../../src/render/section-field.ts';
import { cut, type Segments } from '../../src/render/section-outline.ts';

const square = (min = -1, max = 1): PlaneCut => ({
  fill: true,
  segments: [
    [min, min, max, min],
    [max, min, max, max],
    [max, max, min, max],
    [min, max, min, min],
  ],
});
const sample = (field: SectionField, x: number, y: number, falloff = 1) => {
  const ix = Math.floor(((x - field.min[0]) / field.size) * field.resolution);
  const iy = Math.floor(((y - field.min[1]) / field.size) * field.resolution);
  return (field.data[iy * field.resolution + ix] / 255) * falloff;
};

test('square field is zero inside and on the cut, measures distance outside, and has clear borders', () => {
  const field = sectionField([square()], 1);
  assert.ok(field);
  assert.equal(sample(field, 0, 0), 0);
  assert.equal(sample(field, 0.9, -0.8), 0);
  assert.ok(sample(field, 1, 0) < 0.03);
  assert.ok(Math.abs(sample(field, 1.5, 0) - 0.5) < 0.04);
  assert.ok(Math.abs(sample(field, 1.4, 1.4) - Math.hypot(0.4, 0.4)) < 0.06);
  assert.equal(sample(field, 2.02, 0), 1);
  for (let i = 0; i < field.resolution; i++) {
    assert.equal(field.data[i], 255);
    assert.equal(field.data[field.data.length - 1 - i], 255);
    assert.equal(field.data[i * field.resolution], 255);
    assert.equal(field.data[(i + 1) * field.resolution - 1], 255);
  }
  assert.equal(sectionField([], 1), null);
  const duplicated = sectionField(
    [{ fill: true, segments: [...square().segments, ...square().segments] }],
    1,
  );
  assert.ok(duplicated);
  assert.equal(sample(duplicated, 0, 0), 0, 'shared triangle edges do not cancel the fill');
});

test('holes stay empty, overlapping instances form a union, and open cuts are not filled', () => {
  const outer = square(-3, 3);
  const hole = square();
  const ring = sectionField([{ fill: true, segments: [...outer.segments, ...hole.segments] }], 1);
  assert.ok(ring);
  assert.ok(sample(ring, 0, 0) > 0.95);
  assert.equal(sample(ring, 2, 0), 0);
  const overlap = sectionField([square(-2, 1), square(-1, 2)], 1);
  assert.ok(overlap);
  assert.equal(sample(overlap, 0, 0), 0);
  const open = sectionField([{ ...square(), fill: false }], 1);
  assert.ok(open);
  assert.ok(sample(open, 0, 0) > 0.95);
});

test('cutting 15 tessellated bodies and building the plane field has bounded grid work', (t) => {
  const geometry = new BoxGeometry(2, 2, 2, 20, 20, 20);
  const index = geometry.getIndex();
  assert.ok(index);
  const triangles = {
    positions: geometry.getAttribute('position').array,
    index: index.array,
  };
  const plane = new Plane(new Vector3(0, 0, 1), -0.025);
  const run = () => {
    const groups: PlaneCut[] = [];
    for (let i = 0; i < 15; i++) {
      const segments: Segments = { starts: [], ends: [] };
      cut(
        triangles,
        new Matrix4().makeTranslation((i % 5) * 3, Math.floor(i / 5) * 3, 0),
        plane,
        segments,
      );
      const group: PlaneCut = { fill: true, segments: [] };
      for (let n = 0; n < segments.starts.length; n += 3)
        group.segments.push([
          segments.starts[n],
          segments.starts[n + 1],
          segments.ends[n],
          segments.ends[n + 1],
        ]);
      groups.push(group);
    }
    return sectionField(groups, 3);
  };
  run();
  const start = performance.now();
  for (let i = 0; i < 10; i++) assert.equal(run()?.data.length, 192 * 192);
  t.diagnostic(
    `15 bodies, ${(triangles.index.length / 3) * 15} triangles + 192² field: ${((performance.now() - start) / 10).toFixed(2)} ms/update`,
  );
  geometry.dispose();
});
