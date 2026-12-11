// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { EdgeLayer } from '../../src/render/edges.ts';

test('moving contour uploads reuse the edge attributes until they outgrow them', () => {
  const layer = new EdgeLayer();
  layer.setSegments(new Float32Array([0, 0, 0, 1, 0, 0]), new Float32Array([0, 1, 0, 1, 1, 0]));
  const first = layer.geometry.getAttribute('instanceStart');
  layer.setSegments(new Float32Array([2, 0, 0]), new Float32Array([2, 1, 0]));
  assert.equal(layer.geometry.getAttribute('instanceStart'), first);
  assert.equal(first.getX(0), 2);
  assert.equal(layer.geometry.instanceCount, 1);
  layer.setSegments(new Float32Array(9), new Float32Array(9));
  assert.notEqual(layer.geometry.getAttribute('instanceStart'), first);
  assert.equal(layer.geometry.instanceCount, 3);
  layer.dispose();
});

test('an instance can omit highlighted edges and points without changing other instances', () => {
  const edges = new EdgeLayer();
  edges.apply({
    model: 'm',
    body: 'b',
    whole: true,
    faces: [],
    removedFaces: [],
    edges: [
      { id: 'a', vertices: [], points: new Float32Array([1, 0, 0, 2, 0, 0]) },
      { id: 'b', vertices: [], points: new Float32Array([3, 0, 0, 4, 0, 0]) },
    ],
    removedEdges: [],
    points: [{ id: 'a', position: new Float32Array([5, 0, 0]) }],
    bounds: { min: [0, 0, 0], max: [5, 0, 0] },
    closed: false,
    warnings: [],
  });
  const otherInstance = edges.mesh();
  const plain = edges.excluding(new Set(['a']));
  const normal = plain.mesh();
  const hidden = plain.mesh(true);
  assert.equal(edges.geometry.instanceCount, 3);
  assert.equal(normal.geometry, hidden.geometry);
  assert.equal(normal.geometry.instanceCount, 1);
  assert.equal(normal.geometry.getAttribute('instanceStart').getX(0), 3);
  assert.equal(otherInstance.geometry.instanceCount, 3);
  assert.equal(edges.subset(new Set(['a'])).geometry.instanceCount, 2);
  plain.dispose();
  assert.equal(otherInstance.geometry.instanceCount, 3);
});
