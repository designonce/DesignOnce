// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { FakeRenderer } from '../../src/api/fake-renderer.ts';
import { groupHex } from '../../src/api/groups.ts';
import { Instance, Model } from '../../src/api/model.ts';
import type { InstanceStyle } from '../../src/api/port.ts';
import { Session } from '../../src/api/session.ts';
import { createViewer } from '../../src/api/viewer.ts';
import { look } from '../../src/core/look.ts';
import { directTransport } from '../../src/kernel/client.ts';
import { createKernel } from '../../src/kernel/kernel.ts';
import { dataModuleLoader } from '../../src/kernel/module-loader.ts';
import { golf } from './golf.ts';

function make() {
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
  const last = (path: string) =>
    renderer
      .of('setStyles')
      .flatMap((c) => c[2] as InstanceStyle[])
      .filter((r) => r.path === path)
      .at(-1);
  return { viewer, renderer, last };
}

function click(renderer: FakeRenderer) {
  renderer.send({ type: 'click', x: 200, y: 150, clientX: 200, clientY: 150 });
}

test('select replaces all groups by default and add targets a group without changing active group', async () => {
  const { viewer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'a');
  const a = viewer.shown.find('a') as Instance;
  viewer.select(a.faces(a.faceIds[0]));
  viewer.select(a.faces(a.faceIds[1]), { group: 'green', add: true });
  assert.equal(viewer.selectionGroup, 'orange');
  assert.deepEqual(
    viewer.selectionGroups.map((g) => g.selection.length),
    [1, 1, 0],
  );
  viewer.select(a.faces(a.faceIds[2]));
  assert.deepEqual(
    viewer.selectionGroups.map((g) => g.selection.length),
    [1, 0, 0],
  );
  viewer.select([], { add: true });
  assert.deepEqual(
    viewer.selectionGroups.map((g) => g.selection.length),
    [0, 0, 0],
  );
  viewer.dispose();
});

test('click selects into the current group', async () => {
  const { viewer, renderer, last } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'a');
  const a = viewer.shown.find('a') as Instance;
  viewer.selectionGroup = 'green';
  click(renderer);
  const face = viewer.selection[0];
  assert.equal(viewer.selectionGroupOf(face), 'green');
  await Promise.resolve();
  assert.equal(
    last(a.path)?.faces.find((f) => f.id === (face as { ids: string[] }).ids[0])?.style.color,
    groupHex('green'),
  );
  viewer.dispose();
});

test('groupOf prefers the current group across every face in a selection', async () => {
  const { viewer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'a');
  const a = viewer.shown.find('a') as Instance;
  const [first, second] = a.faceIds;
  viewer.select(a.faces(first));
  viewer.selectionGroup = 'green';
  viewer.select(a.faces(second), { add: true });
  assert.equal(viewer.selectionGroupOf(a.faces([first, second])), 'green');
  viewer.selectionGroup = 'blue';
  assert.equal(viewer.selectionGroupOf(a.faces([first, second])), 'orange');
  viewer.dispose();
});

test('removing a model clears only its selection and notifies listeners', async () => {
  const { viewer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'a');
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'b', { model: 'other' });
  const a = viewer.shown.find('a') as Instance;
  const b = viewer.models.find((model) => model.name === 'other')?.find('b') as Instance;
  viewer.select(a.faces(a.faceIds[0]));
  viewer.selectionGroup = 'green';
  viewer.select(b.faces(b.faceIds[0]), { add: true });
  const changes: unknown[] = [];
  viewer.on('selectionchange', (event) => changes.push(event));
  await viewer.removeModel('shown');
  assert.equal(changes.length, 1);
  assert.deepEqual(
    viewer.selectionGroups.filter((g) => g.selection.length).map((group) => group.colour),
    ['green'],
  );
  assert.equal(viewer.selection.length, 1);
  assert.equal(viewer.selectionGroupOf(b.faces(b.faceIds[0])), 'green');
  await viewer.removeModel('other');
  assert.equal(changes.length, 2);
  assert.deepEqual(viewer.selection, []);
  assert.deepEqual(
    viewer.selectionGroups.map((g) => g.selection.length),
    [0, 0, 0],
  );
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'a');
  assert.deepEqual(viewer.selection, [], 'reusing the name does not restore stale selections');
  viewer.dispose();
});

test('plain click replaces only the current group', async () => {
  const { viewer, renderer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'a');
  const a = viewer.shown.find('a') as Instance;
  viewer.select(a.faces(a.faceIds[0]));
  viewer.selectionGroup = 'green';
  click(renderer);
  assert.equal(viewer.selectionGroupOf(a.faces(a.faceIds[0])), 'orange');
  assert.equal(viewer.selectionGroups.length, 3);
  assert.equal(viewer.selectionGroups.find((g) => g.colour === 'green')?.selection.length, 1);
  viewer.dispose();
});

test('groups return models and instances selected by page code', async () => {
  const { viewer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'a');
  const model = viewer.shown;
  const node = model.find('a') as Instance;
  viewer.select(model);
  viewer.selectionGroup = 'green';
  viewer.select(node, { add: true });
  assert.ok(viewer.selectionGroups[0].selection[0] instanceof Model);
  assert.equal((viewer.selectionGroups[0].selection[0] as Model).name, model.name);
  assert.ok(viewer.selectionGroups[1].selection[0] instanceof Instance);
  assert.equal((viewer.selectionGroups[1].selection[0] as Instance).path, node.path);
  viewer.dispose();
});

