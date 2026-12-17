// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { FakeRenderer } from '../../src/api/fake-renderer.ts';
import { Model } from '../../src/api/model.ts';
import type { InstanceStyle } from '../../src/api/port.ts';
import { Session } from '../../src/api/session.ts';
import { createViewer } from '../../src/api/viewer.ts';
import { look } from '../../src/core/look.ts';
import { directTransport } from '../../src/kernel/client.ts';
import { createKernel } from '../../src/kernel/kernel.ts';
import { dataModuleLoader } from '../../src/kernel/module-loader.ts';
import { golf } from './golf.ts';

function setup() {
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
  return { viewer, renderer, session };
}

function lastStyle(renderer: FakeRenderer, path: string): InstanceStyle {
  const calls = renderer.of('setStyles');
  for (const [, , rows] of calls.reverse()) {
    const row = (rows as InstanceStyle[]).find((item) => item.path === path);
    if (row) return row;
  }
  throw new Error(`no style for ${path}`);
}

test('tree defaults on; native groups retain distinct occurrence paths', async () => {
  const { viewer, renderer } = setup();
  assert.equal(viewer.assemblyTree, true);
  await viewer.show(golf.Part.cuboid(2, 2, 2), 'bolt', {
    group: 'fasteners',
    at: [golf.Location.translation(0, 0, 0), golf.Location.translation(4, 0, 0)],
  });
  const [root] = viewer.tree.rows;
  assert.equal(root.name, 'shown');
  assert.equal(root.count, 2);
  assert.equal(root.children.length, 1);
  assert.equal(root.children[0].name, 'fasteners');
  assert.equal(root.children[0].count, 2);
  const [first, second] = root.children[0].children[0].children;
  assert.notEqual(first.target.path, second.target.path);
  assert.equal(first.name, second.name);
  assert.deepEqual(first.target, {
    model: viewer.shownModel.name,
    path: viewer.shownModel.children[0].children[0].children[0].path,
  });
  viewer.tree.hide(first.target, true);
  assert.equal(viewer.shownModel.node(first.target.path as string).hidden, true);
  await Promise.resolve();
  assert.equal(lastStyle(renderer, first.target.path as string).face.visible, false);
  assert.equal(lastStyle(renderer, second.target.path as string).face.visible, true);
  viewer.dispose();
});

test('a hovered tree row outlines its part in orange over everything', async () => {
  const { viewer, renderer } = setup();
  await viewer.show(golf.Part.cuboid(2, 2, 2), 'plate');
  const leaf = viewer.tree.rows[0].children[0];
  // The tree's DOM calls this when the pointer enters a row.
  const preview = (viewer as unknown as { previewTree: (target: unknown) => void }).previewTree;
  preview(leaf.target);
  await Promise.resolve();
  assert.equal(lastStyle(renderer, leaf.target.path as string).render.outline, look.highlight);
  assert.equal(lastStyle(renderer, leaf.target.path as string).render.outlineDepth, 'front');
  assert.equal(renderer.of('setDisplayLayer').at(-1)?.[0], 'tree-highlight');
  preview(null);
  await Promise.resolve();
  const cleared = renderer.of('setDisplayLayer').at(-1);
  assert.equal(cleared?.[0], 'tree-highlight');
  assert.equal(((cleared?.[1] as unknown[] | null) ?? []).length, 0);
  viewer.dispose();
});

