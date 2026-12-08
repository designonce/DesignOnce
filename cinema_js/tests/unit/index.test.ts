// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import * as THREE from 'three';
import { version } from '../../src/version.ts';

test('the package gives its version and resolves three', () => {
  assert.match(version, /^\d+\.\d+\.\d+$/);
  assert.equal(THREE.REVISION, '180');
});
