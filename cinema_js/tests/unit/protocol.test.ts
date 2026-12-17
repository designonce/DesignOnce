// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { ViewerError } from '../../src/core/errors.ts';
import { errorRecord, rebuildError, transfersOf } from '../../src/kernel/protocol.ts';
import { golf } from './golf.ts';

test("golf's errors keep their fields across a message", () => {
  let thrown: unknown;
  try {
    golf.Part.cuboid(-1, 1, 1);
  } catch (e) {
    thrown = e;
  }
  const back = rebuildError(structuredClone(errorRecord(thrown))) as Error &
    Record<string, unknown>;
  const original = thrown as Record<string, unknown>;
  assert.equal(back.name, 'GolfError');
  assert.equal(back.kind, original.kind);
  assert.equal(back.operation, original.operation);
  assert.deepEqual(back.entities, original.entities);
});

test('worker errors keep missing entities aligned with record keys and operands', () => {
  const original = {
    name: 'GolfError',
    message: 'outside',
    kind: 'Failed',
    operation: 'cut',
    entities: [null, 'Face#2@history'],
    debug_record_keys: ['Face(1v1)', 'Face(2v1)'],
    operand_indices: [null, 1],
  };
  const back = rebuildError(
    structuredClone(
      errorRecord({
        ...original,
        debug_record_keys: original.debug_record_keys.map((text) => ({ text: () => text })),
      }),
    ),
  ) as Error & Record<string, unknown>;
  assert.deepEqual(back.entities, original.entities);
  assert.deepEqual(back.debug_record_keys, original.debug_record_keys);
  assert.deepEqual(back.operand_indices, original.operand_indices);
});

test("the viewer's errors keep their code, and other errors their message", () => {
  const viewer = rebuildError(structuredClone(errorRecord(new ViewerError('NotFound', 'no part'))));
  assert.ok(viewer instanceof ViewerError && viewer.code === 'NotFound');
  const plain = rebuildError(structuredClone(errorRecord(new TypeError('bad'))));
  assert.equal(plain.message, 'bad');
  assert.ok(plain.stack);
});

test('transfersOf finds every buffer under typed arrays', () => {
  assert.equal(transfersOf({ a: new Float32Array(3), b: [new Uint32Array(2)] }).length, 2);
});
