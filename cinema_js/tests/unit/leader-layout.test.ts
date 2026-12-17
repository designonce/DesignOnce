// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { type LeaderBox, layoutLeaders } from '../../src/api/leader-layout.ts';
import { ViewerError } from '../../src/core/errors.ts';

const bounds = { x: 8, y: 8, width: 384, height: 284 };
const anchor = { x: 100, y: 200, width: 64, height: 16 };

function overlap(a: LeaderBox, b: LeaderBox) {
  return a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height;
}

test('a single leader uses the first upper-right run, or turns left or down near an edge', () => {
  const [first] = layoutLeaders([anchor], { bounds });
  assert.deepEqual(first, {
    x: 140,
    y: 160,
    right: true,
    box: { x: 140, y: 144, width: 64, height: 16 },
    key: '1,-1,1.6',
  });
  const [left] = layoutLeaders([{ ...anchor, x: 330, previous: first.key }], { bounds });
  assert.deepEqual([left.x, left.y, left.right, left.key], [290, 160, false, '-1,-1,1.6']);
  const [down] = layoutLeaders([{ ...anchor, y: 30 }], { bounds });
  assert.deepEqual([down.x, down.y, down.right, down.key], [140, 70, true, '1,1,1.6']);
});

test('obstacles near text and line, and a taken box, move a leader', () => {
  const first = layoutLeaders([anchor], { bounds })[0];
  const [byText] = layoutLeaders([anchor], { bounds, avoid: [{ x: 175, y: 150 }] });
  assert.notEqual(byText.key, first.key);
  const [byLine] = layoutLeaders([anchor], { bounds, avoid: [{ x: 120, y: 180 }] });
  assert.notEqual(byLine.key, first.key);
  const [byBox] = layoutLeaders([{ ...anchor, previous: first.key }], {
    bounds,
    taken: [first.box],
  });
  assert.notEqual(byBox.key, first.key);
  assert.ok(!overlap(byBox.box, first.box));
});

test('earlier leaders reserve their boxes in input order', () => {
  const [first, second] = layoutLeaders([anchor, anchor], { bounds });
  assert.equal(first.key, '1,-1,1.6');
  assert.ok(!overlap(first.box, second.box));
});

test('the previous key keeps a candidate when its cost is close', () => {
  const [place] = layoutLeaders([{ ...anchor, previous: '1,-1,2.4' }], { bounds });
  assert.equal(place.key, '1,-1,2.4');
});

test('a small movement across the padding of the box or line keeps the same place', () => {
  const pad = 6;
  const offset = pad / Math.SQRT2;
  for (const point of [
    { x: 175, y: 160 + pad },
    { x: 120 + offset, y: 180 + offset },
  ]) {
    const [first] = layoutLeaders([anchor], {
      bounds,
      pad,
      avoid: [{ ...point, y: point.y + 0.1 }],
    });
    const [next] = layoutLeaders([{ ...anchor, previous: first.key }], {
      bounds,
      pad,
      avoid: [{ ...point, y: point.y - 0.1 }],
    });
    assert.equal(first.key, '1,-1,1.6');
    assert.equal(next.key, first.key);
  }
});

test('a crowded view needs a clear improvement to change the previous place', () => {
  // Only the shortest upper-right and lower-right runs fit.
  const bounds = { x: 8, y: 144, width: 384, height: 96 };
  const input = { ...anchor, previous: '1,-1,1.6' };
  const above = [150, 160, 170, 180].map((x) => ({ x, y: 150 }));
  const below = [150, 160, 170].map((x) => ({ x, y: 230 }));
  const [close] = layoutLeaders([input], { bounds, avoid: [...above, ...below] });
  assert.equal(close.key, input.previous);
  const [clear] = layoutLeaders([input], { bounds, avoid: above });
  assert.equal(clear.key, '1,1,1.6');
});

test('expensive alternatives cannot keep a label over a point when a clear place fits', () => {
  const avoid = [{ x: 175, y: 150 }, ...Array(50).fill({ x: 190, y: 130 })];
  const [place] = layoutLeaders([{ ...anchor, previous: '1,-1,1.6' }], { bounds, avoid });
  assert.equal(place.key, '1,1,1.6');
});

test('zero padding still counts points inside the text box and ignores the line', () => {
  const [place] = layoutLeaders([anchor], { bounds, pad: 0, avoid: [{ x: 120, y: 180 }] });
  assert.equal(place.key, '1,-1,1.6');
  const [moved] = layoutLeaders([anchor], { bounds, pad: 0, avoid: [{ x: 175, y: 150 }] });
  assert.notEqual(moved.key, place.key);
});

test('overlap is allowed when every candidate overlaps a taken box', () => {
  const [place] = layoutLeaders([anchor], { bounds, taken: [bounds] });
  assert.equal(place.key, '1,-1,1.6');
  assert.ok(overlap(place.box, bounds));
});

test('no candidate inside the bounds uses the upper-right fallback', () => {
  const [place] = layoutLeaders([anchor], { bounds: { x: 0, y: 0, width: 1, height: 1 } });
  assert.equal(place.key, '');
  assert.deepEqual(place.box, { x: 140, y: 144, width: 64, height: 16 });
});

test('invalid sizes throw an InvalidValue error', () => {
  const cases = [
    [[{ ...anchor, width: -1 }], { bounds }],
    [[{ ...anchor, height: Infinity }], { bounds }],
    [[anchor], { bounds: { ...bounds, width: NaN } }],
    [[anchor], { bounds, unit: -1 }],
    [[anchor], { bounds, pad: Infinity }],
  ] as const;
  for (const [leaders, options] of cases) {
    assert.throws(
      () => layoutLeaders(leaders, options),
      (error) => error instanceof ViewerError && error.code === 'InvalidValue',
    );
  }
});

test('site-sized inputs use its candidates and cost, without changing inputs', () => {
  const input = { x: 200, y: 200, width: 64, height: 16, previous: '-1,-1,2.4' };
  const avoid = [{ x: 220, y: 180 }];
  const options = { bounds, avoid, unit: 20, pad: 5 };
  const [place] = layoutLeaders([input], options);
  // The right-hand run crosses the obstacle; the previous left-hand run wins.
  assert.deepEqual([place.key, place.x, place.y], ['-1,-1,2.4', 152, 152]);
  assert.deepEqual(input, { x: 200, y: 200, width: 64, height: 16, previous: '-1,-1,2.4' });
  assert.deepEqual(avoid, [{ x: 220, y: 180 }]);
});
