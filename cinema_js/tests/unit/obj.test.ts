// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// OBJ files, read with Three.js's OBJLoader without the kernel.

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { FakeRenderer } from '../../src/api/fake-renderer.ts';
import type { Instance } from '../../src/api/model.ts';
import { Session } from '../../src/api/session.ts';
import { isObj } from '../../src/api/sources.ts';
import { createViewer, useObjReader } from '../../src/api/viewer.ts';
import { directTransport } from '../../src/kernel/client.ts';
import { createKernel } from '../../src/kernel/kernel.ts';
import { dataModuleLoader } from '../../src/kernel/module-loader.ts';
import { objEvents } from '../../src/transfer/obj.ts';
import { golf } from './golf.ts';

/** A unit cube as object `name`, moved `dx` along x; `first` is its first vertex's number. */
const cube = (name: string, dx: number, first: number): string => {
  const v = [
    [0, 0, 0],
    [1, 0, 0],
    [1, 1, 0],
    [0, 1, 0],
    [0, 0, 1],
    [1, 0, 1],
    [1, 1, 1],
    [0, 1, 1],
  ].map(([x, y, z]) => `v ${x + dx} ${y} ${z}`);
  const quads = [
    [1, 4, 3, 2],
    [5, 6, 7, 8],
    [1, 2, 6, 5],
    [2, 3, 7, 6],
    [3, 4, 8, 7],
    [4, 1, 5, 8],
  ].map((q) => `f ${q.map((i) => i + first - 1).join(' ')}`);
  return [`o ${name}`, ...v, ...quads].join('\n');
};

const bytes = new TextEncoder().encode(
  `# two cubes\n${cube('left', 0, 1)}\n${cube('right', 3, 9)}\n`,
);

test('an OBJ file is known by its name or by its first lines', () => {
  assert.ok(isObj('thing.OBJ', new Uint8Array()));
  assert.ok(isObj('', bytes));
  assert.ok(!isObj('model.step', new TextEncoder().encode('ISO-10303-21;\nHEADER;')));
});

test('each object of an OBJ file is a part, with edges where the surface turns', () => {
  const { nodes, bodies } = objEvents('cubes', bytes);
  assert.deepEqual(
    nodes.map((n) => n.name),
    ['left', 'right'],
  );
  const [left, right] = bodies;
  // Six squares of two triangles each.
  assert.equal(left.faces[0].positions.length, 6 * 2 * 3 * 3);
  // A cube's twelve edges; the lines across its squares are flat, so they are not edges.
  assert.equal(left.edges.length, 12);
  assert.deepEqual(right.bounds, { min: [3, 0, 0], max: [4, 1, 1] });
  assert.ok(bodies.every((b) => !b.closed));
});

test('viewer.load draws an OBJ file without the kernel', async () => {
  useObjReader(objEvents);
  const session = new Session(async (s) => {
    s.host = createKernel(golf, 'page', dataModuleLoader);
    return directTransport(s.host);
  }, 'page');
  const viewer = createViewer(
    {} as HTMLElement,
    { kernel: 'page' },
    { session, port: () => new FakeRenderer() },
  );
  const loaded = await viewer.load(new Blob([bytes]));
  assert.deepEqual(
    loaded.children.map((c) => c.name),
    ['left', 'right'],
  );
  const right = loaded.children[1] as Instance;
  assert.deepEqual(right.edgeIds, []);
  assert.deepEqual(right.faceIds, []);
  assert.throws(() => right.faces('Face(1v1)'), { code: 'CapabilityMissing' });
  const hit = viewer.pickRay([3.5, 0.4, 2], [0, 0, -1])[0];
  assert.ok(hit);
  assert.equal('id' in hit, false);
  assert.equal('selection' in hit, false);
  viewer.select(hit);
  assert.equal(viewer.selectionGroupOf(hit), 'orange');
  assert.deepEqual(viewer.selectionFromHit(hit).ids, []);
  const centre = right.centre();
  assert.ok(centre);
  assert.ok(Math.abs(centre[0] - 3.5) < 1e-6, `the middle of the right cube: ${centre}`);
});
