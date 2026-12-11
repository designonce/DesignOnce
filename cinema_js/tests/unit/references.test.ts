// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import type { Model } from '../../src/api/model.ts';
import { ReferenceStore } from '../../src/api/reference-store.ts';

test('private badge removal removes dependent lines before points', () => {
  const owner = { session: Symbol(), incarnation: Symbol() };
  const store = new ReferenceStore(
    () => {},
    () => ({ name: 'shown' }) as Model,
  );
  const changes: string[] = [];
  store.onChange((reference, change) => changes.push(`${change}:${reference.kind}`));
  const first = store.add(owner, { kind: 'point', model: 'shown', at: [0, 0, 0] });
  const second = store.add(owner, { kind: 'point', model: 'shown', at: [1, 0, 0] });
  store.add(owner, { kind: 'line', model: 'shown', from: first.name, to: second.name });
  assert.deepEqual(store.badges(), [{ colour: 'orange', kind: 'point', count: 2 }]);
  store.removeKind('orange', 'point');
  assert.deepEqual(store.snapshot(), []);
  assert.deepEqual(changes.slice(-3), ['remove:line', 'remove:point', 'remove:point']);
  assert.equal(
    store.add(owner, { kind: 'point', model: 'shown', at: [0, 0, 0] }).name,
    'orange point 3',
  );
});
