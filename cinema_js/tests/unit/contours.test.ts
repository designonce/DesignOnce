// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import test from 'node:test';
import { Matrix4, OrthographicCamera, PerspectiveCamera, Vector3 } from 'three';
import type { FaceMesh } from '../../src/kernel/mesh.ts';
import { contourSegments } from '../../src/render/contours.ts';

// An indexed latitude/longitude sphere, with no CAD boundary at its silhouette.
function sphere(rings = 41): FaceMesh {
  const positions: number[] = [],
    normals: number[] = [],
    triangles: number[] = [];
  const slices = 80;
  for (let j = 0; j <= rings; j++) {
    const latitude = (Math.PI * j) / rings;
    for (let k = 0; k <= slices; k++) {
      const longitude = (2 * Math.PI * k) / slices;
      const xyz = [
        Math.sin(latitude) * Math.cos(longitude),
        Math.sin(latitude) * Math.sin(longitude),
        Math.cos(latitude),
      ];
      positions.push(...xyz);
      normals.push(...xyz);
      if (j && k) {
        const a = (j - 1) * (slices + 1) + k - 1,
          b = a + slices + 1;
        triangles.push(a, b, a + 1, a + 1, b, b + 1);
      }
    }
  }
  return {
    id: 'sphere',
    positions: new Float32Array(positions),
    normals: new Float32Array(normals),
    triangles: new Uint32Array(triangles),
    edges: [],
  } as FaceMesh;
}

test('sphere silhouette forms a closed loop at its projected radius', () => {
  const camera = new OrthographicCamera(-2, 2, 2, -2, 0.1, 10);
  camera.position.set(0, 0, 4);
  camera.lookAt(0, 0, 0);
  camera.updateMatrixWorld();
  const { starts, ends } = contourSegments(sphere(), new Matrix4(), camera);
  assert.ok(starts.length > 100);
  assert.equal(starts.length, ends.length);
  // Every end meets another segment, including across the longitude seam.
  const key = (p: Float32Array, i: number) =>
    [p[i], p[i + 1], p[i + 2]].map((v) => Math.round(v * 1e4)).join(',');
  const degree = new Map<string, number>();
  for (let i = 0; i < starts.length; i += 3) {
    for (const p of [starts, ends]) degree.set(key(p, i), (degree.get(key(p, i)) ?? 0) + 1);
    assert.ok(Math.abs(Math.hypot(starts[i], starts[i + 1]) - 1) < 0.01);
  }
  assert.ok([...degree.values()].every((n) => n >= 2));
  const equator = contourSegments(sphere(40), new Matrix4(), camera);
  assert.ok(equator.starts.length > 100, 'crossings at exactly zero on a vertex ring');
  camera.zoom = 4;
  camera.updateProjectionMatrix();
  assert.deepEqual(contourSegments(sphere(), new Matrix4(), camera).starts, starts);
});

test('a curved face split at its silhouette leaves its real boundary as the only line', () => {
  const camera = new OrthographicCamera(-2, 2, 2, -2, 0.1, 10);
  camera.position.set(0, 0, 4);
  camera.lookAt(0, 0, 0);
  camera.updateMatrixWorld();
  const whole = sphere(40);
  const halves = [1, -1].map((side) => ({
    ...whole,
    triangles: Uint32Array.from(whole.triangles).filter((_index, at) => {
      const first = Math.floor(at / 3) * 3;
      return [0, 1, 2].every(
        (k) => side * whole.positions[whole.triangles[first + k] * 3 + 2] >= -1e-6,
      );
    }),
  }));
  // The equator is a real boundary shared by the two curved CAD faces. Its edge renderer draws
  // one line; neither face should contribute a second one there.
  for (const half of halves)
    assert.equal(contourSegments(half, new Matrix4(), camera).starts.length, 0);
  // A face with one zero-valued boundary edge and an interior zero crossing.
  const positions = new Float32Array([0, 1, 0, 0, -1, 0, 0, 0, 1]);
  const normals = new Float32Array([1, 0, 0, 1, 0, 0, 0, 0, 1]);
  const split = { ...whole, positions, normals, triangles: new Uint32Array([0, 1, 2]) };
  assert.equal(contourSegments(split, new Matrix4(), camera).starts.length, 0);
  // A crossing ending at a boundary vertex, but not running along its edge, survives.
  const crossing = { ...split, normals: new Float32Array([1, 0, 0, 0, 0, 1, 0, 0, -1]) };
  assert.equal(contourSegments(crossing, new Matrix4(), camera).starts.length, 3);
});

test('perspective view and instance placement change the crossings', () => {
  const camera = new PerspectiveCamera(50, 1, 0.1, 20);
  camera.position.set(0, 0, 4);
  camera.lookAt(0, 0, 0);
  camera.updateMatrixWorld();
  const face = sphere();
  const first = contourSegments(face, new Matrix4(), camera).starts;
  camera.position.set(1, 0, 4);
  camera.lookAt(0, 0, 0);
  camera.updateMatrixWorld();
  assert.notDeepEqual(contourSegments(face, new Matrix4(), camera).starts, first);
  assert.notDeepEqual(
    contourSegments(face, new Matrix4().makeTranslation(2, 0, 0), camera).starts,
    first,
  );
  assert.ok(new Vector3(first[0], first[1], first[2]).length() > 0.9);
});

test('a span along a straight boundary of several mesh edges is no contour, near or far', () => {
  const camera = new OrthographicCamera(-30, 30, 30, -30, 0.1, 10);
  camera.position.set(0, 0, 4);
  camera.lookAt(0, 0, 0);
  camera.updateMatrixWorld();
  const positions: number[] = [],
    normals: number[] = [],
    triangles: number[] = [];
  const vertex = (p: number[], n: number[]) => {
    positions.push(...p);
    normals.push(...n);
    return positions.length / 3 - 1;
  };
  const up = [0, 0.6, 0.8],
    down = [0, 0.6, -0.8];
  // A sliver with two edges on one line and a triangle on its long side: crossings on both short
  // edges make a span along the boundary. `lift` moves the middle point off the line.
  const sliver = (x: number, y: number, length: number, lift: number) => {
    const a = vertex([x, y, 0], up),
      b = vertex([x + length / 2, y + lift, 0], down),
      c = vertex([x + length, y, 0], up),
      d = vertex([x + length / 2, y + 1, 0], [0, 0, 1]);
    triangles.push(a, b, c, a, c, d);
  };
  // A strip of short boundary edges, with no crossings, so that the boundaries are many and short.
  const strip = () => {
    for (let i = 0; i <= 200; i++) {
      vertex([i * 0.1, 5, 0], [0, 0, 1]);
      vertex([i * 0.1, 6, 0], [0, 0, 1]);
      if (i) {
        const k = positions.length / 3 - 4;
        triangles.push(k, k + 2, k + 1, k + 1, k + 2, k + 3);
      }
    }
  };
  const face = (lift: number): FaceMesh => {
    positions.length = normals.length = triangles.length = 0;
    strip();
    sliver(0, 0, 20, lift);
    sliver(0, -3, 0.2, lift);
    return {
      id: 'slivers',
      positions: new Float32Array(positions),
      normals: new Float32Array(normals),
      triangles: new Uint32Array(triangles),
    };
  };
  assert.equal(contourSegments(face(0), new Matrix4(), camera).starts.length, 0);
  assert.equal(contourSegments(face(0.001), new Matrix4(), camera).starts.length, 6);
});
