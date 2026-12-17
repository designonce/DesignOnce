// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { FakeRenderer } from '../../src/api/fake-renderer.ts';
import type { InstanceStyle } from '../../src/api/port.ts';
import { Session } from '../../src/api/session.ts';
import { createViewer } from '../../src/api/viewer.ts';
import { directTransport } from '../../src/kernel/client.ts';
import { createKernel } from '../../src/kernel/kernel.ts';
import { dataModuleLoader } from '../../src/kernel/module-loader.ts';
import { golf } from './golf.ts';

test('named display layers leave authored styles and visibility untouched and restore on clear', async () => {
  const port = new FakeRenderer();
  const session = new Session(async (s) => {
    s.host = createKernel(golf, 'page', dataModuleLoader);
    return directTransport(s.host);
  }, 'page');
  const viewer = createViewer({} as HTMLElement, { kernel: 'page' }, { session, port: () => port });
  await viewer.show(golf.Part.cuboid(2, 2, 2), 'plate');
  const model = viewer.shownModel;
  const leaf = model.children[0];
  const row = () => (port.of('setStyles').at(-1)?.[2] as InstanceStyle[])[0];
  const original = row().face.color;
  let visibilityEvents = 0;
  viewer.on('modelvisibilitychange', () => visibilityEvents++);
  viewer.setDisplayLayer('preview', [
    {
      target: leaf,
      style: {
        color: '#ff0000',
        outline: '#00ff00',
        outlineDepth: 'front',
        faceOpacity: 0.25,
        edgeOpacity: 0,
        hidden: false,
      },
    },
  ]);
  assert.equal(row().face.color, '#ff0000');
  assert.equal(row().render.outline, '#00ff00');
  assert.equal(row().render.outlineDepth, 'front');
  assert.equal(port.of('setDisplayLayer').at(-1)?.[2], true, 'capture is enabled by default');
  viewer.setDisplayLayer(
    'highlight',
    [{ target: leaf, style: { outline: '#0000ff', outlineDepth: 'normal' } }],
    {
      capture: false,
    },
  );
  assert.equal(row().render.outline, '#0000ff');
  assert.equal(row().render.outlineDepth, 'normal');
  assert.equal(port.of('setDisplayLayer').at(-1)?.[2], false);
  viewer.setDisplayLayer('highlight', null);
  assert.equal(row().render.outline, '#00ff00');
  assert.equal(row().render.outlineDepth, 'front');
  assert.equal(row().face.opacity, 0.25);
  assert.equal(row().edge.visible, false);
  assert.equal(leaf.hidden, false);
  assert.equal(visibilityEvents, 0);
  viewer.setDisplayLayer('preview', [{ target: model, style: { hidden: true } }]);
  assert.equal(row().face.visible, false);
  viewer.setDisplayLayer('preview', null);
  assert.equal(row().face.visible, true);
  assert.equal(row().face.color, original);
  assert.equal(row().edge.visible, true);
  assert.equal(visibilityEvents, 0);
  viewer.setDisplayLayer('first', [{ target: model, style: { hidden: true } }]);
  viewer.setDisplayLayer('second', [{ target: leaf, style: { color: '#008800' } }]);
  assert.equal(row().face.color, '#008800');
  assert.equal(row().face.visible, false, 'a later colour does not clear an earlier hidden layer');
  viewer.setDisplayLayer('second', null);
  assert.equal(row().face.visible, false, 'clearing one name keeps the other layer');
  viewer.setDisplayLayer('second', [{ target: leaf, style: { hidden: false, color: undefined } }]);
  assert.equal(row().face.visible, false, 'a later explicit false cannot undo a hide');
  viewer.setDisplayLayer('second', null);
  viewer.setDisplayLayer('first', null);
  assert.equal(row().face.visible, true);
  leaf.hidden = true;
  await Promise.resolve();
  viewer.setDisplayLayer('first', [{ target: leaf, style: { hidden: false } }]);
  assert.equal(row().face.visible, false, 'a layer cannot unhide authored visibility');
  viewer.setDisplayLayer('first', null);
  assert.equal(leaf.hidden, true);
  assert.equal(visibilityEvents, 1, 'only the authored hide emits');
  await model.remove();
  assert.throws(() => viewer.setDisplayLayer('preview', [{ target: leaf, style: {} }]));
  viewer.dispose();
  assert.throws(() => viewer.setDisplayLayer('preview', null), { code: 'NotFound' });
  assert.throws(() => viewer.setRevisionRegion('added', false), { code: 'NotFound' });
});

test('reapplying a display layer does not restart an authored position transition', async () => {
  const port = new FakeRenderer();
  const session = new Session(async (s) => {
    s.host = createKernel(golf, 'page', dataModuleLoader);
    return directTransport(s.host);
  }, 'page');
  const viewer = createViewer({} as HTMLElement, { kernel: 'page' }, { session, port: () => port });
  const model = await viewer.show(golf.Part.cuboid(2, 2, 2), 'plate');
  model.style({ position: [0, 0, 5], duration: 500 });
  await Promise.resolve();
  const last = () => (port.of('setStyles').at(-1)?.[2] as InstanceStyle[])[0];
  assert.equal(last().duration, 500);
  viewer.setDisplayLayer('preview', [{ target: model, style: { color: '#aabbcc' } }]);
  assert.equal(last().duration, 0);
  assert.equal(last().face.color, '#aabbcc');
  viewer.dispose();
});