test('tree hides compose with authored visibility and do not modify face groups', async () => {
  const { viewer, renderer } = setup();
  await viewer.show(golf.Part.cuboid(2, 2, 2), 'plate');
  const root = viewer.tree.rows[0];
  const leaf = root.children[0];
  let changes = 0;
  viewer.on('treechange', () => {
    changes++;
  });
  viewer.tree.select(leaf.target);
  await Promise.resolve();
  assert.equal(viewer.selection.length, 0);
  assert.equal(lastStyle(renderer, leaf.target.path as string).render.outline, look.highlight);
  assert.equal(lastStyle(renderer, leaf.target.path as string).render.outlineDepth, 'front');
  assert.equal(renderer.of('setDisplayLayer').at(-1)?.[0], 'tree-highlight');
  assert.equal(renderer.of('setDisplayLayer').at(-1)?.[2], false);
  viewer.tree.hide(root.target, true);
  await Promise.resolve();
  assert.equal(viewer.tree.rows[0].children[0].effectiveHidden, true);
  assert.equal(viewer.tree.rows[0].children[0].hidden, false);
  assert.equal(lastStyle(renderer, leaf.target.path as string).pickable, false);
  viewer.shownModel.style({ visible: false });
  viewer.tree.hide(root.target, false);
  assert.equal(viewer.tree.rows[0].children[0].effectiveHidden, true);
  await Promise.resolve();
  assert.equal(lastStyle(renderer, leaf.target.path as string).face.visible, false);
  viewer.shownModel.style({ visible: true });
  assert.equal(viewer.tree.rows[0].children[0].effectiveHidden, false);
  await Promise.resolve();
  assert.equal(lastStyle(renderer, leaf.target.path as string).face.visible, true);
  viewer.tree.select(null);
  assert.equal(changes, 4);
  viewer.dispose();
});

test('a tree layer leaves the face selection outline in place', async () => {
  const { viewer, renderer } = setup();
  await viewer.show(golf.Part.cuboid(2, 2, 2), 'plate');
  const instance = viewer.shownModel.find('plate');
  assert.ok(instance);
  viewer.select(instance);
  await Promise.resolve();
  const outline = lastStyle(renderer, instance.path).render.outline;
  viewer.tree.select({ model: viewer.shownModel.name, path: instance.path });
  await Promise.resolve();
  assert.equal(lastStyle(renderer, instance.path).render.outline, outline);
  viewer.dispose();
});

test('tree target and hides are private to each viewer of a shared session', async () => {
  const { viewer: first, session } = setup();
  const other = createViewer(
    {} as HTMLElement,
    { kernel: 'page' },
    { session, port: () => new FakeRenderer() },
  );
  await first.show(golf.Part.cuboid(2, 2, 2), 'plate');
  other.add(first.shownModel);
  first.tree.hide(first.tree.rows[0].target, true);
  first.tree.select(first.tree.rows[0].target);
  assert.deepEqual(other.tree.state, { selected: null, selection: [], hidden: [] });
  assert.equal(other.tree.rows[0].effectiveHidden, false);
  await first.shownModel.remove();
  assert.deepEqual(first.tree.state, { selected: null, selection: [], hidden: [] });
  other.dispose();
  first.dispose();
});

test('report overlays are under a heading and keep distinct model targets', async () => {
  const { viewer, session } = setup();
  await viewer.show(golf.Part.cuboid(2, 2, 2), 'plate');
  session.accept({ v: 1, kind: 'tree', payload: { model: 'overlay', nodes: [] } });
  viewer.add(new Model(viewer, 'overlay'));
  viewer.tree.setModelInfo('overlay', { label: 'Removed volume', report: 'comparison' });
  assert.equal(viewer.tree.rows[0].target.model, 'shown');
  const reports = viewer.tree.rows[1];
  assert.equal(reports.name, 'Reports');
  assert.equal(reports.target.model, '');
  assert.deepEqual(reports.children[0].target, { model: 'overlay' });
  viewer.dispose();
});

