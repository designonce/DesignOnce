// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// `viewer.getView`, `viewer.stopNavigation`, the `navigationstart` event and `viewer.scan`, with the
// fake drawing layer.

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { FakeRenderer } from '../../src/api/fake-renderer.ts';
import type { Instance } from '../../src/api/model.ts';
import type { PortInput } from '../../src/api/port.ts';
import { Session } from '../../src/api/session.ts';
import { createViewer } from '../../src/api/viewer.ts';
import { ViewerError } from '../../src/core/errors.ts';
import { directTransport } from '../../src/kernel/client.ts';
import { createKernel } from '../../src/kernel/kernel.ts';
import { dataModuleLoader } from '../../src/kernel/module-loader.ts';
import { INSPECT_COLOR } from '../../src/render/scan.ts';
import type { ScanItem } from '../../src/render/scene.ts';
import { golf } from './golf.ts';
import { keyInput, wheelInput } from './input.ts';

const make = () => {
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
  return { viewer, renderer };
};

const pointer = (type: 'pointerdown' | 'pointerup', x = 40, y = 40): PortInput => ({
  type,
  id: 1,
  device: 'mouse',
  x,
  y,
  button: 2,
  buttons: type === 'pointerdown' ? 2 : 0,
  shiftKey: false,
  ctrlKey: false,
  altKey: false,
  metaKey: false,
});

const key = (k: string): PortInput => keyInput('keydown', k);

test('getView gives a copy of the camera state that camera.setState takes', async () => {
  const { viewer } = make();
  await viewer.show(golf.Part.cuboid(40, 20, 10), 'block');
  viewer.camera.setView('front');
  const front = viewer.getView();
  viewer.camera.setView('top');
  assert.notDeepEqual(viewer.getView().direction, front.direction);
  viewer.camera.setState(front);
  assert.deepEqual(viewer.getView(), front);
  // The copy is the caller's: changing it does not move the camera.
  (front.target as unknown as number[])[0] += 100;
  assert.notDeepEqual(viewer.getView().target, front.target);
  viewer.dispose();
  assert.throws(() => viewer.getView(), ViewerError);
});

test('navigationstart is given for the user input that moves the view, not for code', async () => {
  const { viewer, renderer } = make();
  await viewer.show(golf.Part.cuboid(40, 20, 10), 'block');
  let started = 0;
  viewer.on('navigationstart', () => started++);
  // The camera moved by code.
  viewer.camera.setView('front');
  viewer.camera.setState(viewer.getView());
  viewer.camera.fit();
  viewer.home();
  viewer.stopNavigation();
  assert.equal(started, 0);
  // A press of the button that orbits, a wheel step and a key that turns the view.
  renderer.send(pointer('pointerdown'));
  renderer.send(pointer('pointerup'));
  assert.equal(started, 1);
  renderer.send(wheelInput(40, 40, 100));
  assert.equal(started, 2);
  renderer.send(key('ArrowLeft'));
  assert.equal(started, 3);
  // A key the controls do not use moves nothing.
  renderer.send(key('q'));
  assert.equal(started, 3);
  // Without controls, input moves nothing and gives no event.
  viewer.set({ controls: false });
  renderer.send(pointer('pointerdown'));
  assert.equal(started, 3);
  viewer.dispose();
});

test('stopNavigation ends an eased move where it is', async () => {
  const { viewer, renderer } = make();
  viewer.set({ motionSmoothing: 'full' });
  await viewer.show(golf.Part.cuboid(40, 20, 10), 'block');
  viewer.camera.setView('front');
  viewer.home();
  renderer.tick(performance.now() + 100);
  const midway = viewer.getView();
  viewer.stopNavigation();
  renderer.tick(performance.now() + 5000);
  assert.deepEqual(viewer.getView(), midway);
  viewer.dispose();
});

test('a scan runs to its end over everything shown, then the drawing layer ends it', async () => {
  const { viewer, renderer } = make();
  await viewer.show(golf.Part.cuboid(40, 20, 10), 'block');
  let done = false;
  const scan = viewer.scan('capture').then(() => {
    done = true;
  });
  const [[kind, items, color, label]] = renderer.of('startScan') as [
    [string, ScanItem[], string, { text: string; color: string } | null],
  ];
  assert.equal(kind, 'capture');
  assert.equal(color, '#000000');
  // The label has the colour of the brightened surfaces.
  assert.equal(label?.text, 'Agent Viewing Geometry');
  assert.equal(label?.color, '#ffffff');
  assert.equal(items.length, 1);
  assert.equal(items[0].instance, 0);
  assert.equal(items[0].faces, null);
  assert.equal(items[0].edges, null);
  renderer.tick(1000);
  renderer.tick(1400);
  const moved = renderer.of('moveScan').map(([p]) => p as number);
  assert.ok(Math.abs(moved[1] - 0.48) < 1e-9, `the line crosses the view in 833 ms: ${moved}`);
  assert.equal(renderer.of('endScan').length, 0);
  renderer.tick(2100);
  await scan;
  assert.ok(done);
  assert.equal(renderer.of('endScan').length, 1);
  assert.equal(renderer.steps.length, 0);
  viewer.dispose();
});