test('removed models leave no display rows for a later model with the same name', async () => {
  const port = new FakeRenderer();
  const session = new Session(async (s) => {
    s.host = createKernel(golf, 'page', dataModuleLoader);
    return directTransport(s.host);
  }, 'page');
  const viewer = createViewer({} as HTMLElement, { kernel: 'page' }, { session, port: () => port });
  const first = await viewer.show(golf.Part.cuboid(2, 2, 2), 'plate');
  viewer.setDisplayLayer('page', [{ target: first, style: { color: '#ff0000', hidden: true } }]);
  viewer.setDisplayLayer('move', [
    {
      target: first,
      style: { transform: [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 100, 0, 0, 1] },
    },
  ]);
  await first.remove();
  assert.deepEqual(port.of('dropDisplayLayerRows').at(-1), [first.name]);
  const second = await viewer.show(golf.Part.cuboid(2, 2, 2), 'plate');
  assert.equal(second.name, first.name);
  const row = (port.of('setStyles').at(-1)?.[2] as InstanceStyle[])[0];
  assert.notEqual(row.face.color, '#ff0000');
  assert.equal(row.face.visible, true);
  assert.ok(
    (second.bounds()?.min[0] ?? Infinity) < 10,
    'old move rows do not affect a reused name',
  );
  viewer.dispose();
});

test('stored visibility changes emit once per change, including without references', async () => {
  const port = new FakeRenderer();
  const session = new Session(async (s) => {
    s.host = createKernel(golf, 'page', dataModuleLoader);
    return directTransport(s.host);
  }, 'page');
  const viewer = createViewer({} as HTMLElement, { kernel: 'page' }, { session, port: () => port });
  const model = await viewer.show(golf.Part.cuboid(2, 2, 2), 'plate');
  const node = model.children[0];
  const events: Array<{ paths: readonly string[]; revision: number }> = [];
  viewer.on('modelvisibilitychange', ({ paths, revision }) => events.push({ paths, revision }));
  node.hidden = true;
  node.hidden = true;
  node.hidden = false;
  node.shown = true;
  node.shown = true;
  model.hidden = true;
  model.hidden = true;
  model.shown = true;
  assert.deepEqual(
    events.map((event) => event.paths),
    [[node.path], [node.path], [node.path], [''], ['']],
  );
  assert.deepEqual(
    events.map((event) => event.revision),
    [1, 2, 3, 4, 5],
  );
  viewer.setDisplayLayer('mask', [{ target: model, style: { hidden: true } }]);
  viewer.setDisplayLayer('mask', null);
  assert.equal(events.length, 5);
  model.hidden = false;
  model.shown = false;
  node.shown = false;
  const face = node as import('../../src/api/model.ts').Instance;
  const reference = viewer.addReference({
    kind: 'point',
    model,
    at: [0, 0, 0],
    on: { path: face.path, id: face.faceIds[0] },
  });
  const before = events.length;
  model.style({ visible: false });
  assert.equal(events.length, before + 1, 'a reference-only change emits');
  assert.deepEqual(events.at(-1)?.paths, ['']);
  reference.remove();
  viewer.dispose();
});

test('a display layer transform moves the instance in world space until the layer clears', async () => {
  const port = new FakeRenderer();
  const session = new Session(async (s) => {
    s.host = createKernel(golf, 'page', dataModuleLoader);
    return directTransport(s.host);
  }, 'page');
  const viewer = createViewer({} as HTMLElement, { kernel: 'page' }, { session, port: () => port });
  await viewer.show(golf.Part.cuboid(2, 2, 2), 'plate');
  const model = viewer.shownModel;
  const row = () => (port.of('setStyles').at(-1)?.[2] as InstanceStyle[])[0];
  const placed = row().matrix;
  // A quarter turn about Z, then 10 mm along X: the world move is applied after the placement.
  const turn = [0, 1, 0, 0, -1, 0, 0, 0, 0, 0, 1, 0, 10, 0, 0, 1];
  viewer.setDisplayLayer('frame', [{ target: model, style: { transform: turn } }]);
  const moved = row().matrix;
  const point = (m: readonly number[], [x, y, z]: number[]) =>
    [0, 1, 2].map((i) => m[i] * x + m[4 + i] * y + m[8 + i] * z + m[12 + i]);
  const local = [1, 0, 0];
  const [wx, wy, wz] = point(placed, local);
  assert.deepEqual(point(moved, local), point(turn, [wx, wy, wz]));
  assert.equal(row().face.visible, true, 'a transform alone changes nothing else');
  const step = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 20, 0, 1];
  viewer.setDisplayLayer('later', [{ target: model, style: { transform: step } }]);
  viewer.setDisplayLayer('frame', [{ target: model, style: { color: '#abcdef' } }]);
  viewer.setDisplayLayer('frame', [{ target: model, style: { transform: turn } }]);
  assert.deepEqual(point(row().matrix, local), point(step, point(turn, [wx, wy, wz])));
  viewer.setDisplayLayer('later', null);
  assert.throws(
    () => viewer.setDisplayLayer('frame', [{ target: model, style: { transform: [1, 2, 3] } }]),
    /finite rigid 4×4 placement/,
  );
  for (const transform of [
    [1, 0, 0, 0, 0, 2, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1], // scale
    [1, 0, 0, 0, 0.1, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1], // shear
    [-1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1], // reflection
    [1, 0, 0, 0.1, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1], // perspective
    [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, Infinity, 0, 0, 1],
  ])
    assert.throws(
      () => viewer.setDisplayLayer('frame', [{ target: model, style: { transform } }]),
      /finite rigid 4×4 placement/,
    );
  viewer.setDisplayLayer('frame', null);
  assert.deepEqual(row().matrix, placed);
});
