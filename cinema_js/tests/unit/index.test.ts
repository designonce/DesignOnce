// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import * as THREE from 'three';
import { type LeaderInput, type LeaderLayoutOptions, layoutLeaders } from '../../src/index.ts';
import { version } from '../../src/version.ts';

test('the package gives its version and resolves three', () => {
  assert.match(version, /^\d+\.\d+\.\d+$/);
  assert.equal(THREE.REVISION, '180');
});

test('the package exports leader placement', () => {
  const leaders: LeaderInput[] = [{ x: 100, y: 100, width: 30, height: 12 }];
  const options: LeaderLayoutOptions = { bounds: { x: 0, y: 0, width: 300, height: 300 } };
  assert.equal(layoutLeaders(leaders, options)[0]?.right, true);
});
