// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { DecodeError, decode } from '../../src/transfer/msgpack.ts';

const bytes = (...values: number[]) => new Uint8Array(values);

test('integers of every width', () => {
  assert.equal(decode(bytes(0x7f)), 127);
  assert.equal(decode(bytes(0xff)), -1);
  assert.equal(decode(bytes(0xcc, 200)), 200);
  assert.equal(decode(bytes(0xcd, 0x01, 0x00)), 256);
  assert.equal(decode(bytes(0xce, 0, 1, 0, 0)), 65536);
  assert.equal(decode(bytes(0xcf, 0, 0, 0, 1, 0, 0, 0, 0)), 2 ** 32);
  assert.equal(decode(bytes(0xd0, 0x80)), -128);
  assert.equal(decode(bytes(0xd1, 0xff, 0x00)), -256);
  assert.equal(decode(bytes(0xd2, 0xff, 0xff, 0xff, 0xff)), -1);
  assert.equal(decode(bytes(0xd3, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xfe)), -2);
});

test('floats, nil and booleans', () => {
  assert.equal(decode(bytes(0xca, 0x3f, 0xc0, 0, 0)), 1.5);
  assert.equal(decode(bytes(0xcb, 0x40, 0x09, 0x21, 0xfb, 0x54, 0x44, 0x2d, 0x18)), Math.PI);
  assert.equal(decode(bytes(0xc0)), null);
  assert.equal(decode(bytes(0xc2)), false);
  assert.equal(decode(bytes(0xc3)), true);
});

test('strings, binary, arrays and maps', () => {
  assert.equal(decode(bytes(0xa2, 0x68, 0x69)), 'hi');
  assert.equal(decode(bytes(0xd9, 2, 0x68, 0x69)), 'hi');
  assert.deepEqual(decode(bytes(0xc4, 2, 7, 8)), bytes(7, 8));
  assert.deepEqual(decode(bytes(0x92, 1, 2)), [1, 2]);
  assert.deepEqual(decode(bytes(0xdc, 0, 1, 3)), [3]);
  assert.deepEqual(decode(bytes(0x81, 0xa1, 0x61, 1)), { a: 1 });
  assert.deepEqual(decode(bytes(0xde, 0, 1, 0xa1, 0x62, 0x90)), { b: [] });
});

test('integers past 2^53 are refused', () => {
  assert.throws(() => decode(bytes(0xcf, 0xff, 0, 0, 0, 0, 0, 0, 0)), DecodeError);
});

test('truncated input and trailing bytes throw', () => {
  assert.throws(() => decode(bytes(0x92, 1)), DecodeError);
  assert.throws(() => decode(bytes(0xcd, 1)), DecodeError);
  assert.throws(() => decode(bytes(1, 2)), DecodeError);
});
