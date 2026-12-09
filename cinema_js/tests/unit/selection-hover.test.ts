// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { FakeRenderer } from '../../src/api/fake-renderer.ts';
import { groupHex } from '../../src/api/groups.ts';
import { Session } from '../../src/api/session.ts';
import { createViewer } from '../../src/api/viewer.ts';
import { directTransport } from '../../src/kernel/client.ts';
import { createKernel } from '../../src/kernel/kernel.ts';
import { dataModuleLoader } from '../../src/kernel/module-loader.ts';
import { golf } from './golf.ts';

async function setup(scheme: 'select' | 'default' = 'select') {
  const renderer = new FakeRenderer();
  const session = new Session(async (s) => {
    s.host = createKernel(golf, 'page', dataModuleLoader);
    return directTransport(s.host);
  }, 'page');
  const viewer = createViewer(
    {} as HTMLElement,
    { kernel: 'page', scheme },
    { session, port: () => renderer },
  );
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'part');
  viewer.camera.setView('top');
  viewer.camera.fit();
  const move = (x: number, y: number, button = -1) =>
    renderer.send({
      type: 'pointermove',
      id: 1,
      device: 'mouse',
      x,
      y,
      button,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
    });
  return { viewer, renderer, move };
}

test('hover shows the face under the cursor', async () => {
  const { viewer, renderer, move } = await setup();
  const camera = renderer.camera;
  assert.ok(camera);
  const face = renderer.pickAt(camera, 200, 150).find((hit) => hit.kind === 'face');
  assert.ok(face);
  viewer.group = 'green';
  const events: unknown[] = [];
  viewer.on('hover', ({ hits }) => events.push(hits));
  const original = renderer.pickAt.bind(renderer);
  let picks = 0;
  renderer.pickAt = (...args) => {
    picks++;
    return original(...args);
  };
  const styles = renderer.of('setStyles').length;
  move(198, 150);
  move(200, 150);
  assert.equal(picks, 0, 'moves are picked on a frame');
  renderer.tick(1);
  assert.equal(picks, 1, 'the event and the face share one pick');
  assert.equal(events.length, 1);
  assert.deepEqual(viewer.hovered, {
    model: face.model,
    path: face.instance,
    entity: face.id,
    group: 'green',
  });
  assert.deepEqual(renderer.of('setHover').at(-1), [
    { model: face.model, path: face.instance, faceId: face.id },
    groupHex('green'),
  ]);
  assert.equal(renderer.of('setStyles').length, styles, 'hover does not restyle bodies');
  assert.equal(viewer.selection.length, 0);
  viewer.dispose();
});

test('hover clears when the pointer leaves the canvas', async () => {
  const { viewer, renderer, move } = await setup();
  move(200, 150);
  renderer.tick(1);
  assert.ok(viewer.hovered);
  renderer.send({ type: 'pointerleave' });
  assert.equal(viewer.hovered, null);
  viewer.dispose();
});

test('hover clears off the model', async () => {
  const { viewer, renderer, move } = await setup();
  move(200, 150);
  renderer.tick(1);
  assert.ok(viewer.hovered);
  move(-100, -100);
  renderer.tick(2);
  assert.equal(viewer.hovered, null);
  assert.deepEqual(renderer.of('setHover').at(-1), [null, groupHex('orange')]);
  viewer.dispose();
});

test('no hover while a button is down', async () => {
  const { viewer, renderer, move } = await setup();
  move(200, 150);
  renderer.tick(1);
  assert.ok(viewer.hovered);
  renderer.send({
    type: 'pointerdown',
    id: 1,
    device: 'mouse',
    x: 200,
    y: 150,
    button: 2,
    shiftKey: false,
    ctrlKey: false,
    altKey: false,
    metaKey: false,
  });
  move(201, 150, 2);
  renderer.tick(2);
  assert.equal(viewer.hovered, null);
  viewer.dispose();
});

test('no hover outside select', async () => {
  const { viewer, renderer, move } = await setup('default');
  move(200, 150);
  renderer.tick(1);
  assert.equal(viewer.hovered, null);
  assert.equal(renderer.of('setHover').length, 0);
  viewer.dispose();
});

test('reference tool hides hover', async () => {
  const { viewer, renderer, move } = await setup();
  move(200, 150);
  renderer.tick(1);
  assert.ok(viewer.hovered);
  viewer.referenceTool.on = true;
  assert.equal(viewer.hovered, null, 'turning on the tool clears hover without moving');
  assert.deepEqual(renderer.of('setHover').at(-1), [null, groupHex('orange')]);
  viewer.dispose();
});

test('hover returns after releasing a reference gizmo drag', async () => {
  const { viewer, renderer, move } = await setup();
  move(200, 150);
  renderer.tick(1);
  assert.ok(viewer.hovered);
  viewer.referenceTool.on = true;
  renderer.send({
    type: 'pointerdown',
    id: 1,
    device: 'mouse',
    x: 200,
    y: 150,
    button: 0,
    shiftKey: false,
    ctrlKey: false,
    altKey: false,
    metaKey: false,
  });
  const camera = viewer.camera.toJSON();
  renderer.draggingReference = true;
  move(220, 160, 0);
  renderer.send({
    type: 'pointerup',
    id: 1,
    device: 'mouse',
    x: 220,
    y: 160,
    button: 0,
    shiftKey: false,
    ctrlKey: false,
    altKey: false,
    metaKey: false,
  });
  renderer.draggingReference = false;
  assert.deepEqual(viewer.camera.toJSON(), camera, 'gizmo motion must not orbit the camera');
  viewer.referenceTool.on = false;
  move(200, 150);
  renderer.tick(2);
  assert.ok(viewer.hovered, 'the release must clear the recorded press');
  viewer.dispose();
});
