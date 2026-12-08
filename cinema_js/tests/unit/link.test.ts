// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { FakeRenderer } from '../../src/api/fake-renderer.ts';
import { link } from '../../src/api/link.ts';
import { Session } from '../../src/api/session.ts';
import { createViewer, type Viewer } from '../../src/api/viewer.ts';
import { cameraState } from '../../src/core/camera.ts';
import { relativeOrientation } from '../../src/core/link-rotation.ts';

function make(): Viewer {
  return createViewer(
    {} as HTMLElement,
    {},
    {
      session: new Session(async () => {
        throw Error('no kernel');
      }, 'page'),
      port: () => new FakeRenderer(),
    },
  );
}
const near = (a: readonly number[], b: readonly number[]) =>
  a.every((v, i) => Math.abs(v - b[i]) < 1e-9);

test('group link validates members and channels before changing cameras', () => {
  const a = make(),
    b = make();
  const pair = [a, b] as const;
  assert.throws(() => link([a]), { code: 'InvalidValue', path: 'link.viewers' });
  assert.throws(() => link([a, a]), { code: 'InvalidValue', path: 'link.viewers' });
  assert.throws(() => link(pair, { rotate: false, pan: false, zoom: false }), {
    code: 'InvalidValue',
    path: 'link.options',
  });
  assert.throws(() => link(pair, { zoom: 'no' } as unknown as { zoom: boolean }), {
    code: 'InvalidValue',
    path: 'link.zoom',
  });
  a.dispose();
  assert.throws(() => link(pair), { code: 'NotFound' });
  assert.throws(() => a.link(b), { code: 'NotFound' });
  b.dispose();
});

test('default pair immediately copies the full camera; either side follows, once per event', () => {
  const a = make(),
    b = make();
  a.camera.setState({ direction: [0, 1, 0], up: [0, 0, 1], target: [1, 2, 3], height: 42 }, 210);
  const off = a.link(b);
  assert.deepEqual(cameraState(b.camera), cameraState(a.camera));
  assert.equal(b.camera.zoom, 5);
  let ca = 0,
    cb = 0;
  a.on('camerachange', () => ca++);
  b.on('camerachange', () => cb++);
  a.camera.setState(cameraState(a.camera));
  assert.equal(cb, 0, 'an unchanged camera does not notify a linked viewer');
  ca = 0;
  b.camera.height = 20;
  assert.equal(ca, 1);
  assert.equal(cb, 1);
  assert.deepEqual(cameraState(a.camera), cameraState(b.camera));
  assert.equal(a.camera.zoom, b.camera.zoom);
  a.camera.setState({ ...cameraState(a.camera), direction: [1, 0, 0], up: [0, 0, 1] });
  assert.deepEqual(cameraState(b.camera), cameraState(a.camera));
  off();
  a.dispose();
  b.dispose();
});

test('unchanged linked channels do not notify or redraw the destination', () => {
  const a = make(),
    b = make(),
    c = make();
  const off = link([a, b, c], { rotate: false, zoom: false });
  let updates = 0;
  b.on('camerachange', () => updates++);
  c.on('camerachange', () => updates++);
  a.camera.setView('front', { fit: false });
  assert.equal(updates, 0);
  a.camera.target = [1, 2, 3];
  assert.equal(updates, 2);
  off();
  a.dispose();
  b.dispose();
  c.dispose();
});

test('rotate-only preserves target and height, and the top/front relationship in either direction', () => {
  const a = make(),
    b = make();
  a.camera.setView('front', { fit: false });
  b.camera.setView('top', { fit: false });
  b.camera.target = [5, 6, 7];
  b.camera.height = 24;
  const startA = cameraState(a.camera),
    startB = cameraState(b.camera);
  const off = a.link(b, { pan: false, zoom: false });
  assert.ok(near(b.camera.direction, startB.direction));
  a.camera.setState({ ...startA, direction: [1, 0, 0], up: [0, 0, 1] });
  // A quarter turn of the front view rotates the top view's up axis, not its facing.
  assert.ok(near(b.camera.direction, [0, 0, -1]));
  assert.ok(near(b.camera.up.toArray(), [1, 0, 0]));
  assert.deepEqual(b.camera.target.toArray(), [5, 6, 7]);
  assert.equal(b.camera.height, 24);
  b.camera.setView('top', { fit: false });
  assert.ok(near(a.camera.direction, startA.direction));
  assert.ok(near(a.camera.up.toArray(), startA.up));
  off();
  a.dispose();
  b.dispose();
});

