// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { References } from '../../src/api/references.ts';
import { Vec3 } from '../../src/core/vec3.ts';

function point(colour: 'orange' | 'green' | 'blue' = 'orange') {
  return { kind: 'point' as const, colour, at: new Vec3(1, 2, 3) };
}

test('names count per colour and kind', () => {
  const references = new References();
  assert.equal(references.add(point()).name, 'orange point 1');
  assert.equal(references.add(point()).name, 'orange point 2');
  assert.equal(references.add(point('green')).name, 'green point 1');
  assert.equal(
    references.add({ kind: 'axis', colour: 'orange', anchor: new Vec3(), direction: new Vec3(1) })
      .name,
    'orange axis 1',
  );
});

test('removing points removes their lines', () => {
  const references = new References();
  const orange = references.add(point());
  const green = references.add(point('green'));
  references.add({ kind: 'line', colour: 'orange', from: orange.name, to: green.name });
  references.add({ kind: 'line', colour: 'green', from: green.name, to: green.name });

  references.removeKind('orange', 'point');

  assert.deepEqual(
    references.list().map(({ name }) => name),
    [green.name, 'green line 1'],
  );
});

test('badges list kinds in the order they were first added', () => {
  const references = new References();
  references.add({ kind: 'axis', colour: 'blue', anchor: new Vec3(), direction: new Vec3(1) });
  references.add(point('orange'));
  references.add({ kind: 'plane', colour: 'green', origin: new Vec3(), normal: new Vec3(0, 0, 1) });
  references.add(point('orange'));

  assert.deepEqual(references.badges(), [
    { colour: 'blue', kind: 'axis', count: 1 },
    { colour: 'orange', kind: 'point', count: 2 },
    { colour: 'green', kind: 'plane', count: 1 },
  ]);
});

test('a removed name is not reused', () => {
  const references = new References();
  references.add(point());
  references.removeKind('orange', 'point');
  assert.equal(references.add(point()).name, 'orange point 2');
});

test('onChange fires once per change', () => {
  const references = new References();
  let calls = 0;
  const unsubscribe = references.onChange(() => {
    calls += 1;
  });
  const added = references.add(point());
  references.update(added.name, { at: new Vec3(4, 5, 6) });
  references.clear();
  references.add(point());
  references.removeKind('orange', 'point');
  unsubscribe();
  references.add(point());

  assert.equal(calls, 5);
});
