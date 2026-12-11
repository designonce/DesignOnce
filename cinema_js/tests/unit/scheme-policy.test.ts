// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { cameraPolicy } from '../../src/core/schemes.ts';

test('default camera policy leaves drag smoothing to the action and keeps the pivot', () => {
  const policy = cameraPolicy();
  assert.equal(policy.smoothing, 'configured');
  assert.equal(policy.wheelGain, 1);
  assert.equal(policy.orbitGain, 0.003);
  assert.equal(policy.stopEasingOnPress, true);
});