test('unlisted models have no rows and are never tree targets', async () => {
  const { viewer, session } = setup();
  await viewer.show(golf.Part.cuboid(2, 2, 2), 'plate');
  session.accept({ v: 1, kind: 'tree', payload: { model: 'helper', nodes: [] } });
  viewer.add(new Model(viewer, 'helper'));
  viewer.tree.select({ model: 'helper' });
  viewer.tree.hide({ model: 'helper' }, true);
  assert.deepEqual(viewer.tree.state, {
    selected: { model: 'helper' },
    selection: [{ model: 'helper' }],
    hidden: [{ model: 'helper' }],
  });
  const states: unknown[] = [];
  viewer.on('treechange', ({ state }) => states.push(state));
  viewer.tree.setModelInfo('helper', { label: 'revision-0/original', report: 'r', listed: false });
  assert.deepEqual(viewer.tree.state, { selected: null, selection: [], hidden: [] });
  assert.deepEqual(states, [{ selected: null, selection: [], hidden: [] }]);
  assert.deepEqual(
    viewer.tree.rows.map((row) => row.target.model),
    ['shown'],
  );
  viewer.tree.select({ model: 'helper' });
  viewer.tree.hide({ model: 'helper' }, true);
  assert.deepEqual(viewer.tree.state, { selected: null, selection: [], hidden: [] });
  viewer.dispose();
});

test('removed nodes clear tree state and notify without changing face groups', async () => {
  const { viewer, session } = setup();
  await viewer.show(golf.Part.cuboid(2, 2, 2), 'plate');
  const leaf = viewer.tree.rows[0].children[0];
  viewer.tree.select(leaf.target);
  viewer.tree.hide(leaf.target, true);
  let changes = 0;
  viewer.on('treechange', () => {
    changes++;
  });
  session.accept({ v: 1, kind: 'tree', payload: { model: 'shown', nodes: [] } });
  assert.deepEqual(viewer.tree.state, { selected: null, selection: [], hidden: [] });
  assert.equal(changes, 1);
  assert.deepEqual(viewer.selection, []);
  viewer.dispose();
});

test('tree supports toggles and ranges without losing the primary target', async () => {
  const { viewer, renderer } = setup();
  await viewer.show(golf.Part.cuboid(2, 2, 2), 'plate', {
    at: [
      golf.Location.translation(0, 0, 0),
      golf.Location.translation(4, 0, 0),
      golf.Location.translation(8, 0, 0),
    ],
  });
  const leaves = viewer.tree.rows[0].children[0].children;
  const [first, middle, last] = leaves.map((row) => row.target);
  viewer.tree.select(first);
  viewer.tree.select(last, { add: true });
  assert.deepEqual(viewer.tree.state.selection, [first, last]);
  await Promise.resolve();
  for (const target of [first, last]) {
    const style = lastStyle(renderer, target.path as string).render;
    assert.equal(style.outline, look.highlight);
    assert.equal(style.outlineDepth, 'front');
  }
  viewer.tree.select(last, { add: true });
  assert.deepEqual(viewer.tree.state.selection, [first]);
  viewer.tree.select(first, { range: [first, middle, last] });
  assert.deepEqual(viewer.tree.state.selection, [middle, last, first]);
  assert.deepEqual(viewer.tree.state.selected, first);
  viewer.tree.select(null);
  assert.deepEqual(viewer.tree.state.selection, []);
  viewer.dispose();
});

test('tree resolves paths again when the hierarchy changes', async () => {
  const { viewer, session } = setup();
  const tree = (nodes: { name: string; path: string; ref: string }[]) =>
    session.accept({
      v: 1,
      kind: 'tree',
      payload: {
        model: 'transfer',
        nodes: nodes.map(({ name, path, ref }) => ({
          kind: 'instance',
          name,
          part: name,
          path,
          parent: '',
          groups: [name],
          groupRefs: [ref],
          leaf: ref,
        })),
      },
    });
  tree([
    { name: 'fasteners', path: '/0', ref: '/0' },
    { name: 'body', path: '/1', ref: '/1' },
  ]);
  viewer.add(new Model(viewer, 'transfer'));
  const target = viewer.tree.rows[0].children[0].target;
  viewer.tree.select(target);
  viewer.tree.select({ model: 'transfer', path: '/1' }, { add: true });
  viewer.tree.hide(target, true);
  tree([
    { name: 'body', path: '/0', ref: '/1' },
    { name: 'fasteners', path: '/1', ref: '/0' },
  ]);
  assert.deepEqual(viewer.tree.state.selection, [
    { model: 'transfer', path: '/1' },
    { model: 'transfer', path: '/0' },
  ]);
  assert.deepEqual(viewer.tree.state.selected, { model: 'transfer', path: '/0' });
  assert.deepEqual(viewer.tree.rows[0].children[0].target, { model: 'transfer', path: '/0' });
  viewer.tree.select({ model: 'transfer', path: '/1' });
  tree([
    { name: 'replacement', path: '/1', ref: 'new-leaf' },
    { name: 'body', path: '/0', ref: '/1' },
  ]);
  assert.equal(viewer.tree.state.selected, null, 'a deleted leaf cannot select its reused path');
  await Promise.resolve();
  viewer.dispose();
});

