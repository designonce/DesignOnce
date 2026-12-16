// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { FakeRenderer } from '../../src/api/fake-renderer.ts';
import { groupHex } from '../../src/api/groups.ts';
import { Session } from '../../src/api/session.ts';
import { createViewer, type ViewerHit } from '../../src/api/viewer.ts';
import { directTransport } from '../../src/kernel/client.ts';
import { createKernel } from '../../src/kernel/kernel.ts';
import { dataModuleLoader } from '../../src/kernel/module-loader.ts';
import { golf } from './golf.ts';

async function setup() {
  const renderer = new FakeRenderer();
  const session = new Session(async (s) => {
    s.host = createKernel(golf, 'page', dataModuleLoader);
    return directTransport(s.host);
  }, 'page');
  const viewer = createViewer(
    {} as HTMLElement,
    { kernel: 'page' },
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
      buttons: button < 0 ? 0 : 1 << button,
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
  viewer.selectionGroup = 'green';
  const events: Array<readonly ViewerHit[]> = [];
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
  assert.deepEqual(viewer.hovered?.point.toArray(), [...face.point]);
  assert.deepEqual(viewer.hovered?.normal, face.normal);
  const point = viewer.hovered?.point;
  assert.ok(point);
  point.set(99, 99, 99);
  assert.notDeepEqual(viewer.hovered?.point.toArray(), [99, 99, 99]);
  const eventHit = events[0]?.[0];
  assert.ok(eventHit);
  eventHit.point.set(77, 77, 77);
  if (eventHit.normal) eventHit.normal[0] = 77;
  assert.deepEqual(viewer.hovered?.point.toArray(), [...face.point]);
  assert.deepEqual(viewer.hovered?.normal, face.normal);
  const normal = viewer.hovered?.normal;
  if (normal) normal[0] = 88;
  assert.deepEqual(viewer.hovered?.normal, face.normal);
  assert.deepEqual(renderer.of('setHover').at(-1), [
    { model: face.model, path: face.instance, faceId: face.id },
    groupHex('green'),
  ]);
  assert.equal(renderer.of('setStyles').length, styles, 'hover does not restyle bodies');
  assert.equal(viewer.selection.length, 0);
  viewer.dispose();
});

test('hover and box preview use the active highlight colour, not the selected colour', async () => {
  const { viewer, renderer, move } = await setup();
  viewer.set({ highlightColors: { orange: '#123456' }, selectedColors: { orange: '#abcdef' } });
  move(200, 150);
  renderer.tick(1);
  assert.equal(renderer.of('setHover').at(-1)?.[1], '#123456');
  const pointer = (type: 'pointerdown' | 'pointermove', x: number, y: number) =>
    renderer.send({
      type,
      id: 1,
      device: 'mouse',
      x,
      y,
      button: 0,
      buttons: 1,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
    });
  pointer('pointerdown', 1, 1);
  pointer('pointermove', 399, 299);
  renderer.tick(2);
  assert.equal(renderer.of('setBoxPreview').at(-1)?.[1], '#123456');
  viewer.dispose();
});

test('changing highlight colours redraws an active box without another pointer move', async (t) => {
  t.mock.method(performance, 'now', () => 1000);
  const { viewer, renderer } = await setup();
  const pointer = (type: 'pointerdown' | 'pointermove', x: number, y: number) =>
    renderer.send({
      type,
      id: 1,
      device: 'mouse',
      x,
      y,
      button: 0,
      buttons: 1,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
    });
  pointer('pointerdown', 1, 1);
  pointer('pointermove', 399, 299);
  renderer.tick(1000);
  const before = renderer.of('setBoxPreview').length;
  assert.ok(before > 0);
  viewer.set({ highlightColors: { orange: '#123456' } });
  renderer.tick(1016);
  assert.ok(renderer.of('setBoxPreview').length > before);
  assert.equal(renderer.of('setBoxPreview').at(-1)?.[1], '#123456');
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
    buttons: 2,
    shiftKey: false,
    ctrlKey: false,
    altKey: false,
    metaKey: false,
  });
  move(201, 150, 2);
  renderer.tick(2);
  assert.deepEqual(renderer.of('setHover').at(-1)?.[0], null);
  viewer.dispose();
});

