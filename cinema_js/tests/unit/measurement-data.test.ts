// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import type { InspectMeasurement, InspectReport } from '../../src/kernel/inspect.ts';
import {
  formatMeasurement,
  measurementRows,
  measurementShapes,
  preferredRow,
} from '../../src/ui/measurement-data.ts';

const report: InspectReport = {
  items: [{ selection: 0, kind: 'Cylinder', position: [0, 0, 0], basis: [], measurements: [] }],
  pairs: [],
  totals: [],
  diagnostics: [],
};
const measured = (field: string, value: number, witnessPoints: number[][]): InspectMeasurement => ({
  field,
  value,
  unit: '',
  status: 'Complete',
  sources: [0],
  witnesses: witnessPoints.map((point, selection) => ({
    selection,
    point,
    local: point,
    derived: false,
  })),
});

test('distance drawing has an arrowed line with no halo, and a world label', () => {
  const drawing = measurementShapes(
    measured('MinimumDistance', 12, [
      [0, 0, 0],
      [0, 0, 12],
    ]),
    report,
    '#ff0000',
  );
  assert.deepEqual(drawing.anchor, [0, 0, 6]);
  assert.equal(drawing.shapes[0].type, 'line');
  assert.equal(drawing.shapes[0].style.halo, undefined);
  assert.equal(drawing.shapes.at(-1)?.type, 'label');
});

test('a minimum distance has X, Y and Z legs in the axis colours, without labels of their own', () => {
  const drawing = measurementShapes(
    measured('MinimumDistance', 7, [
      [0, 0, 0],
      [2, 3, 6],
    ]),
    report,
    '#ff0000',
  );
  const legs = drawing.shapes.filter((s) => s.type === 'line' && s.arrows === 'end');
  assert.deepEqual(
    legs.map((s) => (s.type === 'line' ? [s.points[1], s.style.color] : null)),
    [
      [[2, 0, 0], '#df4949'],
      [[2, 3, 0], '#40ab59'],
      [[2, 3, 6], '#687bff'],
    ],
  );
  assert.equal(drawing.shapes.filter((s) => s.type === 'label').length, 1);
});

test('angle drawing has a filled sector, dashed rays and a label', () => {
  const drawing = measurementShapes(measured('Angle', Math.PI / 2, []), report, '#ff0000');
  assert.equal(drawing.shapes[0].type, 'polygon');
  assert.equal(drawing.shapes[0].style.opacity, 0.12);
  assert.deepEqual(drawing.shapes[2].style.dash, [5, 4]);
  assert.match(drawing.label, /90.00°/);
});

test('radius drawing has a circle and a radius with arrow heads', () => {
  const drawing = measurementShapes(measured('Radius', 8, []), report, '#ff0000');
  assert.equal(drawing.shapes[0].type, 'line');
  if (drawing.shapes[0].type !== 'line') throw new Error('expected circle');
  assert.equal(drawing.shapes[0].points.length, 65);
  assert.equal(drawing.shapes[1].type, 'line');
  if (drawing.shapes[1].type !== 'line') throw new Error('expected radius');
  assert.equal(drawing.shapes[1].arrows, 'both');
});

test('more than two surfaces show only kernel totals, not pairwise measurements', () => {
  const many: InspectReport = {
    ...report,
    pairs: [{ selections: [0, 1], measurements: [measured('MinimumDistance', 12, [])] }],
    totals: [measured('Area', 30, [])],
  };
  assert.deepEqual(
    measurementRows(many, 3).map((row) => row.measurement.field),
    ['Area'],
  );
});

test('two surfaces list the values between them, the most useful first, with ΔX, ΔY and ΔZ folded in', () => {
  const pair: InspectReport = {
    items: [
      {
        selection: 0,
        kind: 'Plane',
        basis: [],
        measurements: [measured('Area', 4, []), measured('CentreX', 1, [])],
      },
      { selection: 1, kind: 'Plane', basis: [], measurements: [measured('Area', 9, [])] },
    ],
    pairs: [
      {
        selections: [0, 1],
        measurements: [
          measured('MinimumDistance', 12, []),
          measured('DeltaX', 0, []),
          measured('DeltaY', 0, []),
          measured('DeltaZ', 12, []),
          measured('PlaneSeparation', 12, []),
        ],
      },
    ],
    totals: [measured('Area', 13, [])],
    diagnostics: [],
  };
  const rows = measurementRows(pair, 2);
  assert.deepEqual(
    rows.map((r) => `${r.section}/${r.title}`),
    [
      'Between surfaces/Parallel plane distance',
      'Between surfaces/Minimum distance',
      'Selection totals/Area',
    ],
  );
  assert.deepEqual(
    rows[1].components.map((c) => c.value),
    [0, 0, 12],
  );
  assert.equal(preferredRow(rows)?.measurement.field, 'PlaneSeparation');
});

test('one surface lists its own values without its coordinates, and units follow the field', () => {
  const one: InspectReport = {
    items: [
      {
        selection: 0,
        kind: 'Cylinder',
        basis: [],
        measurements: [
          measured('Area', 50, []),
          measured('Diameter', 8, []),
          measured('CentreX', 1, []),
        ],
      },
    ],
    pairs: [],
    totals: [],
    diagnostics: [],
  };
  const rows = measurementRows(one, 1);
  assert.deepEqual(
    rows.map((r) => r.measurement.field),
    ['Area', 'Diameter'],
  );
  assert.equal(rows[0].section, 'Surface · Cylinder');
  assert.equal(formatMeasurement(rows[0].measurement), '50.00 mm²');
  assert.equal(preferredRow(rows)?.measurement.field, 'Diameter');
  assert.equal(formatMeasurement(measured('Angle', Math.PI / 4, [])), '45.00°');
});
