// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import type { PointerInput } from '../../src/core/input.ts';
import { TransformInput } from '../../src/render/transform-input.ts';

const pointer = (type: PointerInput['type'], id = 1): PointerInput => ({
  type,
  id,
  device: 'touch',
  x: 200,
  y: 150,
  button: 0,
  buttons: type === 'pointerup' ? 0 : 1,
  shiftKey: false,
  ctrlKey: false,
  altKey: false,
  metaKey: false,
});

function setup() {
  const calls: string[] = [];
  const input = new TransformInput();
  for (const [kind, index] of [
    ['section', 0],
    ['reference-gizmo', 0],
  ] as const) {
    input.add(
      { id: kind, kind, index },
      {
        hit: () => true,
        begin: () => calls.push(`${kind}:begin`),
        update: () => calls.push(`${kind}:update`),
        end: (_input, cancel) => calls.push(`${kind}:${cancel ? 'cancel' : 'end'}`),
      },
    );
  }
  return { input, calls };
}

test('overlapping reference and section controls have one owner without prior hover', () => {
  const { input, calls } = setup();
  const hits = input.probe([200, 150]);
  assert.equal(hits[0]?.kind, 'reference-gizmo');
  input.begin(hits[0], pointer('pointerdown'));
  input.update(pointer('pointermove'));
  input.end(pointer('pointerup'), false);
  assert.deepEqual(calls, [
    'reference-gizmo:begin',
    'reference-gizmo:update',
    'reference-gizmo:end',
  ]);
});

test('capture loss cancels only the claimed pointer', () => {
  const { input, calls } = setup();
  input.begin(input.probe([200, 150])[0], pointer('pointerdown'));
  input.update(pointer('pointermove', 2));
  input.end(pointer('pointercancel', 2), true);
  assert.deepEqual(calls, ['reference-gizmo:begin']);
  input.end(pointer('pointercancel'), true);
  assert.deepEqual(calls, ['reference-gizmo:begin', 'reference-gizmo:cancel']);
  input.dispose();
  assert.equal(calls.length, 2);
});
