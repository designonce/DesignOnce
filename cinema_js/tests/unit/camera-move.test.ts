// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// examples/camera-move.js with a viewer on the fake drawing layer and frames run by the test.

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { runInNewContext } from 'node:vm';
import { FakeRenderer } from '../../src/api/fake-renderer.ts';
import type { PortInput } from '../../src/api/port.ts';
import { Session } from '../../src/api/session.ts';
import { createViewer, type Viewer } from '../../src/api/viewer.ts';
import type { CameraState } from '../../src/core/camera.ts';
import { interpolateView } from '../../src/core/smoothing.ts';
import { directTransport } from '../../src/kernel/client.ts';
import { createKernel } from '../../src/kernel/kernel.ts';
import { dataModuleLoader } from '../../src/kernel/module-loader.ts';
import { golf } from './golf.ts';

/** camera-move.js as a script, in a context whose frames and reduced motion the test sets. */
function load(reduced = false) {
  const source = readFileSync(new URL('../../examples/camera-move.js', import.meta.url), 'utf8')
    .replace(/^import .* from '\.\/cinema\.js';\n/m, '')
    .replace(/^export /gm, '');
  const frames = new Map<number, (now: number) => void>();
  let next = 1;
  const context = {
    interpolateView,
    WeakMap,
    Promise,
    Error,
    Math,
    requestAnimationFrame: (step: (now: number) => void) => {
      frames.set(next, step);
      return next++;
    },
    cancelAnimationFrame: (id: number) => frames.delete(id),
    globalThis: { matchMedia: () => ({ matches: reduced }) },
  };
  const { moveCamera, endMove } = runInNewContext(
    `${source}\n({ moveCamera, endMove })`,
    context,
  ) as {
    moveCamera(
      viewer: Viewer,
      destination: () => void,
      options?: { required?: boolean },
    ): Promise<void>;
    endMove(viewer: Viewer): void;
  };
  /** Runs the frames asked for, at `now` ms. */
  const frame = (now: number) => {
    const steps = [...frames.values()];
    frames.clear();
    for (const step of steps) step(now);
  };
  return { moveCamera, endMove, frame, pending: () => frames.size };
}

async function viewer() {
  const renderer = new FakeRenderer();
  const session = new Session(async (s) => {
    s.host = createKernel(golf, 'page', dataModuleLoader);
    return directTransport(s.host);
  }, 'page');
  const v = createViewer({} as HTMLElement, { kernel: 'page' }, { session, port: () => renderer });
  await v.show(golf.Part.cuboid(40, 20, 10), 'block');
  v.camera.setView('front');
  return { viewer: v, renderer };
}

const press: PortInput = {
  type: 'pointerdown',
  id: 1,
  device: 'mouse',
  x: 10,
  y: 10,
  button: 2,
  buttons: 2,
  shiftKey: false,
  ctrlKey: false,
  altKey: false,
  metaKey: false,
};

const close = (a: CameraState, b: CameraState) =>
  [...a.direction, ...a.up, ...a.target, a.height].every(
    (v, i) => Math.abs(v - [...b.direction, ...b.up, ...b.target, b.height][i]) < 1e-9,
  );

test('moveCamera eases to the destination over 500 ms', async () => {
  const { viewer: v } = await viewer();
  const { moveCamera, frame, pending } = load();
  const from = v.getView();
  v.camera.setView('top');
  const top = v.getView();
  v.camera.setState(from);
  const moved = moveCamera(v, () => v.camera.setView('top'));
  assert.ok(close(v.getView(), from), 'the camera starts where it was');
  frame(1000);
  frame(1250);
  const half = v.getView();
  assert.ok(!close(half, from) && !close(half, top), 'halfway, it is between the two');
  frame(1500);
  await moved;
  assert.equal(pending(), 0);
  assert.ok(close(v.getView(), top), 'it ends at the destination');
  v.dispose();
});

test('the user navigating stops the move where it is; required moves reject', async () => {
  const { viewer: v, renderer } = await viewer();
  const { moveCamera, frame, pending } = load();
  const moved = moveCamera(v, () => v.camera.setView('top'));
  frame(1000);
  frame(1200);
  renderer.send(press);
  await moved;
  assert.equal(pending(), 0, 'no more frames after the interruption');

  const required = moveCamera(v, () => v.camera.setView('iso'), { required: true });
  frame(2000);
  renderer.send(press);
  await assert.rejects(required, /Camera move interrupted/);

  // A new move interrupts the one running.
  const first = moveCamera(v, () => v.camera.setView('left'), { required: true });
  const second = moveCamera(v, () => v.camera.setView('right'));
  await assert.rejects(first, /interrupted/);
  frame(3000);
  frame(3600);
  await second;
  const right = v.getView();
  v.camera.setView('right');
  assert.ok(close(v.getView(), right));
  v.dispose();
});

test('under reduced motion the camera jumps to the destination', async () => {
  const { viewer: v } = await viewer();
  const { moveCamera, pending } = load(true);
  await moveCamera(v, () => v.camera.setView('top'));
  assert.equal(pending(), 0);
  const jumped = v.getView();
  v.camera.setView('top');
  assert.ok(close(v.getView(), jumped));
  v.dispose();
});

test('a disposed viewer ends the move', async () => {
  const { viewer: v } = await viewer();
  const { moveCamera, frame } = load();
  const moved = moveCamera(v, () => v.camera.setView('top'), { required: true });
  frame(1000);
  v.dispose();
  frame(1100);
  await assert.rejects(moved, /interrupted/);
});

test('endMove ends the running move at once at its destination', async () => {
  const { viewer: v } = await viewer();
  const { moveCamera, endMove, frame, pending } = load();
  endMove(v);
  v.camera.setView('top');
  const top = v.getView();
  v.camera.setView('front');
  const moved = moveCamera(v, () => v.camera.setView('top'), { required: true });
  frame(1000);
  frame(1100);
  endMove(v);
  await moved;
  assert.equal(pending(), 0, 'no frame is left to go on later');
  assert.ok(close(v.getView(), top), 'the camera is at the destination');
  frame(1200);
  assert.ok(close(v.getView(), top));
  v.dispose();
});
