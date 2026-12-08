// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import type { Model } from '../../src/api/model.ts';
import { classify, matches, type ReportConfig } from '../../src/report/report.ts';

/** A model's instances as `classify` reads them. */
const model = (parts: Array<{ name: string; centre: number[]; group?: string }>) =>
  ({
    children: parts.map((p) => ({
      name: p.name,
      group: p.group,
      faces: () => undefined,
      centre: () => p.centre,
    })),
  }) as unknown as Model;

test('tags come from the context group, name patterns and centre conditions', () => {
  const config: ReportConfig = {
    tags: [
      ['plate', '^Cross-Slide Plate'],
      ['zwheel', 'V-Wheel', (c) => c[1] < 2],
      ['gwheel', 'V-Wheel', (c) => c[1] >= 2],
    ],
  };
  const parts = classify(
    model([
      { name: 'Cross-Slide Plate', centre: [0, 0, 0] },
      { name: 'V-Wheel 1', centre: [0, 1, 0] },
      { name: 'V-Wheel 2', centre: [0, 5, 0] },
      { name: 'Frame', centre: [0, 0, 0], group: 'context' },
      { name: 'Bolt', centre: [0, 0, 0] },
    ]),
    config,
  );
  assert.deepEqual(
    parts.map((p) => [...p.info.tags]),
    [['plate'], ['zwheel'], ['gwheel'], ['context'], ['hardware']],
  );
});

test('a step matches parts by tag, or every part for "all"', () => {
  const info = { name: 'x', tags: new Set(['pod']), centre: [0, 0, 0] as [number, number, number] };
  assert.equal(matches(info, ['pod', 'pump']), true);
  assert.equal(matches(info, ['pump']), false);
  assert.equal(matches(info, 'all'), true);
  assert.equal(matches(info, undefined), false);
});