test('link options are captured when linking, not read again from the caller', () => {
  const a = make(),
    b = make();
  b.camera.setView('top', { fit: false });
  const options = { rotate: false, pan: false, zoom: true };
  const off = a.link(b, options);
  options.rotate = true;
  options.zoom = false;
  a.camera.setState({ ...cameraState(a.camera), direction: [1, 0, 0], height: 12 });
  assert.ok(near(b.camera.direction, [0, 0, -1]));
  assert.equal(b.camera.height, 12);
  off();
  a.dispose();
  b.dispose();
});

test('pan-only and zoom-only keep other channels independent', () => {
  const a = make(),
    b = make();
  b.camera.setView('top', { fit: false });
  const original = cameraState(b.camera);
  const pan = a.link(b, { rotate: false, zoom: false });
  a.camera.setState({ direction: [1, 0, 0], up: [0, 0, 1], target: [4, 5, 6], height: 39 });
  assert.deepEqual(b.camera.target.toArray(), [4, 5, 6]);
  assert.ok(near(b.camera.direction, original.direction));
  assert.equal(b.camera.height, original.height);
  pan();
  const zoom = a.link(b, { rotate: false, pan: false });
  a.camera.setState({ ...cameraState(a.camera), target: [7, 8, 9], height: 8 });
  assert.equal(b.camera.height, 8);
  assert.deepEqual(b.camera.target.toArray(), [4, 5, 6]);
  assert.ok(near(b.camera.direction, original.direction));
  zoom();
  a.dispose();
  b.dispose();
});

test('linked zoom copies target-plane height across projections without copying the lens', () => {
  const a = make(),
    b = make();
  a.camera.projection = 'perspective';
  a.camera.fov = 38;
  a.camera.height = 50;
  b.camera.fov = 70;
  const off = a.link(b);
  assert.equal(b.camera.projection, 'orthographic');
  assert.equal(b.camera.height, 50);
  b.camera.height = 24;
  assert.ok(Math.abs(a.camera.height - 24) < 1e-10);
  assert.equal(a.camera.fov, 38);
  b.camera.projection = 'perspective';
  assert.equal(b.camera.fov, 70);
  a.camera.height = 12;
  assert.ok(Math.abs(b.camera.height - 12) < 1e-10);
  assert.equal(b.camera.fov, 70);
  off();
  a.dispose();
  b.dispose();
});

test('a three-view group and a cycle emit once per viewer, unlink and dispose stop updates', () => {
  const a = make(),
    b = make(),
    c = make();
  a.camera.setView('front', { fit: false });
  b.camera.setView('top', { fit: false });
  c.camera.setView('right', { fit: false });
  const original = [a, b, c].map((v) => cameraState(v.camera));
  const off = link([a, b, c], { pan: false, zoom: false });
  const cycle = c.link(a, { pan: false, zoom: false });
  const counts = [0, 0, 0];
  for (const [i, viewer] of [a, b, c].entries()) {
    viewer.on('camerachange', () => {
      counts[i]++;
    });
  }
  a.camera.setState({ ...original[0], direction: [1, 0, 0] });
  assert.deepEqual(counts, [1, 1, 1]);
  assert.ok(
    near(
      b.camera.direction,
      relativeOrientation(cameraState(a.camera), original[0], original[1]).direction,
    ),
  );
  assert.ok(
    near(
      c.camera.direction,
      relativeOrientation(cameraState(a.camera), original[0], original[2]).direction,
    ),
  );
  off();
  cycle();
  a.camera.setView('right', { fit: false });
  assert.deepEqual(counts, [2, 1, 1]);
  const again = a.link(b);
  b.dispose();
  a.camera.setView('top', { fit: false });
  assert.deepEqual(counts, [3, 2, 1]);
  again();
  a.dispose();
  c.dispose();
});
