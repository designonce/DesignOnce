// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import type { InspectMeasurement, InspectReport } from '../../src/kernel/inspect.ts';
import {
  formatMeasurementValue,
  hasPresentationView,
  measurementLabel,
  selectMeasurement,
} from '../../src/present/measurement.ts';
import type { Presentation } from '../../src/present/present.ts';

const measured = (field: string, value: number | undefined, unit = 'mm'): InspectMeasurement => ({
  field,
  value,
  unit,
  status: 'Approximate',
  error: 0.003,
  sources: [0],
  witnesses: [{ selection: 0, point: [1, 2, 3], local: [1, 2, 3], derived: false }],
});
const report = (
  items: InspectMeasurement[][],
  pairs: InspectMeasurement[][] = [],
): InspectReport => ({
  items: items.map((measurements, selection) => ({
    selection,
    kind: 'Face',
    basis: [],
    measurements,
  })),
  pairs: pairs.map((measurements) => ({ selections: [0, 1], measurements })),
  totals: [],
  diagnostics: [],
});

test('selects_native_measurement_with_units_and_status', () => {
  const first = measured('Area', 0, 'mm²');
  const distance = measured('MinimumDistance', 0.004);
  const result = selectMeasurement(
    report([[measured('Area', NaN), first, distance]]),
    1,
    'minimumDistance',
  );
  assert.equal(result, distance);
  assert.deepEqual(result.witnesses, distance.witnesses);
  assert.equal(result.status, 'Approximate');
  assert.equal(result.error, 0.003);
  assert.equal(selectMeasurement(report([[first]]), 1).value, 0);
});

test('selects_pairs_for_two_surfaces', () => {
  const pair = measured('MinimumDistance', 12);
  const input = report([[measured('MinimumDistance', 1)]], [[measured('Area', 9, ''), pair]]);
  assert.equal(selectMeasurement(input, 2, 'minimumDistance'), pair);
  assert.throws(() => selectMeasurement(report([[pair]]), 2, 'minimumDistance'), /unavailable/);
});

test('rejects_missing_or_nonfinite_measurements', () => {
  const input = report([
    [measured('Area', Infinity), measured('Length', 2, ''), measured('Volume', undefined)],
  ]);
  assert.throws(() => selectMeasurement(input, 1), /unavailable/);
  assert.throws(
    () => selectMeasurement(report([[measured('Area', 2)]]), 1, 'volume'),
    /unavailable/,
  );
  assert.throws(() => selectMeasurement(report([[measured('Area', 2, ' ')]]), 1), /unavailable/);
});

test('formats_like_examples', () => {
  assert.equal(formatMeasurementValue(0), '0.00');
  assert.equal(formatMeasurementValue(0.004), '0.00400');
  assert.equal(formatMeasurementValue(-0.004), '-0.00400');
  assert.equal(formatMeasurementValue(12), '12.00');
  assert.throws(() => formatMeasurementValue(NaN), /finite/);
  assert.throws(() => formatMeasurementValue(Infinity), /finite/);
  assert.equal(measurementLabel('minimumDistance'), 'Minimum Distance');
});

test('presentation view ignores version and empty fields', () => {
  assert.equal(
    hasPresentationView({ version: 2, parts: [], faces: [], view: '', annotation: '' }),
    false,
  );
  assert.equal(
    hasPresentationView({
      parts: null,
      sections: null,
      feature_section: null,
      measurement: null,
    } as unknown as Presentation),
    false,
  );
  assert.equal(hasPresentationView({ measurement: { surfaces: [] } }), false);
  assert.equal(hasPresentationView({ compare_version: 2 }), true);
  assert.equal(
    hasPresentationView({ measurement: { surfaces: [{ part: 'a', face: 'Face1' }] } }),
    true,
  );
  assert.equal(hasPresentationView({ sections: [] }), false);
  assert.equal(hasPresentationView({ sections: [{ name: 'user', remove: true }] }), false);
  assert.equal(hasPresentationView({ sections: [{ name: 'cut', plane: [0, 0, 1, 0] }] }), true);
  assert.equal(
    hasPresentationView({ feature_section: { planes: [[0, 0, 1, 0]], ghost: false } }),
    true,
  );
});
