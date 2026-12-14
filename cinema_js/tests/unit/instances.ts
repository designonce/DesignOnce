// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { Instance, type Node } from '../../src/api/model.ts';

/** A model's child or found node as an instance; the test fails when it is a node or missing. */
export function asInstance(item: Node | Instance | undefined): Instance {
  assert.ok(item instanceof Instance, 'expected an instance');
  return item;
}
