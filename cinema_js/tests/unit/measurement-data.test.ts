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
  items: [
    {
      selection: 0,
      kind: 'Cylinder',
      position: [0, 0, 0],
      direction: [0, 0, 1],
      basis: [],
      measurements: [],
    },
  ],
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

for (const degrees of [48, 90, 120]) {
  test(`${degrees}° between plane normals draws the measured angle away from both faces`, () => {
    const theta = (degrees * Math.PI) / 180;
    const shownAngle = Math.acos(Math.abs(Math.cos(theta)));
    // For the obtuse pair, put both faces on the opposite side of the acute arc.
    const secondFaceSide = degrees > 90 ? -1 : 1;
    const faceReport: InspectReport = {
      ...report,
      items: [
        {
          selection: 0,
          kind: 'Plane',
          position: [0, 0, -30],
          direction: [1, 0, 0],
          basis: [],
          measurements: [
            measured('CentreX', 0, []),
            measured('CentreY', -10, []),
            measured('CentreZ', 4, []),
            measured('Area', 400, []),
          ],
        },
        {
          selection: 1,
          kind: 'Plane',
          position: [0, 0, 50],
          direction: [Math.cos(theta), Math.sin(theta), 0],
          basis: [],
          measurements: [
            measured('CentreX', secondFaceSide * 10 * Math.sin(theta), []),
            measured('CentreY', -secondFaceSide * 10 * Math.cos(theta), []),
            measured('CentreZ', 6, []),
            measured('Area', 400, []),
          ],
        },
      ],
    };
    const angle = { ...measured('Angle', shownAngle, []), sources: [0, 1], unit: 'rad' };
    const drawing = measurementShapes(angle, faceReport, '#ff0000');
    const sector = drawing.shapes[0];
    assert.equal(sector.type, 'polygon');
    if (sector.type !== 'polygon') throw new Error('expected sector');
    const [origin, first, ...arc] = sector.points;
    const last = arc.at(-1);
    if (!last) throw new Error('expected an arc');
    const near = (a: number, b: number) => assert.ok(Math.abs(a - b) < 1e-6, `${a} != ${b}`);
    near(origin[0], 0);
    near(origin[1], 0);
    near(origin[2], 5);
    near(first[0], 0); // first arm lies in x=0
    near(Math.cos(theta) * last[0] + Math.sin(theta) * last[1], 0);
    const firstRay = first.map((x, i) => x - origin[i]);
    const secondRay = last.map((x, i) => x - origin[i]);
    const firstFace = [0, -10, 4 - origin[2]];
    const secondFace = [
      secondFaceSide * 10 * Math.sin(theta),
      -secondFaceSide * 10 * Math.cos(theta),
      6 - origin[2],
    ];
    const dot = (a: number[], b: number[]) => a.reduce((sum, x, i) => sum + x * b[i], 0);
    assert.ok(dot(firstRay, firstFace) < 0, 'first arm points away from its face');
    assert.ok(dot(secondRay, secondFace) < 0, 'second arm points away from its face');
    near(Math.hypot(...firstRay), 7);
    near(Math.hypot(...secondRay), 7);
    const axisSign = Math.cos(theta) < 0 ? -1 : 1;
    const sweptAngle = Math.atan2(
      axisSign * (firstRay[0] * secondRay[1] - firstRay[1] * secondRay[0]),
      dot(firstRay, secondRay),
    );
    near(sweptAngle, shownAngle);
    assert.equal(drawing.label, `Angle: ${((sweptAngle * 180) / Math.PI).toFixed(2)}°`);
  });
}