test('pen and reference tool preserve subscribed hover', async () => {
  const { viewer, renderer } = await setup();
  const events: unknown[] = [];
  viewer.on('hover', (event) => events.push(event.hits));
  viewer.referenceTool.on = true;
  renderer.send({
    type: 'pointermove',
    id: 3,
    device: 'pen',
    x: 200,
    y: 150,
    button: -1,
    buttons: 0,
    shiftKey: false,
    ctrlKey: false,
    altKey: false,
    metaKey: false,
  });
  renderer.tick(1);
  assert.equal(events.length, 1);
  assert.ok(viewer.hovered);
  assert.equal(renderer.of('setHover').length, 0);
  viewer.dispose();
});

test('hovered follows the pointer without listeners or a select highlight', async () => {
  const { viewer, renderer, move } = await setup();
  move(200, 150);
  renderer.tick(1);
  assert.ok(viewer.hovered);
  viewer.referenceTool.on = true;
  move(-100, -100);
  renderer.tick(2);
  assert.equal(viewer.hovered, null, 'moving off the model clears a prior select hit');
  move(200, 150);
  renderer.tick(3);
  assert.ok(
    viewer.hovered,
    'the reference tool still reports the hovered hit without a subscriber',
  );
  assert.equal(renderer.of('setHover').at(-1)?.[0], null);
  viewer.dispose();
});

test('reference tool hides hover', async () => {
  const { viewer, renderer, move } = await setup();
  move(200, 150);
  renderer.tick(1);
  assert.ok(viewer.hovered);
  viewer.referenceTool.on = true;
  assert.ok(viewer.hovered, 'the public hit is independent of the highlight');
  assert.deepEqual(renderer.of('setHover').at(-1), [null, groupHex('orange')]);
  viewer.dispose();
});

test('a section handle drag clears the hover, and the release hovers what is under the pointer', async () => {
  const { viewer, renderer, move } = await setup();
  const press = (type: 'pointerdown' | 'pointerup', x: number, y: number) =>
    renderer.send({
      type,
      id: 1,
      device: 'mouse',
      x,
      y,
      button: 0,
      buttons: type === 'pointerdown' ? 1 : 0,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
    });
  const hovered = () => renderer.of('setHover').at(-1)?.[0];
  move(200, 150);
  renderer.tick(1);
  assert.ok(hovered());
  renderer.handleClaim = { id: 'section:0', kind: 'section', index: 0 };
  press('pointerdown', 200, 150);
  assert.equal(hovered(), null);
  move(205, 152, 0);
  renderer.tick(2);
  assert.equal(hovered(), null, 'nothing is hovered while the handle moves');
  press('pointerup', 200, 150);
  renderer.tick(3);
  assert.ok(hovered(), 'the release hovers again without another move');
  viewer.dispose();
});

test('hover returns after releasing a reference gizmo drag', async () => {
  const { viewer, renderer, move } = await setup();
  move(200, 150);
  renderer.tick(1);
  assert.ok(viewer.hovered);
  viewer.referenceTool.on = true;
  renderer.handleClaim = { id: 'reference-gizmo', kind: 'reference-gizmo', index: 0 };
  renderer.send({
    type: 'pointerdown',
    id: 1,
    device: 'mouse',
    x: 200,
    y: 150,
    button: 0,
    buttons: 1,
    shiftKey: false,
    ctrlKey: false,
    altKey: false,
    metaKey: false,
  });
  const camera = viewer.camera.toJSON();
  move(220, 160, 0);
  renderer.send({
    type: 'pointerup',
    id: 1,
    device: 'mouse',
    x: 220,
    y: 160,
    button: 0,
    buttons: 0,
    shiftKey: false,
    ctrlKey: false,
    altKey: false,
    metaKey: false,
  });
  assert.equal(renderer.of('beginHandle').length, 1);
  assert.equal(renderer.of('endHandle').length, 1);
  assert.deepEqual(viewer.camera.toJSON(), camera, 'gizmo motion must not orbit the camera');
  viewer.referenceTool.on = false;
  move(200, 150);
  renderer.tick(2);
  assert.ok(viewer.hovered, 'the release must clear the recorded press');
  viewer.dispose();
});
