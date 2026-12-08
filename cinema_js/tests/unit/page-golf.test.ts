// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { pageGolf } from '../../src/api/golf.ts';

test('failed page-mode loads are evicted so the next attempt fetches again', async (t) => {
  let calls = 0;
  t.mock.method(globalThis, 'fetch', async () => {
    calls++;
    throw new Error(`binary failure ${calls}`);
  });
  const base = 'https://retry.test/kernel/';
  const first = pageGolf(base);
  await assert.rejects(first, /binary failure 1/);
  await assert.rejects(pageGolf(base), /binary failure 2/);
  assert.equal(calls, 2);
});