test('parallel planar faces do not draw an angle arc', () => {
  const parallel: InspectReport = {
    ...report,
    items: [
      {
        selection: 0,
        kind: 'Plane',
        position: [0, 0, 0],
        direction: [0, 0, 1],
        basis: [],
        measurements: [],
      },
      {
        selection: 1,
        kind: 'Plane',
        position: [0, 0, 5],
        direction: [0, 0, -1],
        basis: [],
        measurements: [],
      },
    ],
  };
  const drawing = measurementShapes(
    { ...measured('Angle', 0, []), sources: [0, 1] },
    parallel,
    '#ff0000',
  );
  assert.deepEqual(
    drawing.shapes.map((shape) => shape.type),
    ['label'],
  );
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

const near = (actual: number, expected: number) =>
  assert.ok(Math.abs(actual - expected) < 1e-6, `${actual} != ${expected}`);

for (const axis of [
  [1, 0, 0],
  [0, 1, 0],
  [0, 0, 1],
  [1, 2, 3],
]) {
  test(`cylinder diameter ring follows axis ${axis.join(',')}, at the face centre's height`, () => {
    const magnitude = Math.hypot(...axis);
    const direction = axis.map((component) => component / magnitude);
    const origin = [11, 13, 17];
    const height = 7;
    const face = origin.map((coordinate, i) => coordinate + height * direction[i]);
    const cylinder: InspectReport = {
      ...report,
      items: [
        { selection: 3, kind: 'Plane', basis: [], measurements: [] },
        {
          selection: 8,
          kind: 'Cylinder',
          position: origin,
          direction: axis,
          basis: [],
          measurements: ['CentreX', 'CentreY', 'CentreZ'].map((field, i) =>
            measured(field, face[i], []),
          ),
        },
      ],
    };
    const drawing = measurementShapes(
      { ...measured('Diameter', 12, []), sources: [8] },
      cylinder,
      '#ff0000',
    );
    const ring = drawing.shapes[0];
    assert.equal(ring.type, 'line');
    if (ring.type !== 'line') throw new Error('expected ring');
    assert.equal(ring.points.length, 65);
    for (const p of ring.points) {
      const offset = p.map((coordinate, i) => coordinate - face[i]);
      near(
        offset.reduce((sum, coordinate, i) => sum + coordinate * direction[i], 0),
        0,
      );
      near(Math.hypot(...offset), 6);
    }
    const arrow = drawing.shapes[1];
    assert.equal(arrow.type, 'line');
    if (arrow.type !== 'line') throw new Error('expected arrow');
    arrow.points[0].forEach((coordinate, i) => {
      near(coordinate, face[i]);
    });
    arrow.points[1].forEach((coordinate, i) => {
      near(coordinate, ring.points[0][i]);
    });
  });
}

test('a radius witness supplies the face height when its centre is unavailable', () => {
  const cylinder: InspectReport = {
    ...report,
    items: [
      {
        selection: 4,
        kind: 'Cylinder',
        position: [2, 3, 4],
        direction: [1, 0, 0],
        basis: [],
        measurements: [],
      },
    ],
  };
  const measure = {
    ...measured('Radius', 5, [[9, 3, 9]]),
    sources: [4],
    witnesses: [{ selection: 4, point: [9, 3, 9], local: [9, 3, 9], derived: false }],
  };
  const drawing = measurementShapes(measure, cylinder, '#ff0000');
  const ring = drawing.shapes[0];
  assert.equal(ring.type, 'line');
  if (ring.type !== 'line') throw new Error('expected ring');
  for (const p of ring.points) near(p[0], 9);
  ring.points[0].forEach((coordinate, i) => {
    near(coordinate, [9, 3, 9][i]);
  });
});

test('torus major ring surrounds its axis; minor ring surrounds the tube', () => {
  const torus: InspectReport = {
    ...report,
    items: [
      {
        selection: 6,
        kind: 'Torus',
        position: [1, 2, 3],
        direction: [0, 0, 1],
        basis: [],
        measurements: [measured('MajorRadius', 10, [])],
      },
    ],
  };
  const witness = [{ selection: 6, point: [11, 2, 5], local: [11, 2, 5], derived: false }];
  const major = measurementShapes(
    { ...measured('MajorRadius', 10, []), sources: [6], witnesses: witness },
    torus,
    '#f00',
  );
  const minor = measurementShapes(
    { ...measured('MinorRadius', 2, []), sources: [6], witnesses: witness },
    torus,
    '#f00',
  );
  for (const p of major.shapes[0].type === 'line' ? major.shapes[0].points : []) {
    near(p[2], 5);
    near(Math.hypot(p[0] - 1, p[1] - 2), 10);
  }
  for (const p of minor.shapes[0].type === 'line' ? minor.shapes[0].points : []) {
    near(p[1], 2);
    near(Math.hypot(p[0] - 11, p[2] - 5), 2);
  }
});

test('torus without a tube direction labels the minor radius without inventing a ring', () => {
  const torus: InspectReport = {
    ...report,
    items: [
      {
        selection: 0,
        kind: 'Torus',
        position: [0, 0, 0],
        direction: [0, 0, 1],
        basis: [],
        measurements: [measured('MajorRadius', 10, [])],
      },
    ],
  };
  assert.deepEqual(
    measurementShapes(measured('MinorRadius', 2, []), torus, '#f00').shapes.map((s) => s.type),
    ['point', 'label'],
  );
});

test('sphere radius uses a great circle through its centre without shifting to the face centroid', () => {
  const sphere: InspectReport = {
    ...report,
    items: [
      {
        selection: 0,
        kind: 'Sphere',
        position: [2, 3, 4],
        basis: [],
        measurements: [
          measured('CentreX', 2, []),
          measured('CentreY', 3, []),
          measured('CentreZ', 6, []),
        ],
      },
    ],
  };
  const drawing = measurementShapes(measured('Radius', 4, []), sphere, '#f00');
  const ring = drawing.shapes[0];
  assert.equal(ring.type, 'line');
  if (ring.type !== 'line') throw new Error('expected ring');
  for (const p of ring.points) {
    near(p[2], 4);
    near(Math.hypot(p[0] - 2, p[1] - 3), 4);
  }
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
