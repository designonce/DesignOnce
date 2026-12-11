// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// `controls-cases.json` against the controls as they are now: the Rust crate `viewer_navigation`
// replays the file, so a change to the controls must write it again
// (`node tests/unit/make-controls-cases.ts`).

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { controlsCases, perspectiveControlsCases } from './make-controls-cases.ts';

test('controls-cases.json is what the controls do now', () => {
  const stored = JSON.parse(
    readFileSync(new URL('./controls-cases.json', import.meta.url), 'utf8'),
  );
  // Through JSON, as the file holds it: -0 becomes 0 and Infinity null.
  const now = JSON.parse(JSON.stringify(controlsCases()));
  assert.deepEqual(now, stored);
});

test('the recorded mouse cases use select bindings', () => {
  const controls = controlsCases().controls;
  const mouseDown = (name: string) => {
    const scenario = controls.find((item) => item.name === name);
    assert.ok(scenario, `missing ${name}`);
    const action = scenario.actions.find(
      (item) =>
        'event' in item && item.event.type === 'pointerdown' && item.event.device === 'mouse',
    );
    assert.ok(action && 'event' in action && 'button' in action.event);
    return action.event;
  };
  const orbit = mouseDown('orbit drags about the held view centre');
  assert.equal(orbit.button, 2, 'right orbits');
  const roll = mouseDown('roll with Shift and the right button');
  assert.equal(roll.button, 2);
  assert.equal(roll.shiftKey, true, 'Shift+right rolls');
  const pan = mouseDown('a pan moves the view centre the next orbit turns about');
  assert.equal(pan.button, 1, 'middle pans');
  const select = mouseDown('left click selects without moving the camera');
  assert.equal(select.button, 0, 'left selects');
});

test('perspective controls cases match the TypeScript controls', () => {
  const stored = JSON.parse(
    readFileSync(new URL('./perspective-controls-cases.json', import.meta.url), 'utf8'),
  );
  const now = JSON.parse(JSON.stringify(perspectiveControlsCases()));
  assert.deepEqual(now, stored);
});

test('perspective scripts preserve reviewed camera and pivot outcomes independently of the fixture', () => {
  // Hand-reviewed outcomes: changing both the generator and its JSON cannot silently change them.
  const expected = new Map<
    string,
    { height: number; pivot?: [number, number, number]; target?: [number, number, number] }
  >([
    [
      'perspective: sticky auto pivot with crop',
      {
        height: 60.403679117822556,
        pivot: [5, 0, 10],
        target: [3.2874991222546885, -0.8457559770838498, 10.172689623742757],
      },
    ],
    [
      'perspective: clipped auto pivot and click',
      { height: 15.701912231133516, pivot: [14.320198056720487, -10, 19.820239969056278] },
    ],
    [
      'perspective: clipped auto pivot stays at the hit',
      { height: 15.361247251415683, pivot: [14.320198056720487, -10, 19.820239969056278] },
    ],
    ['perspective: roll about the target', { height: 60.403679117822556 }],
    [
      'perspective: pan at picked depth and pan limit',
      {
        height: 60.403679117822556,
        target: [48.80655518960353, 44.21755016856318, 10.410994978959646],
      },
    ],
    ['perspective: cursor dolly and zoom limits', { height: 127.3209255877577 }],
    ['perspective: dolly without cursor hit', { height: 65.99101943622112 }],
    ['perspective: surface standoff', { height: 9.36074803768603, target: [5, 0, 10] }],
    ['perspective: picked dolly respects minimum eye distance', { height: 4, target: [0, 0, 0] }],
    [
      'perspective: infinity dolly without hit',
      {
        height: 0.02,
        target: [-0.009285987358764071, 0.009285987358764071, -0.009285987358764071],
      },
    ],
    ['perspective: keys and named view easing', { height: 59.36409264094035 }],
    ['perspective: smoothed wheel', { height: 59.05257774898468 }],
    [
      'perspective: two fingers pan across a picked face',
      { height: 47.06860703333576, target: [2.4838364086509443, 0, 10] },
    ],
    ['perspective: pinch, twist and pan', { height: 61.42342259524733 }],
    ['perspective: spin', { height: 60.403679117822556 }],
  ]);
  const cases = perspectiveControlsCases().controls;
  assert.equal(cases.length, expected.size);
  for (const scenario of cases) {
    const reviewed = expected.get(scenario.name);
    assert.ok(reviewed, `unreviewed script ${scenario.name}`);
    const records = scenario.records;
    const final = records.at(-1)?.camera;
    assert.ok(final, `empty script ${scenario.name}`);
    assert.ok(
      Math.abs(final.height - reviewed.height) < 1e-7,
      `${scenario.name}: height ${final.height}`,
    );
    assert.equal(final.fov, 50, `${scenario.name}: fixed FOV`);
    assert.ok(
      Math.abs((final.distance as number) - final.height / (2 * Math.tan((25 * Math.PI) / 180))) <
        1e-7,
    );
    if (reviewed.target)
      reviewed.target.forEach((v, i) => {
        assert.ok(Math.abs(final.target[i] - v) < 1e-7, `${scenario.name}: target ${i}`);
      });
    if (reviewed.pivot) {
      const pivot = records.flatMap((record) => record.pivots).find((p) => p !== null);
      assert.ok(pivot, `${scenario.name}: no pivot`);
      reviewed.pivot.forEach((v, i) => {
        assert.ok(Math.abs(pivot[i] - v) < 1e-7, `${scenario.name}: pivot ${i}`);
      });
    }
  }
});