test('empty select clears all groups but nonempty select replaces every group', async () => {
  const { viewer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'a');
  const a = viewer.shown.find('a') as Instance;
  viewer.select(a.faces(a.faceIds[0]));
  viewer.selectionGroup = 'green';
  viewer.select(a.faces(a.faceIds[1]), { add: true });
  viewer.select(a.faces(a.faceIds[2]));
  assert.deepEqual(
    viewer.selectionGroups
      .filter((g) => g.selection.length)
      .map((g) => [g.colour, (g.selection[0] as { ids: string[] }).ids]),
    [['green', [a.faceIds[2]]]],
  );
  viewer.select(null);
  assert.deepEqual(
    viewer.selectionGroups.map((g) => g.selection.length),
    [0, 0, 0],
  );
  viewer.select(a.faces(a.faceIds[0]));
  viewer.selectionGroup = 'blue';
  viewer.select(a.faces(a.faceIds[1]));
  viewer.select([]);
  assert.deepEqual(
    viewer.selectionGroups.map((g) => g.selection.length),
    [0, 0, 0],
  );
  assert.deepEqual(viewer.selection, []);
  viewer.dispose();
});

test('tour selection replaces prior groups and stopping clears every group', async () => {
  const { viewer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'a');
  const a = viewer.shown.find('a') as Instance;
  viewer.select(a.faces(a.faceIds[0]));
  viewer.selectionGroup = 'green';
  const tour = viewer.addTour([{ select: [a.faces(a.faceIds[1])] }], { panel: false });
  tour.go(0);
  assert.deepEqual(
    viewer.selectionGroups.filter((g) => g.selection.length).map((g) => g.colour),
    ['green'],
  );
  tour.stop();
  assert.deepEqual(
    viewer.selectionGroups.map((g) => g.selection.length),
    [0, 0, 0],
  );
  viewer.dispose();
});

test('Shift-click removes a face only from the current group', async () => {
  const { viewer, renderer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'a');
  const a = viewer.shown.find('a') as Instance;
  click(renderer);
  const face = viewer.selection[0] as { ids: string[] };
  viewer.selectionGroup = 'green';
  click(renderer);
  assert.deepEqual(
    viewer.selectionGroups.filter((g) => g.selection.length).map((g) => g.colour),
    ['orange', 'green'],
  );
  renderer.send({ type: 'click', x: 200, y: 150, clientX: 200, clientY: 150, shiftKey: true });
  assert.deepEqual(
    viewer.selectionGroups.filter((g) => g.selection.length).map((g) => g.colour),
    ['orange'],
  );
  assert.equal(viewer.selectionGroupOf(a.faces(face.ids[0])), 'orange');
  viewer.dispose();
});

test('edges of a selected face take its colour and width', async () => {
  const { viewer, renderer, last } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'box');
  const box = viewer.shown.find('box') as Instance;
  const face = box.faceIds[0];
  const changes = renderer.of('applyChanges');
  const body = changes
    .flatMap((c) => c[0] as Array<{ faces: Array<{ id: string; edges?: string[] }> }>)
    .find((c) => c.faces.some((f) => f.id === face));
  const ids = body?.faces.find((f) => f.id === face)?.edges;
  assert.equal(ids?.length, 4);
  viewer.select(box.faces(face));
  await Promise.resolve();
  assert.deepEqual(
    last(box.path)?.edges.find((g) => g.color === groupHex('orange')),
    {
      ids,
      color: groupHex('orange'),
      width: look.highlightWidth,
    },
  );
  assert.equal(last(box.path)?.edge.color, look.edge);
  viewer.dispose();
});

test('shared edges use the current group, otherwise the face added last', async () => {
  const { viewer, renderer, last } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'box');
  const box = viewer.shown.find('box') as Instance;
  const body = renderer
    .of('applyChanges')
    .flatMap((c) => c[0] as Array<{ faces: Array<{ id: string; edges?: string[] }> }>)
    .find((c) => c.faces.length >= 2);
  assert.ok(body);
  const first = body.faces[0];
  const second = body.faces.find(
    (f) => f.id !== first.id && f.edges?.some((edge) => first.edges?.includes(edge)),
  );
  assert.ok(second);
  const shared = first.edges?.find((edge) => second.edges?.includes(edge));
  assert.ok(shared);
  viewer.select(box.faces(first.id));
  viewer.selectionGroup = 'green';
  viewer.select(box.faces(second.id), { add: true });
  await Promise.resolve();
  assert.ok(
    last(box.path)
      ?.edges.find((g) => g.color === groupHex('green'))
      ?.ids.includes(shared),
  );
  viewer.selectionGroup = 'blue';
  await Promise.resolve();
  assert.ok(
    last(box.path)
      ?.edges.find((g) => g.color === groupHex('green'))
      ?.ids.includes(shared),
  );
  viewer.selectionGroup = 'orange';
  await Promise.resolve();
  assert.ok(
    last(box.path)
      ?.edges.find((g) => g.color === groupHex('orange'))
      ?.ids.includes(shared),
  );
  viewer.dispose();
});

test('groups survive a model change and drop missing faces', async () => {
  const { viewer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'a');
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'b');
  const a = viewer.shown.find('a') as Instance;
  const b = viewer.shown.find('b') as Instance;
  const lost = a.faceIds.at(-1) as string;
  viewer.select(a.faces(lost));
  viewer.selectionGroup = 'green';
  viewer.select(b.faces(b.faceIds[0]), { add: true });
  await viewer.show(golf.Part.cylinder(4, 10), 'a');
  assert.equal(viewer.selectionGroup, 'green');
  assert.equal(viewer.selectionGroupOf(b.faces(b.faceIds[0])), 'green');
  assert.deepEqual(
    viewer.selectionGroups.filter((g) => g.selection.length).map((g) => g.colour),
    ['green'],
  );
  assert.equal(viewer.selectionGroupOf(a.faces(lost)), undefined);
  viewer.dispose();
});
