// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { EdgeLayer } from '../../src/render/edges.ts';

test('CAD tube uses sampled segments, flat ends and the given millimetre radius', () => {
  const layer = new EdgeLayer();
  layer.apply({
    whole: true,
    model: 'm',
    body: 'b',
    points: [],
    edges: [{ id: 'Edge(1)', points: new Float32Array([0, 0, 0, 2, 0, 0, 2, 2, 0]) }],
    removedEdges: [],
  } as Parameters<EdgeLayer['apply']>[0]);
  const mesh = layer.tube(new Set(['Edge(1)']), 0.5);
  assert.ok(mesh);
  const positions = mesh.geometry.getAttribute('position');
  assert.ok(positions.count > 0);
  const xs = Array.from({ length: positions.count }, (_, i) => positions.getX(i));
  assert.equal(Math.min(...xs), 0);
  assert.equal(Math.max(...xs), 2.5);
  assert.equal(mesh.geometry.getIndex()?.count, 2 * (10 * 6 + 8 * 6));
  // There are only two rings per straight segment, with no spline samples.
  assert.equal(positions.count, 40);
  assert.equal(positions.getX(0), 0);
  assert.equal(positions.getX(10), 2);
  assert.equal(Math.abs(positions.getX(20) - 2), 0.5);
  mesh.geometry.dispose();
  mesh.material.dispose();
  layer.apply({
    whole: false,
    model: 'm',
    body: 'b',
    edges: [{ id: 'Edge(1)', points: new Float32Array([0, 0, 0, 4, 0, 0]) }],
    removedEdges: [],
  } as Parameters<EdgeLayer['apply']>[0]);
  const edited = layer.tube(new Set(['Edge(1)']), 0.5);
  assert.equal(edited?.geometry.getAttribute('position').count, 20);
  assert.equal(edited.geometry.getAttribute('position').getX(10), 4);
  edited.geometry.dispose();
  edited.material.dispose();
  layer.apply({
    whole: false,
    model: 'm',
    body: 'b',
    edges: [],
    removedEdges: ['Edge(1)'],
  } as Parameters<EdgeLayer['apply']>[0]);
  assert.equal(layer.tube(new Set(['Edge(1)']), 0.5), null);
  layer.dispose();
});