test('an inspect scan of faces sends those faces and the edges round them', async () => {
  const { viewer, renderer } = make();
  await viewer.show(golf.Part.cuboid(40, 20, 10), 'block');
  const block = viewer.shown.find('block') as Instance;
  const face = block.faceIds[0];
  const scan = viewer.scan('inspect', [block.faces(face)]);
  const [[kind, items, color, label]] = renderer.of('startScan') as [
    [string, ScanItem[], string, { text: string; color: string } | null],
  ];
  assert.equal(kind, 'inspect');
  // Blue edges and a label in the same blue, the blue the live pages colour a query's faces in.
  assert.equal(color, INSPECT_COLOR);
  assert.deepEqual([label?.text, label?.color], ['Agent Inspecting Geometry', INSPECT_COLOR]);
  assert.deepEqual(items[0].faces, [face]);
  assert.equal(items[0].edges?.length, 4, 'a box face has four edges');
  assert.ok(items[0].edges?.every((id) => block.edgeIds.includes(id)));
  // A later scan ends this one, which resolves.
  const next = viewer.scan('capture', [block]);
  await scan;
  assert.equal(renderer.of('endScan').length, 1);
  viewer.dispose();
  await next;
  assert.throws(() => viewer.scan('capture'), ViewerError);
});

test('a scan shows the label a page gives, or none', async () => {
  const { viewer, renderer } = make();
  await viewer.show(golf.Part.cuboid(40, 20, 10), 'block');
  void viewer.scan('capture', null, { label: 'Checking the fit' });
  void viewer.scan('inspect', null, { label: false });
  const labels = renderer.of('startScan').map((call) => (call[3] as { text: string } | null)?.text);
  assert.deepEqual(labels, ['Checking the fit', undefined]);
  assert.throws(() => viewer.scan('capture', null, { label: 3 as unknown as string }), ViewerError);
  viewer.dispose();
});

test('stopScan ends the running scan at once', async () => {
  const { viewer, renderer } = make();
  await viewer.show(golf.Part.cuboid(40, 20, 10), 'block');
  viewer.stopScan();
  assert.equal(renderer.of('endScan').length, 0, 'no scan runs');
  const scan = viewer.scan('capture');
  renderer.tick(1000);
  viewer.stopScan();
  await scan;
  assert.equal(renderer.of('endScan').length, 1);
  const moved = renderer.of('moveScan').length;
  renderer.tick(1100);
  assert.equal(renderer.of('moveScan').length, moved, 'the scan does not go on later');
  assert.equal(renderer.steps.length, 0);
  viewer.dispose();
  assert.throws(() => viewer.stopScan(), ViewerError);
});

test('under reduced motion a scan shows its label alone for a moment', async () => {
  const { viewer, renderer } = make();
  await viewer.show(golf.Part.cuboid(40, 20, 10), 'block');
  const before = globalThis.matchMedia;
  globalThis.matchMedia = ((query: string) => ({
    matches: query.includes('reduce'),
  })) as unknown as typeof globalThis.matchMedia;
  try {
    let done = false;
    const scan = viewer.scan('inspect').then(() => {
      done = true;
    });
    assert.deepEqual(
      renderer.of('showScanLabel').map(([kind, label]) => [kind, (label as { text: string }).text]),
      [['inspect', 'Agent Inspecting Geometry']],
    );
    renderer.tick(1000);
    renderer.tick(2400);
    await Promise.resolve();
    assert.equal(done, false, 'the label stays for 1.5 s');
    renderer.tick(2500);
    await scan;
    assert.deepEqual(renderer.of('showScanLabel').at(-1), ['inspect', null], 'then it goes');
    // No label: nothing to show, so the scan resolves at once.
    await viewer.scan('capture', null, { label: false });
    // A later scan ends the label at once, and shows its own.
    const first = viewer.scan('inspect');
    const later = viewer.scan('capture');
    await first;
    assert.deepEqual(
      renderer
        .of('showScanLabel')
        .slice(-3)
        .map(([kind, label]) => [kind, (label as { text: string } | null)?.text ?? null]),
      [
        ['inspect', 'Agent Inspecting Geometry'],
        ['inspect', null],
        ['capture', 'Agent Viewing Geometry'],
      ],
    );
    // stopScan ends the label at once too.
    viewer.stopScan();
    await later;
    assert.deepEqual(renderer.of('showScanLabel').at(-1), ['capture', null]);
    renderer.tick(3000);
  } finally {
    globalThis.matchMedia = before;
  }
  assert.equal(renderer.of('startScan').length, 0, 'no line and no band');
  assert.equal(renderer.of('moveScan').length, 0);
  assert.equal(renderer.steps.length, 0);
  assert.throws(() => viewer.scan('sweep' as never), ViewerError);
  viewer.dispose();
});

test('a status shows at the top centre until the page removes it', async () => {
  const { viewer, renderer } = make();
  viewer.showStatus('Agent Editing Geometry', { color: '#e8a317' });
  viewer.showStatus('Dark text', { color: 'black' });
  viewer.showStatus('Default');
  viewer.showStatus(null);
  viewer.showStatus('');
  assert.deepEqual(renderer.of('showStatusLabel'), [
    [{ text: 'Agent Editing Geometry', color: '#e8a317', halo: 'rgba(0, 0, 0, 0.85)' }],
    [{ text: 'Dark text', color: '#000000', halo: 'rgba(255, 255, 255, 0.9)' }],
    [{ text: 'Default', color: '#ffffff', halo: 'rgba(0, 0, 0, 0.85)' }],
    [null],
    [null],
  ]);
  assert.throws(() => viewer.showStatus(3 as unknown as string), ViewerError);
  assert.throws(() => viewer.showStatus('x', { color: 'not a colour' }), ViewerError);
  viewer.dispose();
  assert.throws(() => viewer.showStatus(null), ViewerError);
});