test('fifty style writes refresh the assembly tree once per microtask and not when disabled', async () => {
  const { viewer, renderer } = setup();
  await viewer.show(golf.Part.cuboid(2, 2, 2), 'plate');
  await Promise.resolve();
  let refreshes = 0;
  renderer.refreshAssemblyTree = () => {
    refreshes++;
  };
  for (let i = 0; i < 50; i++) viewer.shownModel.style({ color: i % 2 ? '#112233' : '#445566' });
  assert.equal(refreshes, 0);
  await Promise.resolve();
  assert.equal(refreshes, 1);
  viewer.set({ assemblyTree: false });
  for (let i = 0; i < 50; i++) viewer.shownModel.style({ color: i % 2 ? '#112233' : '#445566' });
  await Promise.resolve();
  assert.equal(refreshes, 1);
  viewer.dispose();
});

test('a stale hierarchy handle cannot hide a rebuilt node', async () => {
  const { viewer } = setup();
  await viewer.show(golf.Part.cuboid(2, 2, 2), 'plate');
  const old = viewer.shownModel.children[0];
  const path = old.path;
  await viewer.shownModel.remove();
  await viewer.show(golf.Part.cuboid(3, 3, 3), 'plate');
  assert.throws(
    () => {
      old.hidden = true;
    },
    { code: 'NotFound' },
  );
  assert.equal(viewer.shownModel.node(path).hidden, false);
  viewer.tree.hide({ model: viewer.shownModel.name, path }, true);
  assert.equal(viewer.shownModel.node(path).hidden, true);
  viewer.dispose();
});

test('disposed viewers reject tree writes without emitting events', async () => {
  const { viewer } = setup();
  await viewer.show(golf.Part.cuboid(2, 2, 2), 'plate');
  const target = viewer.tree.rows[0].target;
  let changes = 0;
  viewer.on('treechange', () => changes++);
  viewer.dispose();
  const before = changes;
  for (const write of [
    () => viewer.tree.select(target),
    () => viewer.tree.hide(target, true),
    () => viewer.tree.setModelInfo(target.model, { label: 'changed' }),
  ]) {
    assert.throws(write, { code: 'NotFound' });
  }
  assert.equal(changes, before);
});

test('transfer instances use paths, not shared names or group references, for identity', () => {
  const { viewer, session } = setup();
  session.accept({
    v: 1,
    kind: 'tree',
    payload: {
      model: 'transfer',
      nodes: [
        {
          kind: 'instance',
          name: 'bolt',
          part: 'bolt',
          path: '/0',
          parent: '',
          groups: ['frame'],
          groupRefs: ['a'],
        },
        {
          kind: 'instance',
          name: 'bolt',
          part: 'bolt',
          path: '/1',
          parent: '',
          groups: ['frame'],
          groupRefs: ['b'],
        },
      ],
    },
  });
  viewer.add(new Model(viewer, 'transfer'));
  const [a, b] = viewer.tree.rows[0].children;
  assert.deepEqual(a.target, { model: 'transfer', path: '/0' });
  assert.deepEqual(b.target, { model: 'transfer', path: '/1' });
  viewer.tree.hide(a.target, true);
  assert.equal(viewer.tree.rows[0].children[1].effectiveHidden, false);
  viewer.dispose();
});
