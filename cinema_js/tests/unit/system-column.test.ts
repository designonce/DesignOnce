// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { decodeSystemColumn } from '../../src/api/system-column.ts';

test('decimal blocks use decimal parsing and preserve constant signed zero', () => {
  const values = decodeSystemColumn(
    {
      blocks: [
        { exponent: -3, first: 1000, deltas: Array(1023).fill(1) },
        { count: 1024, value: -0 },
        [0, 1, 1e100, -1e100, 2 ** -1022, Number.MIN_VALUE],
      ],
    },
    'values',
  );
  assert.deepEqual(
    values,
    Float64Array.from([
      ...Array.from({ length: 1024 }, (_, i) => Number(`${1000 + i}e-3`)),
      ...Array(1024).fill(-0),
      0,
      1,
      1e100,
      -1e100,
      2 ** -1022,
      Number.MIN_VALUE,
    ]),
  );
});

test('invalid blocks reject unbounded expansion, unsafe arithmetic and nonfinite values', () => {
  for (const block of [
    { count: 1025, value: 1 },
    { count: 0, value: 1 },
    { count: 1, value: NaN },
    { count: 1, value: '1' },
    { exponent: 309, first: 1, deltas: [] },
    { exponent: 308, first: 9, deltas: [] },
    { exponent: 0, first: 2 ** 52 - 1, deltas: [1] },
    { exponent: 0, first: 1, deltas: [0.5] },
    { exponent: 0, first: 1, deltas: Array(1024).fill(0) },
    [],
    [NaN],
    Array(1025).fill(0),
    null,
  ])
    assert.throws(() => decodeSystemColumn({ blocks: [block] }, 'values'), /values.*invalid/);
});
