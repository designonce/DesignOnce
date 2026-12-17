// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import type { SelectionChangeEvent, ViewerEvent } from '../../src/api/events.ts';
import { FakeRenderer } from '../../src/api/fake-renderer.ts';
import { golf as pageProxy, setPageGolf, usePageGolfBase } from '../../src/api/golf.ts';
import { groupHex, lighterHex, selectedHex } from '../../src/api/groups.ts';
import type { Instance, Model } from '../../src/api/model.ts';
import type { InstanceStyle } from '../../src/api/port.ts';
import { applyRender } from '../../src/api/render-request.ts';
import { SECTION_CAP_COLOR, SECTION_OUTLINE, SectionCap } from '../../src/api/section.ts';
import { Session } from '../../src/api/session.ts';
import { createViewer } from '../../src/api/viewer.ts';
import { ViewerError } from '../../src/core/errors.ts';
import type { PointerInput } from '../../src/core/input.ts';
import { look } from '../../src/core/look.ts';
import type { ViewerConfiguration } from '../../src/core/options.ts';
import type { SurfaceGridLook } from '../../src/core/surface-grid.ts';
import { directTransport } from '../../src/kernel/client.ts';
import { createKernel } from '../../src/kernel/kernel.ts';
import { dataModuleLoader } from '../../src/kernel/module-loader.ts';
import { kernelDir } from '../../src/kernel/wasm-loader.ts';
import type { SectionDraw } from '../../src/render/sections.ts';
import { golf } from './golf.ts';
import { keyInput, wheelInput } from './input.ts';

const make = (
  renderer = new FakeRenderer(),
  element = {} as HTMLElement,
  options: ViewerConfiguration = {},
) => {
  const session = new Session(async (s) => {
    s.host = createKernel(golf, 'page', dataModuleLoader);
    return directTransport(s.host);
  }, 'page');
  const viewer = createViewer(
    element,
    { kernel: 'page', ...options },
    { session, port: () => renderer },
  );
  return { viewer, renderer, session };
};

test('worker assets do not switch the page golf proxy; assets are immutable', () => {
  usePageGolfBase(kernelDir());
  setPageGolf(golf);
  const { viewer: page, session } = make();
  const assets = { kernelBaseUrl: 'https://other.test/kernel/' };
  const worker = createViewer(
    {} as HTMLElement,
    { kernel: 'worker', assets },
    { session, port: () => new FakeRenderer() },
  );
  assets.kernelBaseUrl = 'https://changed.test/';
  assert.equal(worker.assets?.kernelBaseUrl, 'https://other.test/kernel/');
  assert.ok(Object.isFrozen(worker.assets));
  assert.throws(() => {
    if (worker.assets) (worker.assets as { kernelBaseUrl: string }).kernelBaseUrl = 'changed';
  }, TypeError);
  assert.equal(pageProxy.Part, golf.Part);
  worker.dispose();
  page.dispose();
});

test('page mode selects its directory without clearing an already loaded proxy module', () => {
  usePageGolfBase(kernelDir());
  setPageGolf(golf);
  const { session } = make();
  const viewer = createViewer(
    {} as HTMLElement,
    { kernel: 'page', assets: { kernelBaseUrl: 'https://other.test/kernel/' } },
    { session, port: () => new FakeRenderer() },
  );
  assert.equal(pageProxy.Part, golf.Part);
  viewer.dispose();
  usePageGolfBase(kernelDir());
});

test('automatic fit follows bodies arriving in stages until the camera is moved', async () => {
  const { viewer, renderer } = make();
  await viewer.show(golf.Part.cuboid(60, 40, 30), 'plate');
  const first = viewer.camera.height;
  await viewer.show(golf.Part.cuboid(6, 6, 10), 'bolt', {
    at: [golf.Location.translation(0, 0, 30)],
  });
  assert.notEqual(viewer.camera.height, first);
  assert.deepEqual(viewer.camera.target.toArray(), [0, 0, 10]);
  assert.equal(viewer.camera.height, viewer.camera.fittedState()?.height);
  viewer.camera.height = 47;
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'far', {
    at: [golf.Location.translation(0, 0, 100)],
  });
  assert.equal(viewer.camera.height, 47);
  assert.deepEqual(viewer.camera.target.toArray(), [0, 0, 10]);
  assert.notEqual(viewer.camera.fittedState()?.height, 47);
  viewer.dispose();
  assert.ok(renderer.disposed);
});

test('first layout fits after bodies arrive without an aspect', async () => {
  const globals = globalThis as Record<string, unknown>;
  const oldElement = globals.HTMLElement;
  const oldObserver = globals.ResizeObserver;
  let resize = () => {};
  class TestElement {}
  class TestObserver {
    constructor(callback: ResizeObserverCallback) {
      resize = () => callback([], this as unknown as ResizeObserver);
    }
    observe(): void {}
    disconnect(): void {}
  }
  globals.HTMLElement = TestElement;
  globals.ResizeObserver = TestObserver;
  try {
    const renderer = new FakeRenderer();
    renderer.width = 0;
    const { viewer } = make(renderer, new TestElement() as unknown as HTMLElement);
    await viewer.show(golf.Part.cuboid(60, 40, 20), 'plate');
    assert.equal(viewer.camera.height, 100);
    renderer.width = 400;
    resize();
    assert.equal(viewer.camera.height, viewer.camera.fittedState()?.height);
    viewer.dispose();
  } finally {
    globals.HTMLElement = oldElement;
    globals.ResizeObserver = oldObserver;
  }
});

test('a linked automatic fit does not stop the other viewer fitting its own bounds', async () => {
  const { viewer: a, session } = make();
  const b = createViewer(
    {} as HTMLElement,
    { kernel: 'page' },
    {
      session,
      port: () => new FakeRenderer(),
    },
  );
  await a.show(golf.Part.cuboid(60, 40, 20), 'plate');
  b.add(a.shownModel);
  const off = a.link(b, { pan: false, zoom: false });
  const first = b.camera.height;
  await a.show(golf.Part.cuboid(6, 6, 10), 'bolt', {
    at: [golf.Location.translation(0, 0, 30)],
  });
  assert.notEqual(b.camera.height, first);
  assert.equal(b.camera.height, b.camera.fittedState()?.height);
  off();
  a.dispose();
  b.dispose();
});

test('a camera set before models arrive prevents any automatic fit', async () => {
  const { viewer } = make();
  viewer.camera.setView('top', { fit: false });
  await viewer.show(golf.Part.cuboid(60, 40, 20), 'plate');
  assert.equal(viewer.camera.height, 100);
  assert.deepEqual(viewer.camera.target.toArray(), [0, 0, 0]);
  viewer.dispose();
});

test('properties and style() set the same state (THREE-COMPARISON 2.1, 2.2)', async () => {
  const { viewer } = make();
  await viewer.show(golf.Part.cuboid(80, 60, 10), 'plate');
  const plate = viewer.shown.find('plate') as Instance & Record<string, unknown>;
  plate.color = '#d33';
  assert.equal((plate.style() as { color: string }).color, '#dd3333');
  plate.visible = !plate.visible;
  assert.equal(plate.visible, false);
  (plate.position as unknown as { set(x: number, y: number, z: number): void }).set(0, 0, 40);
  assert.deepEqual((plate.style() as { position: number[] }).position, [0, 0, 40]);

  await viewer.show(golf.Part.cylinder(3, 20), 'bolt', {
    at: [golf.Location.translation(10, 10, 0), golf.Location.translation(70, 10, 0)],
  });
  const bolts = viewer.shown.findAll('bolt');
  assert.equal(bolts.length, 2);
  bolts.style({ opacity: 0.3 });
  assert.deepEqual(
    bolts.map((b) => (b.style() as { opacity: number }).opacity),
    [0.3, 0.3],
  );
});

test('restyles made in one task reach the drawing layer when it ends, each touched body once', async () => {
  const { viewer, renderer } = make();
  await viewer.show(golf.Part.cuboid(80, 60, 10), 'plate');
  await viewer.show(golf.Part.cylinder(3, 20), 'bolt', {
    at: [golf.Location.translation(10, 10, 0), golf.Location.translation(70, 10, 0)],
  });
  await new Promise((resolve) => setTimeout(resolve, 0));
  renderer.calls.length = 0;
  viewer.shown.findAll('bolt').map((bolt) => bolt.style({ color: '#f00' }));
  assert.deepEqual(renderer.of('setStyles'), []);
  await new Promise((resolve) => setTimeout(resolve, 0));
  // Both bolts in one send, and the plate, which no style touched, not at all.
  assert.deepEqual(
    renderer.of('setStyles').map(([, body]) => body),
    ['bolt'],
  );
  assert.deepEqual(
    renderer
      .of('setStyles')
      .flatMap(([, body, rows]) => (rows as InstanceStyle[]).map((r) => [body, r.face.color])),
    [
      ['bolt', '#ff0000'],
      ['bolt', '#ff0000'],
    ],
  );
  // Picking and capture read the drawing layer, so they send the restyles first.
  renderer.calls.length = 0;
  (viewer.shown.find('plate') as Instance).style({ color: '#0f0' });
  viewer.pickRay([0, 0, 100], [0, 0, -1]);
  assert.deepEqual(
    renderer.of('setStyles').map(([, body]) => body),
    ['plate'],
  );
});

test('batched restyles keep each instance duration across bodies and shared definitions', async () => {
  const { viewer, renderer } = make();
  await viewer.show(golf.Part.cuboid(80, 60, 10), 'plate');
  await viewer.show(golf.Part.cylinder(3, 20), 'bolt', {
    at: [golf.Location.translation(10, 10, 0), golf.Location.translation(70, 10, 0)],
  });
  const plate = viewer.shown.find('plate') as Instance;
  const bolts = viewer.shown.findAll('bolt');
  for (const refreshAll of [false, true]) {
    renderer.calls.length = 0;
    if (refreshAll) {
      viewer.restyle('shown', 900);
    }
    plate.style({ position: [0, 0, 40], duration: 300 });
    bolts[0].style({ position: [0, 0, 20], duration: 600 });
    bolts[1].style({ color: '#f00' });
    await Promise.resolve();
    assert.deepEqual(
      renderer
        .of('setStyles')
        .flatMap(([, body, rows]) =>
          (rows as InstanceStyle[]).map((r, instance) => [body, instance, r.duration]),
        ),
      [
        ['plate', 0, 300],
        ['bolt', 0, 600],
        ['bolt', 1, 0],
      ],
    );
  }
});

test('a bad option changes nothing', () => {
  const { viewer, renderer } = make();
  assert.throws(() => viewer.set({ background: '#000', ruler: 'yes' as unknown as boolean }));
  assert.equal(viewer.background, '');
  assert.deepEqual(renderer.of('setBackground'), [['#f2efe9']]);
  viewer.background = '#202020';
  assert.equal(viewer.settings.background, '#202020');
});

test('a transparent background needs the option when the viewer is made', () => {
  const plain = make();
  assert.throws(() => plain.viewer.set({ background: 'transparent' }), /when the viewer is made/);
  assert.equal(plain.viewer.background, '');
  plain.viewer.dispose();
  const renderer = new FakeRenderer();
  const alpha: boolean[] = [];
  const session = new Session(async (s) => {
    s.host = createKernel(golf, 'page', dataModuleLoader);
    return directTransport(s.host);
  }, 'page');
  const viewer = createViewer(
    {} as HTMLElement,
    { kernel: 'page', background: 'transparent' },
    {
      session,
      port: (_element, options) => {
        alpha.push(options?.alpha ?? false);
        return renderer;
      },
    },
  );
  viewer.set({ background: '#202020' });
  viewer.set({ background: 'transparent', surfaceGrid: {} });
  viewer.set({ background: '#202020', surfaceGrid: null });
  viewer.set({ background: 'transparent' });
  assert.deepEqual(alpha, [true]);
  assert.deepEqual(renderer.of('setBackground'), [
    ['transparent'],
    ['#202020'],
    ['transparent'],
    ['#202020'],
    ['transparent'],
  ]);
  viewer.dispose();
});

test('grid ink follows the effective theme while the viewer background serves both looks', () => {
  class GridPort extends FakeRenderer {
    setSurfaceGrid(value: SurfaceGridLook | null): void {
      this.calls.push(['setSurfaceGrid', value]);
    }
  }
  const renderer = new GridPort();
  const { viewer } = make(renderer);
  const grid = () => renderer.of('setSurfaceGrid').at(-1)?.[0] as SurfaceGridLook | null;
  viewer.set({ surfaceGrid: {} });
  assert.equal(grid()?.color, '#1a1a1f');
  assert.equal(grid()?.spacing, 5);
  viewer.set({ theme: 'dark', background: '#123456', surfaceGrid: { width: 3 } });
  assert.deepEqual([grid()?.color, grid()?.width, viewer.background], ['#d5dce5', 3, '#123456']);
  assert.deepEqual(renderer.of('setBackground').at(-1), ['#123456']);
  viewer.set({ surfaceGrid: { color: '#abcdef' } });
  const count = renderer.of('setSurfaceGrid').length;
  viewer.set({ theme: 'light' });
  assert.equal(renderer.of('setSurfaceGrid').length, count);
  assert.equal(grid()?.color, '#abcdef');
  viewer.set({ surfaceGrid: {} });
  assert.equal(grid()?.color, '#1a1a1f');
  viewer.set({ background: '' });
  assert.equal(grid()?.color, '#1a1a1f');
  assert.deepEqual(renderer.of('setBackground').at(-1), ['#f2efe9']);
  const calls = renderer.calls.length;
  assert.throws(
    () => viewer.set({ theme: 'dark', surfaceGrid: { background: '#fff' } } as never),
    /surfaceGrid.background.*is not an option/,
  );
  assert.throws(
    () => viewer.set({ theme: 'dark', surfaceGrid: { color: 'not-a-colour' } }),
    /surfaceGrid.color/,
  );
  assert.throws(() => viewer.set({ theme: 'dark', background: 'not-a-colour' }), /background/);
  assert.equal(renderer.calls.length, calls);
  assert.equal(viewer.theme, 'light');
  viewer.set({ surfaceGrid: null });
  assert.deepEqual(renderer.of('setBackground').at(-1), ['#f2efe9']);
  viewer.dispose();
});

test('automatic grid ink follows the page colour scheme', () => {
  class GridPort extends FakeRenderer {
    setSurfaceGrid(value: SurfaceGridLook | null): void {
      this.calls.push(['setSurfaceGrid', value]);
    }
  }
  const previous = globalThis.matchMedia;
  let changed = () => {};
  let dark = false;
  globalThis.matchMedia = (() => ({
    get matches() {
      return dark;
    },
    addEventListener: (_event: string, listener: () => void) => {
      changed = listener;
    },
    removeEventListener: () => {},
  })) as unknown as typeof matchMedia;
  try {
    const renderer = new GridPort();
    const { viewer } = make(renderer);
    viewer.set({ theme: 'auto', surfaceGrid: {} });
    dark = true;
    changed();
    assert.equal((renderer.of('setSurfaceGrid').at(-1)?.[0] as SurfaceGridLook).color, '#d5dce5');
    assert.deepEqual(renderer.of('setBackground').at(-1), ['#181a20']);
    viewer.dispose();
  } finally {
    globalThis.matchMedia = previous;
  }
});

test('the grid option is off at first and reaches the drawing layer with the up axis', () => {
  const { viewer, renderer } = make();
  const off = { ruler: false, rulerUnit: 'mm', grid: false, upAxis: 'z' };
  assert.equal(viewer.grid, false);
  assert.deepEqual(renderer.of('setViewerControls'), [[off]]);
  viewer.grid = true;
  viewer.set({ grid: true });
  viewer.set({ upAxis: 'y' });
  viewer.set({ background: '#202020' });
  assert.deepEqual(renderer.of('setViewerControls'), [
    [off],
    [{ ...off, grid: true }],
    [{ ...off, grid: true, upAxis: 'y' }],
  ]);
  assert.throws(() => viewer.set({ grid: 'on' as unknown as boolean }));
  assert.equal(viewer.settings.grid, true);
  viewer.dispose();
});

test('on returns a function that removes the listener; addEventListener gets the same event', () => {
  const { viewer } = make();
  const seen: ViewerEvent[] = [];
  const off = viewer.on('warning', (e) => seen.push(e));
  viewer.addEventListener('warning', (e) => seen.push(e));
  void viewer.three;
  void viewer.three;
  assert.equal(seen.length, 2);
  assert.equal(seen[0], seen[1]);
  assert.equal(seen[0].type, 'warning');
  assert.equal(seen[0].target, viewer);
  off();
  assert.equal(typeof seen[0].message, 'string');
});

test('a face style on a face a live edit removed goes, with one warning', async () => {
  const { viewer } = make();
  const box = golf.Part.cuboid(10, 10, 10);
  await viewer.show(box, 'box');
  const instance = viewer.shown.find('box') as Instance;
  // The top face, which a cut through the top half removes.
  const top = box
    .faces()
    .to_array()
    .find((f) => f.centre(box)[2] > 4);
  assert.ok(top);
  instance.faces(top.debug_record_key().text()).style({ color: '#00f' });
  const warnings: string[] = [];
  viewer.on('warning', (e) => warnings.push(String(e.message)));
  const tool = golf.Part.cuboid(20, 20, 10, golf.Location.translation(0, 0, 5));
  box.cut(tool);
  await viewer.show(box, 'box');
  assert.deepEqual(warnings.length, 1, warnings.join('; '));
  assert.ok(warnings[0].includes('shown') && warnings[0].includes('/0'));
  assert.ok(warnings[0].includes(top.debug_record_key().text()));
  assert.deepEqual(viewer.styles.entityTargets('shown'), []);
});

test('dispose closes the kernel client, and later calls fail with NotFound', async () => {
  const { viewer, renderer, session } = make();
  await viewer.show(golf.Part.cuboid(1, 1, 1), 'a');
  viewer.dispose();
  assert.ok(renderer.disposed);
  assert.equal(session.users, 0);
  await assert.rejects(
    viewer.show(golf.Part.cuboid(1, 1, 1), 'b'),
    (e: unknown) => e instanceof ViewerError && e.code === 'NotFound',
  );
});

test('home() takes one step a call; options are properties; measure reaches the drawing layer', async () => {
  const { viewer, renderer } = make();
  // Moves happen at once without smoothing; the fake renderer runs no frames.
  viewer.motionSmoothing = 'none';
  await viewer.show(golf.Part.cuboid(80, 60, 10), 'plate');
  viewer.camera.setView('front');
  viewer.camera.target = [30, 0, 0];
  viewer.camera.height /= 2;
  assert.equal(viewer.homeStep, 'orientation');
  assert.equal(viewer.home(), 'orientation');
  assert.equal(viewer.home(), 'position');
  assert.deepEqual(viewer.camera.target.toArray(), [0, 0, 0]);
  assert.equal(viewer.home(), 'zoom');
  assert.equal(viewer.home(), null);

  const roundTrip = <K extends keyof typeof viewer>(key: K, value: (typeof viewer)[K]) => {
    viewer[key] = value;
    assert.equal(viewer[key], value, key);
  };
  roundTrip('orbitPivot', 'modelCenter');
  roundTrip('modelClickPivot', true);
  roundTrip('motionSmoothing', 'full');
  roundTrip('motionGizmo', false);
  roundTrip('zoomOutLimit', 0);
  roundTrip('panLimit', 0);
  viewer.measure = false;
  assert.deepEqual(renderer.of('setMeasure').at(-1), [false]);
});

test('setSection cuts at a normalised plane, null shows the model whole, and bad planes throw', () => {
  const { viewer, renderer } = make();
  viewer.setSection([0, 0, 2, 4]);
  viewer.setSection(null);
  assert.deepEqual(renderer.of('setSections'), [
    [
      [
        {
          plane: [0, 0, 1, 2],
          models: null,
          cap: null,
          keepEdges: false,
          show: false,
          outline: null,
        },
      ],
    ],
    [[]],
  ]);
  assert.throws(() => viewer.setSection([0, 0, 0, 1]), ViewerError);
  assert.throws(() => viewer.setSection([1, 0, 0]), ViewerError);
});

test('addSection cuts the models it names, caps and outlines in its colours, and changes or goes away', () => {
  const { viewer, renderer } = make();
  const last = () => renderer.of('setSections').at(-1)?.[0];
  const section = viewer.addSection({ plane: [2, 0, 0, 10], models: ['plate'] });
  const outline = { ...SECTION_OUTLINE };
  assert.deepEqual(last(), [
    {
      plane: [1, 0, 0, 5],
      models: ['plate'],
      cap: SECTION_CAP_COLOR,
      keepEdges: false,
      show: false,
      outline,
      handle: false,
      sliceOnly: false,
      hatch: false,
      capMetalness: 0.16,
      capRoughness: 0.7,
      union: false,
      ghost: false,
    },
  ]);
  viewer.setSection([0, 0, 1, 0]);
  section.set({ color: 'red', edges: 'keep', show: true, outline: { width: 3 } });
  assert.deepEqual(last(), [
    { plane: [0, 0, 1, 0], models: null, cap: null, keepEdges: false, show: false, outline: null },
    {
      plane: [1, 0, 0, 5],
      models: ['plate'],
      cap: '#ff0000',
      keepEdges: true,
      show: true,
      outline: { color: SECTION_OUTLINE.color, width: 3 },
      handle: false,
      sliceOnly: false,
      hatch: false,
      capMetalness: 0.16,
      capRoughness: 0.7,
      union: false,
      ghost: false,
    },
  ]);
  section.set({ outline: 'blue' });
  assert.deepEqual(section.options.outline, { color: '#0000ff', width: 3 });
  section.set({ outline: { r: 0, g: 1, b: 0 } });
  assert.deepEqual(section.options.outline, { color: '#00ff00', width: 3 });
  section.plane = [0, 1, 0, 3];
  section.set({ outline: null });
  assert.deepEqual(section.options, {
    plane: [0, 1, 0, 3],
    models: ['plate'],
    color: '#ff0000',
    edges: 'keep',
    show: true,
    outline: null,
    handle: false,
    sliceOnly: false,
    hatch: false,
    capMetalness: 0.16,
    capRoughness: 0.7,
    union: false,
    ghost: false,
  });
  assert.equal(viewer.sections.length, 1);
  section.remove();
  assert.equal(viewer.sections.length, 0);
  const remaining = last();
  assert.ok(Array.isArray(remaining));
  assert.equal(remaining.length, 1);
  assert.throws(() => section.set({ show: false }), ViewerError);
  for (const bad of [
    { plane: [0, 0, 0, 1] },
    { plane: [0, 0, 1, 0], edges: 'half' },
    { plane: [0, 0, 1, 0], models: 'plate' },
    { plane: [0, 0, 1, 0], outline: { width: 0 } },
    { plane: [0, 0, 1, 0], capRoughness: 2 },
    { plane: [0, 0, 1, 0], handle: 'yes' },
    { plane: [0, 0, 1, 0], sliceOnly: 1 },
  ]) {
    assert.throws(() => viewer.addSection(bad as never), ViewerError);
  }
});

test('named sections keep their names, reject duplicates and cannot be renamed', () => {
  const { viewer } = make();
  const first = viewer.addSection({ name: 'first', plane: [0, 0, 2, 4], handle: true });
  assert.equal(first.name, 'first');
  assert.deepEqual(first.plane, [0, 0, 1, 2]);
  assert.equal(first.options.handle, true);
  assert.throws(() => viewer.addSection({ name: 'first', plane: [0, 0, 1, 0] }), ViewerError);
  assert.equal(viewer.sections.length, 1);
  assert.throws(() => first.set({ name: 'other' } as never), ViewerError);
  assert.equal(first.name, 'first');
  assert.throws(() => {
    (first as { name: string }).name = 'other';
  }, TypeError);
  for (const handle of [false, true] as const) {
    first.set({ handle });
    assert.equal(first.options.handle, handle);
  }
  first.remove();
  assert.equal(viewer.addSection({ name: 'first', plane: [0, 0, 1, 0] }).name, 'first');
  for (const name of ['', ' ', 3]) {
    assert.throws(() => viewer.addSection({ name, plane: [0, 0, 1, 0] } as never), ViewerError);
  }
  for (const handle of ['move', 1, null]) {
    assert.throws(() => viewer.addSection({ plane: [0, 0, 1, 0], handle } as never), ViewerError);
  }
});

test('section events report each add, update and remove once, with the final state', () => {
  const { viewer, renderer } = make();
  viewer.setSection([0, 0, 1, 0]);
  const changes: Array<{ change: string; final: boolean; plane: number[] }> = [];
  viewer.on('sectionchange', ({ section, change, final }) => {
    changes.push({ change, final, plane: section.plane });
  });
  const section = viewer.addSection({ plane: [1, 0, 0, 2] });
  section.set({ plane: [0, 2, 0, 6] });
  renderer.moveSection?.(1, [0, 1, 0, 5], false);
  renderer.moveSection?.(1, [0, 1, 0, 7], false);
  renderer.moveSection?.(1, [0, 1, 0, 7], true);
  section.remove();
  section.remove();
  assert.deepEqual(changes, [
    { change: 'add', final: true, plane: [1, 0, 0, 2] },
    { change: 'update', final: true, plane: [0, 1, 0, 3] },
    { change: 'update', final: false, plane: [0, 1, 0, 5] },
    { change: 'update', final: false, plane: [0, 1, 0, 7] },
    { change: 'update', final: true, plane: [0, 1, 0, 7] },
    { change: 'remove', final: true, plane: [0, 1, 0, 7] },
  ]);
});

test('toolbar sections wait for bounds, remember off options and focus editable handles', async () => {
  const { viewer, renderer } = make();
  const ui = renderer.sectionUi;
  assert.ok(ui);
  const initialState = viewer.userSectionState;
  assert.equal(initialState, null);
  assert.equal(ui.toggle(), false);
  assert.equal(viewer.sections.length, 0);
  await viewer.show(golf.Part.cuboid(20, 40, 60), 'block');
  assert.equal(ui.toggle(), true);
  const user = viewer.sections[0];
  assert.equal(user.name, 'user');
  assert.deepEqual(user.plane, [0, 0, 1, 0]);
  assert.equal(user.options.handle, true);
  assert.equal(user.options.color, 'part');
  assert.ok(user.options.show && !user.options.hatch && !user.options.ghost);
  const events: boolean[] = [];
  viewer.on('sectionchange', (event) => events.push(event.final));
  ui.edit({ plane: [0, 1, 0, 4], ghost: true }, false);
  ui.edit({ plane: [0, 1, 0, 4] }, true);
  assert.deepEqual(events, [false, true]);
  ui.toggle();
  assert.deepEqual(viewer.userSectionState, { plane: [0, 1, 0, 4], on: false });
  const snapshot = viewer.userSectionState;
  assert.ok(snapshot);
  snapshot.plane[3] = 99;
  assert.equal(viewer.userSectionState?.plane[3], 4);
  ui.toggle();
  assert.equal(viewer.sections[0].options.ghost, false);
  const agent = viewer.addSection({ name: 'agent', plane: [1, 0, 0, 2], handle: true });
  viewer.setSection([0, 0, 1, -10]);
  renderer.pressSection?.(2);
  assert.equal(ui.state().section, agent);
  agent.set({ plane: [1, 0, 0, 3] });
  assert.equal(ui.state().section, agent);
  ui.toggle(); // The button always turns off user, even when editing agent.
  assert.equal(ui.state().section, agent);
  assert.equal(viewer.userSectionState?.on, false);
  agent.set({ handle: false });
  assert.equal(ui.state().section, null);
  ui.toggle();
  agent.set({ handle: true });
  renderer.pressSection?.(2);
  agent.remove();
  assert.equal(ui.state().section?.name, 'user');
  viewer.sections.find((s) => s.name === 'user')?.remove();
  assert.equal(viewer.userSectionState?.on, false);
  assert.equal(ui.state().section, null);
  viewer.dispose();
});

test('sectionPlane sets whether the toolbar section draws its plane', async () => {
  const { viewer, renderer } = make(new FakeRenderer(), {} as HTMLElement, { sectionPlane: false });
  const ui = renderer.sectionUi;
  assert.ok(ui);
  await viewer.show(golf.Part.cuboid(20, 40, 60), 'block');
  ui.toggle();
  const user = () => viewer.sections.find((s) => s.name === 'user');
  assert.equal(user()?.options.show, false);
  viewer.set({ sectionPlane: true });
  assert.equal(user()?.options.show, true);
  ui.toggle();
  ui.toggle();
  assert.equal(user()?.options.show, true);
  viewer.dispose();
});

test('a drawing layer without setSections takes the first plane for every model, and warns', () => {
  const session = new Session(async (s) => {
    s.host = createKernel(golf, 'page', dataModuleLoader);
    return directTransport(s.host);
  }, 'page');
  const renderer = new FakeRenderer();
  Object.defineProperty(renderer, 'setSections', { value: undefined });
  const viewer = createViewer(
    {} as HTMLElement,
    { kernel: 'page' },
    { session, port: () => renderer },
  );
  const warnings: string[] = [];
  viewer.on('warning', (e) => warnings.push((e as { message: string }).message));
  viewer.addSection({ plane: [0, 0, 1, 1] });
  viewer.addSection({ plane: [1, 0, 0, 1], models: ['plate'] });
  assert.deepEqual(renderer.of('setSection').at(-1), [[0, 0, 1, 1]]);
  assert.equal(warnings.length, 1);
});

test('a drawing layer without setSections cuts every model at a lone union plane, and not at two', () => {
  const session = new Session(async (s) => {
    s.host = createKernel(golf, 'page', dataModuleLoader);
    return directTransport(s.host);
  }, 'page');
  const renderer = new FakeRenderer();
  Object.defineProperty(renderer, 'setSections', { value: undefined });
  const viewer = createViewer(
    {} as HTMLElement,
    { kernel: 'page' },
    { session, port: () => renderer },
  );
  const warnings: string[] = [];
  viewer.on('warning', (e) => warnings.push((e as { message: string }).message));
  viewer.addSection({ plane: [0, 0, 1, 1], models: ['plate'], union: true });
  assert.deepEqual(renderer.of('setSection').at(-1), [[0, 0, 1, 1]]);
  // One plane of two would cut away what the other keeps.
  viewer.addSection({ plane: [1, 0, 0, 1], models: ['plate'], union: true });
  assert.deepEqual(renderer.of('setSection').at(-1), [null]);
  assert.equal(warnings.length, 1);
});

test('a render request hides, fades and highlights, and an edge style reaches the drawing layer', async () => {
  const { viewer, renderer } = make();
  await viewer.show(golf.Part.cuboid(80, 60, 10), 'plate');
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'cap');
  const scene = applyRender(viewer, viewer.shown, {
    hidden: ['cap'],
    highlight: ['Edge(1v1)'],
    show_hidden_edges: true,
  });
  assert.deepEqual(
    scene.visible.map((i) => i.name),
    ['plate'],
  );
  assert.equal((viewer.shown.find('cap')?.style() as { visible: boolean }).visible, false);
  // Restyles reach the drawing layer when the task that made them ends.
  await Promise.resolve();
  const rows = renderer.of('setStyles').flatMap((c) => c[2] as Array<{ edges: unknown[] }>);
  const last = rows.filter((r) => r.edges.length > 0).at(-1);
  assert.deepEqual(last?.edges, [
    { ids: ['Edge(1v1)'], color: look.highlight, width: look.highlightWidth },
  ]);
  assert.deepEqual(renderer.of('setHiddenEdges').at(-1), [true]);
  scene.clear();
  assert.deepEqual(renderer.of('setHiddenEdges').at(-1), [false]);
  assert.equal((viewer.shown.find('cap')?.style() as { visible: boolean }).visible, true);
});

test('blend mode, depth mode, side and computed material are styles that reach the drawing layer', async () => {
  const { viewer, renderer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'cap');
  const cap = viewer.shown.find('cap') as Instance;
  assert.equal(cap.style()?.blendMode, 'normal');
  cap.style({
    blendMode: 'add',
    depthMode: 'xray',
    side: 'double',
    computedMaterial: 'scene-normal',
  });
  // Restyles reach the drawing layer when the task that made them ends.
  await Promise.resolve();
  const rows = renderer.of('setStyles').flatMap((c) => c[2] as InstanceStyle[]);
  assert.deepEqual(rows.at(-1)?.render, {
    blendMode: 'add',
    depthMode: 'xray',
    side: 'double',
    computedMaterial: 'scene-normal',
    outline: null,
    outlineDepth: 'normal',
    thickness: null,
    thicknessColors: ['#d62728', '#f2c14e', '#2c7fb8'],
  });
  cap.style({ outline: 'orange', outlineDepth: 'front' });
  await Promise.resolve();
  const outlined = renderer.of('setStyles').flatMap((c) => c[2] as InstanceStyle[]);
  assert.equal(outlined.at(-1)?.render.outline, '#ffa500');
  assert.equal(outlined.at(-1)?.render.outlineDepth, 'front');
  (cap as unknown as { side: string }).side = 'back';
  assert.equal(cap.style()?.side, 'back');
  for (const bad of [
    { blendMode: 'lighten' },
    { depthMode: 'front' },
    { side: 'both' },
    { outlineDepth: 'top' },
    { computedMaterial: 'fold' },
    { computedMaterialColors: ['red'] },
    { thickness: { min: 3, max: 1 } },
  ]) {
    assert.throws(() => cap.style(bad), ViewerError);
  }
});

test('a section handle moves its section, and the viewer says so', () => {
  const { viewer, renderer } = make();
  viewer.setSection([0, 0, 1, 0]);
  const section = viewer.addSection({ plane: [1, 0, 0, 0], handle: true });
  const moved: unknown[] = [];
  viewer.on('sectionchange', (e) => moved.push(e.section));
  // `setSection`'s plane is index 0, so the section is index 1.
  renderer.moveSection?.(1, [1, 0, 0, 7]);
  assert.deepEqual(section.plane, [1, 0, 0, 7]);
  assert.deepEqual(moved, [section]);
});

test('a slice-only section reaches the drawing layer, and can be turned off', () => {
  const { viewer, renderer } = make();
  const section = viewer.addSection({ plane: [0, 0, 1, 0], sliceOnly: true });
  assert.equal(section.options.sliceOnly, true);
  assert.equal((renderer.of('setSections').at(-1)?.[0] as SectionDraw[])[0].sliceOnly, true);
  section.set({ sliceOnly: false });
  assert.equal((renderer.of('setSections').at(-1)?.[0] as SectionDraw[])[0].sliceOnly, false);
});

test('a model has styles: every instance in it takes them, unless it sets its own', async () => {
  const { viewer, renderer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'a');
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'b');
  const model = viewer.shown;
  const b = model.find('b') as Instance;
  b.style({ color: '#00ff00' });
  model.style({ color: '#ff0000', opacity: 0.5 });
  assert.equal((model.find('a') as Instance).style()?.color, '#ff0000');
  assert.equal(b.style()?.color, '#00ff00');
  assert.equal(b.style()?.opacity, 0.5);
  assert.equal((model.style() as { opacity: number }).opacity, 0.5);
  (model as unknown as { visible: boolean }).visible = false;
  await Promise.resolve();
  const rows = renderer.of('setStyles').flatMap((c) => c[2] as InstanceStyle[]);
  assert.ok(rows.length > 0 && rows.slice(-2).every((r) => !r.face.visible));
  model.style(null);
  assert.equal((model.find('a') as Instance).style()?.opacity, 1);
});

test('a fit takes in where styles move instances to', async () => {
  const { viewer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'a');
  viewer.camera.fit();
  const before = viewer.camera.target.toArray();
  const height = viewer.camera.height;
  (viewer.shown.find('a') as Instance).style({ position: [100, 0, 0] });
  viewer.camera.fit();
  const after = viewer.camera.target.toArray();
  assert.ok(
    Math.abs(after[0] - before[0] - 100) < 1e-6,
    `the target moved with the cube: ${after}`,
  );
  // Turned a quarter about Z, then moved: (x, y) goes to (100 - y, x).
  (viewer.shown.find('a') as Instance).style({ rotation: [0, 0, 90] });
  viewer.camera.fit();
  const turned = viewer.camera.target.toArray();
  const want = [100 - before[1], before[0], before[2]];
  assert.ok(
    turned.every((v, k) => Math.abs(v - want[k]) < 1e-6),
    `turned about Z: ${turned}, not ${want}`,
  );
  assert.ok(Math.abs(viewer.camera.height - height) < 1e-6);
});

test('the thickness look takes a range and two to four colours, which reach the drawing layer', async () => {
  const { viewer, renderer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'wall');
  const wall = viewer.shown.find('wall') as Instance;
  wall.style({
    computedMaterial: 'thickness',
    thickness: { min: 1, max: 5 },
    computedMaterialColors: ['red', 'blue'],
  });
  await Promise.resolve();
  const rows = renderer.of('setStyles').flatMap((c) => c[2] as InstanceStyle[]);
  const render = rows.at(-1)?.render;
  assert.equal(render?.computedMaterial, 'thickness');
  assert.deepEqual(render?.thickness, { min: 1, max: 5 });
  assert.deepEqual(render?.thicknessColors, ['#ff0000', '#0000ff']);
});

test('select takes instances, nodes, entities and hits, draws them in the highlight colour, and says so', async () => {
  const { viewer, renderer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'a');
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'b', {
    at: [golf.Location.translation(20, 0, 0)],
  });
  const a = viewer.shown.find('a') as Instance;
  const b = viewer.shown.find('b') as Instance;
  const changes: unknown[] = [];
  viewer.on('selectionchange', (e) => changes.push(e.selection));
  viewer.select(a);
  await Promise.resolve();
  const last = (path: string) =>
    renderer
      .of('setStyles')
      .flatMap((c) => c[2] as InstanceStyle[])
      .filter((r) => r.path === path)
      .at(-1);
  assert.equal(last(a.path)?.render.outline, look.highlight);
  assert.deepEqual(
    viewer.selection.map((n) => (n as Instance).path),
    [a.path],
  );
  const face = b.faceIds[0];
  viewer.select({ model: 'shown', instance: b.path, kind: 'face', id: face }, { add: true });
  await Promise.resolve();
  assert.equal(last(b.path)?.faces.find((f) => f.id === face)?.style.color, look.highlight);
  assert.equal(viewer.selection.length, 2);
  // Selecting what is selected changes nothing, and gives no event.
  viewer.select(a, { add: true });
  assert.equal(changes.length, 2);
  viewer.clearSelection();
  await Promise.resolve();
  assert.equal(last(a.path)?.render.outline, null);
  assert.equal(viewer.selection.length, 0);
  assert.equal(changes.length, 3);
  assert.throws(() => viewer.select(42 as never), ViewerError);
});

test('a selected section cap stays selected as its section moves, and goes with it', async () => {
  const { viewer, renderer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'a');
  const a = viewer.shown.find('a') as Instance;
  viewer.setSection([1, 0, 0, 0]);
  viewer.addSection({ plane: [0, 1, 0, 0] });
  const section = viewer.addSection({ plane: [0, 0, 1, 0] });
  const looks = () => renderer.of('setSelectionLook');
  viewer.select(new SectionCap(section, a));
  const [cap] = viewer.selection as SectionCap[];
  assert.ok(cap instanceof SectionCap);
  assert.equal(cap.section, section);
  assert.equal(cap.instance.path, a.path);
  // Counting `setSection`'s plane first, as the drawing layer does.
  const drawn = [[], [{ model: 'shown', path: a.path, section: 2, color: selectedHex('orange') }]];
  assert.deepEqual(looks().at(-1), drawn);
  viewer.set({ selectedColors: { orange: '#123456' } });
  assert.equal((looks().at(-1)?.[1] as Array<{ color: string }>)[0].color, '#123456');
  viewer.set({ selectedColors: {}, highlightColors: { orange: '#000000' } });
  assert.equal((looks().at(-1)?.[1] as Array<{ color: string }>)[0].color, lighterHex('#000000'));
  viewer.set({ highlightColors: {} });
  section.set({ plane: [0, 0, 1, 3] });
  section.set({ plane: [0, 0, 1, 0] });
  assert.equal((viewer.selection[0] as SectionCap).section, section);
  assert.deepEqual(looks().at(-1), drawn);
  // The plane before it goes: the cap is still the same section's.
  viewer.setSection(null);
  assert.deepEqual(looks().at(-1)?.[1], [{ ...drawn[1][0], section: 1 }]);
  section.remove();
  assert.deepEqual(viewer.selection, []);
  assert.deepEqual(looks().at(-1), [[], []]);
});

test('section caps require a live section of the selecting viewer', async () => {
  const { viewer } = make();
  const other = make().viewer;
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'a');
  const instance = viewer.shown.find('a') as Instance;
  const section = viewer.addSection({ plane: [1, 0, 0, 0] });
  const removed = new SectionCap(section, instance);
  section.remove();
  const foreign = new SectionCap(other.addSection({ plane: [1, 0, 0, 0] }), instance);
  viewer.select(instance);
  for (const cap of [removed, foreign]) {
    assert.throws(() => viewer.select([instance, cap]), ViewerError);
    assert.throws(() => viewer.selectionGroupOf(cap), ViewerError);
    assert.deepEqual(viewer.selection, [instance]);
  }
});

test('selected faces go to the drawing layer in the lighter selection colour', async () => {
  const { viewer, renderer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'a');
  const a = viewer.shown.find('a') as Instance;
  const face = a.faceIds[0];
  viewer.select(a.faces(face));
  assert.deepEqual(renderer.of('setSelectionLook').at(-1), [
    [{ model: 'shown', path: a.path, faceId: face, color: selectedHex('orange') }],
    [],
  ]);
  assert.notEqual(selectedHex('orange'), groupHex('orange'));
});

test("selectedColors sets the colour of a group's selected faces, and a bad one changes nothing", async () => {
  const { viewer, renderer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'a');
  const a = viewer.shown.find('a') as Instance;
  const face = a.faceIds[0];
  viewer.select(a.faces(face));
  const color = () =>
    (renderer.of('setSelectionLook').at(-1)?.[0] as Array<{ color: string }>)[0].color;
  viewer.set({ selectedColors: { orange: 'rgb(0, 128, 255)' } });
  assert.equal(color(), '#0080ff');
  assert.throws(() => viewer.set({ selectedColors: { orange: 'nope' } }), ViewerError);
  assert.throws(() => viewer.set({ selectedColors: { red: '#fff' } as never }), ViewerError);
  assert.equal(color(), '#0080ff');
  viewer.set({ selectedColors: {} });
  assert.equal(color(), selectedHex('orange'));
});

test('highlightColors sets the hover colour and the unset selected colour', async () => {
  const { viewer, renderer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'a');
  const a = viewer.shown.find('a') as Instance;
  viewer.select(a.faces(a.faceIds[0]));
  const color = () =>
    (renderer.of('setSelectionLook').at(-1)?.[0] as Array<{ color: string }>)[0].color;
  viewer.set({ highlightColors: { orange: '#000000' } });
  assert.equal(color(), lighterHex('#000000'));
  assert.throws(() => viewer.set({ highlightColors: { orange: 'nope' } }), ViewerError);
  assert.equal(color(), lighterHex('#000000'));
});

test('selection colours apply to faces, contours, edges and instance outlines in both looks', async () => {
  const { viewer, renderer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'a');
  const a = viewer.shown.find('a') as Instance;
  const face = a.faceIds[0];
  const edge = a.edgeIds[0];
  const row = () =>
    (renderer.of('setStyles').at(-1)?.[2] as InstanceStyle[]).find(
      (r) => r.path === a.path,
    ) as InstanceStyle;
  const faceColor = () => row().faces.find((f) => f.id === face)?.style.color;
  const lineColor = () => row().contours.find((c) => c.id === face)?.style.color;
  const edgeColor = () => row().edges.find((group) => group.ids.includes(edge))?.color;
  viewer.select(a.faces(face));
  await Promise.resolve();
  assert.equal(faceColor(), groupHex('orange'));
  assert.equal(lineColor(), groupHex('orange'));
  viewer.set({ highlightColors: { orange: '#123456' } });
  await Promise.resolve();
  assert.equal(faceColor(), '#123456');
  viewer.set({ selectedColors: { orange: '#abcdef' } });
  await Promise.resolve();
  assert.equal(faceColor(), '#abcdef');
  assert.equal(lineColor(), '#abcdef');
  viewer.select(a.edges(edge), { add: true });
  await Promise.resolve();
  assert.equal(edgeColor(), '#abcdef');
  viewer.select(a);
  await Promise.resolve();
  assert.equal(row().render.outline, '#abcdef');
  viewer.set({ selectedColors: {} });
  await Promise.resolve();
  assert.equal(row().render.outline, '#123456');
  viewer.set({ surfaceGrid: {} });
  await Promise.resolve();
  assert.equal(row().render.outline, '#123456');
  viewer.select(a.faces(face));
  await Promise.resolve();
  assert.equal(faceColor(), lighterHex('#123456'));
  assert.equal(lineColor(), lighterHex('#123456'));
  viewer.set({ selectedColors: { orange: '#abcdef' } });
  await Promise.resolve();
  assert.equal(faceColor(), '#abcdef');
  assert.equal(lineColor(), '#abcdef');
  viewer.set({ surfaceGrid: null });
  await Promise.resolve();
  assert.equal(faceColor(), '#abcdef');
});

test('a face and cap in two groups use the active group in both looks', async (t) => {
  t.mock.method(performance, 'now', () => 1000);
  const { viewer, renderer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'a');
  const a = viewer.shown.find('a') as Instance;
  const face = a.faces(a.faceIds[0]);
  const section = viewer.addSection({ plane: [0, 0, 1, 0] });
  const cap = new SectionCap(section, a);
  viewer.set({ selectedColors: { orange: '#ff0000', blue: '#0000ff' } });
  viewer.select([face, cap], { group: 'orange' });
  viewer.select([face, cap], { group: 'blue', add: true });
  const check = async (color: string) => {
    await Promise.resolve();
    const [faces, caps] = renderer.of('setSelectionLook').at(-1) as [
      Array<{ faceId: string; color: string }>,
      Array<{ color: string }>,
    ];
    assert.deepEqual(
      faces.map((f) => [f.faceId, f.color]),
      [[a.faceIds[0], color]],
    );
    assert.deepEqual(
      caps.map((c) => c.color),
      [color],
    );
    const rows = renderer.of('setStyles').at(-1)?.[2] as InstanceStyle[];
    assert.equal(
      rows.find((r) => r.path === a.path)?.faces.find((f) => f.id === a.faceIds[0])?.style.color,
      color,
    );
  };
  await check('#ff0000');
  const looks = renderer.of('setSelectionLook').length;
  viewer.selectionGroup = 'blue';
  assert.ok(renderer.of('setSelectionLook').length > looks);
  await check('#0000ff');
  viewer.selectionGroup = 'green'; // With no active match, the most recently selected group wins.
  await check('#0000ff');
  viewer.dispose();
});

test('the active group keeps a shared selected edge in the grid look', async () => {
  const { viewer, renderer, session } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'a');
  const a = viewer.shown.find('a') as Instance;
  const body = [...(session.models.get('shown')?.bodies.values() ?? [])][0];
  assert.ok(body);
  const faces = [...body.faces.values()];
  const first = faces.find((f) =>
    f.edges?.some((edge) => faces.some((other) => other !== f && other.edges?.includes(edge))),
  );
  assert.ok(first);
  const second = faces.find(
    (f) => f !== first && f.edges?.some((edge) => first.edges?.includes(edge)),
  );
  assert.ok(second);
  const shared = first.edges?.find((edge) => second.edges?.includes(edge));
  assert.ok(shared);
  viewer.set({ surfaceGrid: {} });
  viewer.select(a.faces(first.id), { group: 'orange' });
  viewer.select(a.faces(second.id), { group: 'blue', add: true });
  await Promise.resolve();
  const row = (renderer.of('setStyles').at(-1)?.[2] as InstanceStyle[]).find(
    (r) => r.path === a.path,
  );
  assert.equal(row?.edges.find((e) => e.ids.includes(shared))?.color, selectedHex('orange'));
});

test("section handle hover follows the active group's highlight palette", () => {
  const { viewer, renderer } = make();
  const hover = () => renderer.of('setSectionHandleHover').at(-1)?.[0];
  assert.equal(hover(), groupHex('orange'));
  viewer.set({ highlightColors: { orange: '#123456', blue: '#abcdef' } });
  assert.equal(hover(), '#123456');
  viewer.selectionGroup = 'blue';
  assert.equal(hover(), '#abcdef');
  viewer.set({ highlightColors: {} });
  assert.equal(hover(), groupHex('blue'));
});

test('selection events include the current group and all groups', async () => {
  const { viewer, renderer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'a');
  const a = viewer.shown.find('a') as Instance;
  const face = a.faces(a.faceIds[0]);
  const events: SelectionChangeEvent[] = [];
  viewer.on('selectionchange', (event) => events.push(event));
  viewer.select(face);
  viewer.selectionGroup = 'blue';
  assert.equal('group' in viewer, false);
  viewer.select(a.faces(a.faceIds[1]), { add: true });
  assert.equal(viewer.selectionGroupOf(face), 'orange');
  assert.deepEqual(
    events.at(-1)?.groups.map((g) => [g.colour, g.selection.length]),
    [
      ['orange', 1],
      ['green', 0],
      ['blue', 1],
    ],
  );
  assert.equal(events.at(-1)?.group, 'blue');
  assert.equal(events.at(-1)?.selection.length, 2);
  await Promise.resolve();
  const rows = renderer.of('setStyles').flatMap((c) => c[2] as InstanceStyle[]);
  assert.equal(
    rows.at(-1)?.faces.find((f) => f.id === a.faceIds[1])?.style.color,
    groupHex('blue'),
  );
  viewer.clearSelection();
  assert.deepEqual(
    viewer.selectionGroups.map((g) => g.selection.length),
    [0, 0, 0],
  );
  viewer.dispose();
});

test('a whole model can be selected, and fitted to', async () => {
  const { viewer, renderer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'a');
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'b', {
    model: 'other',
    at: [golf.Location.translation(100, 0, 0)],
  });
  const other = viewer.models.find((m) => m.name === 'other') as Model;
  viewer.select(other);
  await Promise.resolve();
  const outlines = renderer
    .of('setStyles')
    .flatMap((c) => c[2] as InstanceStyle[])
    .filter((r) => r.path === (other.find('b') as Instance).path);
  assert.equal(outlines.at(-1)?.render.outline, look.highlight);
  assert.deepEqual(
    viewer.selection.map((s) => (s as Model).name),
    ['other'],
  );
  // The model's box is where its instance is drawn, moved by its style.
  (other.find('b') as Instance).style({ position: [0, 50, 0] });
  const box = other.bounds();
  assert.ok(
    box && Math.abs((box.min[1] + box.max[1]) / 2 - 50) < 1e-6,
    `box: ${JSON.stringify(box)}`,
  );
  viewer.camera.setView('front', { fit: other });
  const target = viewer.camera.target.toArray();
  assert.ok(
    Math.abs(target[0] - 100) < 1e-6 && Math.abs(target[1] - 50) < 1e-6,
    `target: ${target}`,
  );
});

test('the spin option and spinchange follow a spin the reader stopped', (t) => {
  t.mock.method(performance, 'now', () => 1000);
  const { viewer, renderer } = make();
  const changes: boolean[] = [];
  viewer.on('spinchange', (event) => {
    assert.equal(event.type, 'spinchange');
    assert.equal(event.target, viewer);
    changes.push(event.spin);
  });
  viewer.set({ spin: true });
  viewer.set({ spin: true });
  assert.deepEqual(changes, [true]);
  assert.equal(viewer.settings.spin, true);
  renderer.send({
    type: 'keydown',
    key: ' ',
    code: 'Space',
    repeat: false,
    shiftKey: false,
    ctrlKey: false,
    altKey: false,
    metaKey: false,
  });
  assert.equal(viewer.settings.spin, false, 'Space stops the spin');
  assert.deepEqual(changes, [true, false]);
  viewer.set({ theme: 'light' });
  assert.deepEqual(changes, [true, false]);
  assert.equal(viewer.settings.spin, false, 'setting another option leaves it stopped');
  viewer.set({ spin: true });
  assert.equal(viewer.settings.spin, true, 'spin: true starts it again');
  viewer.set({ spin: false });
  viewer.set({ spin: false });
  assert.deepEqual(changes, [true, false, true, false]);
  viewer.dispose();
});

test('disposal stops spin, notifies before clearing listeners, and finishes if one throws', (t) => {
  t.mock.method(performance, 'now', () => 1000);
  const { viewer, renderer } = make();
  const changes: boolean[] = [];
  viewer.on('spinchange', ({ spin }) => {
    changes.push(spin);
    assert.equal(viewer.settings.spin, spin);
    if (!spin) throw new Error('listener failed');
  });
  viewer.set({ spin: true });
  assert.throws(() => viewer.dispose(), /listener failed/);
  assert.deepEqual(changes, [true, false]);
  assert.equal(viewer.settings.spin, false);
  assert.ok(renderer.disposed);
  viewer.dispose();
  assert.deepEqual(changes, [true, false]);
});

test('a throwing spin listener cannot stop frames or later transitions', (t) => {
  let now = 1000;
  t.mock.method(performance, 'now', () => now);
  const { viewer, renderer } = make();
  const changes: boolean[] = [];
  const off = viewer.on('spinchange', ({ spin }) => {
    changes.push(spin);
    throw new Error('listener failed');
  });
  assert.throws(() => viewer.set({ spin: true }), /listener failed/);
  const before = viewer.camera.toJSON();
  renderer.tick(now);
  now += 100;
  renderer.tick(now);
  assert.notDeepEqual(viewer.camera.toJSON(), before);
  assert.equal(viewer.settings.spin, true);
  assert.throws(() => viewer.set({ spin: false }), /listener failed/);
  assert.throws(() => viewer.set({ spin: true }), /listener failed/);
  off();
  viewer.set({ spin: false });
  assert.deepEqual(changes, [true, false, true]);
  viewer.dispose();
});

test('spinchange reports Escape and frame steps only when the spin changes', (t) => {
  let now = 1000;
  t.mock.method(performance, 'now', () => now);
  const { viewer, renderer } = make();
  const changes: boolean[] = [];
  viewer.on('spinchange', ({ spin }) => changes.push(spin));
  viewer.set({ spin: true });
  renderer.tick(1000);
  assert.deepEqual(changes, [true]);
  renderer.send(keyInput('keydown', 'Escape'));
  assert.deepEqual(changes, [true, false]);
  viewer.set({ spin: true });
  now = 2000;
  renderer.tick(now);
  assert.deepEqual(changes, [true, false, true]);
  renderer.send(keyInput('keydown', ' '));
  assert.deepEqual(changes, [true, false, true, false]);
  viewer.dispose();
});

test('viewer chrome options reach the port at creation and on set without changing selection groups', () => {
  const { viewer, renderer } = make();
  assert.deepEqual(
    [renderer.viewerControls?.groupDots, renderer.viewerControls?.cursor],
    [true, true],
  );
  viewer.set({ groupDots: false, cursor: false });
  assert.deepEqual(
    [renderer.viewerControls?.groupDots, renderer.viewerControls?.cursor],
    [false, false],
  );
  viewer.selectionGroup = 'green';
  assert.equal(viewer.selectionGroup, 'green');
  viewer.set({ groupDots: true, cursor: true });
  assert.deepEqual(
    [renderer.viewerControls?.groupDots, renderer.viewerControls?.cursor],
    [true, true],
  );
  viewer.dispose();
  const initial = make(new FakeRenderer(), {} as HTMLElement, { groupDots: false, cursor: false });
  assert.deepEqual(
    [initial.renderer.viewerControls?.groupDots, initial.renderer.viewerControls?.cursor],
    [false, false],
  );
  initial.viewer.dispose();
});

test('a click selects the face under it, Shift adds and removes, and Escape clears', async () => {
  const { viewer, renderer } = make();
  assert.equal(viewer.selectOnClick, true, 'selection is on by default');
  assert.ok(
    viewer.bindings.effectiveBindings.some((binding) => binding.command.action === 'selectBox'),
    'left box selection is bound by default',
  );
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'a');
  viewer.camera.fit();
  const { width, height } = renderer.rect();
  const on = {
    type: 'click' as const,
    x: width / 2,
    y: height / 2,
    clientX: width / 2,
    clientY: height / 2,
  };
  const off = { type: 'click' as const, x: 1, y: 1, clientX: 1, clientY: 1 };
  renderer.send(on);
  const picked = viewer.selection;
  assert.equal(picked.length, 1, 'a click on the cube selects one thing');
  const face = picked[0] as { ids?: string[] };
  assert.equal(face.ids?.length, 1, 'the thing selected is a face, not the part');
  assert.match(face.ids?.[0] ?? '', /^Face/);
  renderer.send({ ...on, shiftKey: true });
  assert.equal(viewer.selection.length, 0, 'Shift takes it out again');
  renderer.send(on);
  renderer.send(keyInput('keydown', 'Escape'));
  assert.equal(viewer.selection.length, 0, 'Escape clears');
  renderer.send(on);
  renderer.send(off);
  assert.equal(viewer.selection.length, 0, 'a click on nothing clears it');
});

test('a left drag selects only visible faces fully inside its box', async () => {
  const { viewer, renderer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'a');
  viewer.camera.setView('iso');
  viewer.camera.fit();
  const { width, height } = renderer.rect();
  const pointer = (
    type: 'pointerdown' | 'pointermove' | 'pointerup' | 'pointercancel',
    x: number,
    y: number,
    keys: { shiftKey?: boolean } = {},
  ): PointerInput => ({
    type,
    id: 1,
    device: 'mouse',
    x,
    y,
    button: 0,
    buttons: type === 'pointerup' || type === 'pointercancel' ? 0 : 1,
    shiftKey: keys.shiftKey ?? false,
    ctrlKey: false,
    altKey: false,
    metaKey: false,
  });
  const drag = (from: [number, number], to: [number, number], keys = {}) => {
    renderer.send(pointer('pointerdown', ...from, keys));
    renderer.send(pointer('pointermove', ...to, keys));
    renderer.send(pointer('pointerup', ...to, keys));
  };
  const faces = () => viewer.selection.flatMap((s) => (s as { ids?: string[] }).ids ?? []).sort();
  const camera = viewer.camera.target.toArray();
  drag([1, 1], [width - 1, height - 1]);
  assert.equal(faces().length, 3, 'the three faces seen from the iso view');
  assert.deepEqual(viewer.camera.target.toArray(), camera, 'the drag did not move the camera');
  const boxes = renderer.of('setSelectionBox');
  assert.deepEqual(boxes.at(-2)?.[0], { left: 1, top: 1, right: width - 1, bottom: height - 1 });
  assert.equal(boxes.at(-1)?.[0], null, 'the box is gone after the release');
  // A box in the middle crosses faces but holds none whole: it selects nothing.
  drag([width / 2 - 5, height / 2 - 5], [width / 2 + 5, height / 2 + 5]);
  assert.deepEqual(faces(), []);
  // With Shift, a box adds to what is selected.
  renderer.send({
    ...{ type: 'click' as const },
    x: width / 2,
    y: height / 2,
    clientX: width / 2,
    clientY: height / 2,
  });
  assert.equal(faces().length, 1);
  drag([1, 1], [width - 1, height - 1], { shiftKey: true });
  assert.equal(faces().length, 3, 'the visible faces once each');
  // A cancel or Escape ends the box without selecting.
  viewer.clearSelection();
  renderer.send(pointer('pointerdown', 1, 1));
  renderer.send(pointer('pointermove', width - 1, height - 1));
  renderer.send(keyInput('keydown', 'Escape'));
  renderer.send(pointer('pointerup', width - 1, height - 1));
  assert.deepEqual(faces(), []);
  // A custom left orbit replaces the default box selection.
  viewer.bindings.mouseButtons.LEFT = 'orbit';
  drag([1, 1], [width - 1, height - 1]);
  assert.deepEqual(faces(), []);
  // With selectOnClick off, nothing selects.
  viewer.bindings.reset();
  viewer.set({ selectOnClick: false });
  drag([1, 1], [width - 1, height - 1]);
  assert.deepEqual(faces(), []);
});

test('datums are overlay shapes that can change and go, and refuse what they cannot draw', () => {
  const { viewer, renderer } = make();
  const overlays = () => renderer.of('setOverlay') as Array<[string, unknown[] | null]>;
  const point = viewer.addPoint({ position: [1, 2, 3], label: 'P' });
  const [name, shapes] = overlays().at(-1) ?? [];
  assert.ok(name?.startsWith('datum:'));
  assert.deepEqual(
    (shapes as Array<{ type: string }>).map((s) => s.type),
    ['point', 'label'],
  );
  point.set({ position: [4, 5, 6], color: 'red' });
  const moved = overlays().at(-1)?.[1] as Array<{ position: number[]; style: { color: string } }>;
  assert.deepEqual(moved[0].position, [4, 5, 6]);
  assert.equal(moved[0].style.color, '#ff0000');
  // A quarter arc of radius 10 about z, from x: it ends on y.
  viewer.addArc({ centre: [0, 0, 0], normal: [0, 0, 1], start: [5, 0, 0], radius: 10, angle: 90 });
  const arc = (overlays().at(-1)?.[1] as Array<{ points: number[][] }>)[0].points;
  assert.deepEqual(arc[0].map(Math.round), [10, 0, 0]);
  assert.deepEqual(arc.at(-1)?.map(Math.round), [0, 10, 0]);
  viewer.addPlane({ origin: [0, 0, 0], normal: [0, 0, 1], size: 20 });
  const plane = (overlays().at(-1)?.[1] as Array<{ type: string; points: number[][] }>)[0];
  assert.equal(plane.type, 'polygon');
  assert.ok(
    plane.points.every((p) => p[2] === 0 && Math.abs(p[0]) === 10 && Math.abs(p[1]) === 10),
  );
  viewer.addMesh({
    positions: [0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1],
    triangles: [0, 1, 2, 0, 1, 3],
  });
  assert.equal((overlays().at(-1)?.[1] as unknown[]).length, 2);
  viewer.addLine({
    points: [
      [0, 0, 0],
      [1, 1, 1],
    ],
    arrows: 'end',
  });
  point.remove();
  assert.deepEqual(overlays().at(-1), [name, null]);
  for (const bad of [
    () => viewer.addPoint({ position: [0, 0] as never }),
    () => viewer.addLine({ points: [[0, 0, 0]] }),
    () => viewer.addArc({ centre: [0, 0, 0], normal: [0, 0, 1], start: [0, 0, 5], radius: 1 }),
    () => viewer.addPlane({ origin: [0, 0, 0], normal: [0, 0, 0] }),
    () => viewer.addMesh({ positions: [0, 0, 0], triangles: [0, 1, 2] }),
    () => viewer.addPoint({ position: [0, 0, 0], opacity: 2 }),
  ]) {
    assert.throws(bad, ViewerError);
  }
});

test('a tour shows its steps, and puts the styles and selection back when it stops', async () => {
  const { viewer, renderer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'a');
  const a = viewer.shown.find('a') as Instance;
  a.style({ color: '#00ff00' });
  const seen: number[] = [];
  const tour = viewer.addTour(
    [
      { title: 'Front', view: 'front', style: [{ target: a, style: { color: '#ff0000' } }] },
      {
        title: 'Top',
        view: 'top',
        select: [a],
        overlays: [
          { type: 'point', position: [0, 0, 0], diameter: 6, style: { color: '#000000' } },
        ],
      },
    ],
    { panel: false, onStep: (i) => seen.push(i) },
  );
  assert.equal(tour.step, -1);
  tour.go(0);
  assert.equal((a.style() as { color: string }).color, '#ff0000');
  assert.deepEqual(
    [...viewer.camera.direction].map((v) => Math.round(v) + 0),
    [0, 1, 0],
  );
  tour.next();
  assert.equal((a.style() as { color: string }).color, '#00ff00', "step 1's style goes with it");
  assert.equal(viewer.selection.length, 1);
  assert.equal(tour.next().step, 1, 'at the last step, next stays');
  tour.stop();
  assert.equal(viewer.selection.length, 0);
  assert.equal(renderer.of('setOverlay').at(-1)?.[1], null);
  assert.deepEqual(seen, [0, 1, 1, -1]);
  assert.throws(() => tour.go(2), ViewerError);
  assert.throws(() => viewer.addTour([]), ViewerError);
});

test('a tour puts back only what its step styled, and goes with the viewer', async () => {
  const { viewer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'a');
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'b', {
    at: [golf.Location.translation(20, 0, 0)],
  });
  const a = viewer.shown.find('a') as Instance;
  const b = viewer.shown.find('b') as Instance;
  const tour = viewer.addTour([{ style: [{ target: a, style: { color: '#ff0000' } }] }], {
    panel: false,
  });
  tour.go(0);
  // A change the page makes while the tour is open stays when it stops.
  b.style({ color: '#0000ff' });
  tour.stop();
  assert.equal((b.style() as { color: string }).color, '#0000ff');
  assert.notEqual((a.style() as { color: string }).color, '#ff0000');
  tour.go(0);
  viewer.dispose();
  assert.equal(tour.step, -1, 'disposing the viewer stops and removes its tours');
});

test('a tour puts back only the options its step set, on the targets it styled', async () => {
  const { viewer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'a');
  const a = viewer.shown.find('a') as Instance;
  a.style({ color: '#00ff00' });
  const tour = viewer.addTour([{ style: [{ target: a, style: { color: '#ff0000' } }] }], {
    panel: false,
  });
  tour.go(0);
  a.style({ opacity: 0.5 });
  tour.stop();
  const s = a.style() as { color: string; opacity: number };
  assert.equal(s.color, '#00ff00', 'the colour the step set is put back');
  assert.equal(s.opacity, 0.5, 'an option the page set during the tour stays');
});

test('a face an edit takes away leaves the selection', async () => {
  const { viewer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'a');
  const a = viewer.shown.find('a') as Instance;
  const last = a.faceIds.at(-1) as string;
  viewer.select(a.faces(last));
  assert.equal(viewer.selection.length, 1);
  await viewer.show(golf.Part.cylinder(4, 10), 'a');
  assert.ok(
    !(viewer.shown.find('a') as Instance).faceIds.includes(last),
    'the edit took the face away',
  );
  assert.equal(viewer.selection.length, 0);
});

test('a fit to a node takes in only its own model', async () => {
  const { viewer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'a');
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'a', {
    model: 'far',
    at: [golf.Location.translation(1000, 0, 0)],
  });
  const near = viewer.shown.find('a') as Instance;
  viewer.camera.setView('front', { fit: near.parent ?? near });
  assert.ok(Math.abs(viewer.camera.target.toArray()[0]) < 1e-6);
  const box = (viewer.models.find((m) => m.name === 'far') as Model).node(near.path).bounds();
  assert.ok(box && Math.abs(box.min[0] - 995) < 1e-6, JSON.stringify(box));
});

test('a part taken out of a model leaves the selection', async () => {
  const { viewer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'a');
  const changes: unknown[] = [];
  viewer.on('selectionchange', (e) => changes.push(e));
  viewer.select(viewer.shown.find('a') as Instance);
  await viewer.remove('a');
  assert.equal(viewer.selection.length, 0);
  assert.equal(changes.length, 2);
});

test('keyframes refuse a time that is not a number', async () => {
  const { viewer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'a');
  const a = viewer.shown.find('a') as Instance;
  assert.throws(
    () =>
      viewer.animate(
        a,
        [
          { at: Number.NaN, opacity: 1 },
          { at: 1, opacity: 0 },
        ],
        { duration: 100 },
      ),
    ViewerError,
  );
});

test('the summary counts copies of a name once, and lists at most eight names', async () => {
  const { viewer } = make();
  await viewer.show(golf.Part.cuboid(1, 1, 1), 'washer');
  await viewer.show(golf.Part.cuboid(1, 1, 1), 'washer-2');
  await viewer.show(golf.Part.cuboid(1, 1, 1), 'bolt-2');
  for (const n of 'cdefghij') await viewer.show(golf.Part.cuboid(1, 1, 1), n);
  assert.equal(
    viewer.summary,
    'Shows 1 model. shown: 11 parts, washer (2 times), bolt-2, c, d, e, f, g, h, and 2 other names.',
  );
});

test('the summary names the models and their parts, the sections and the selection', async () => {
  const { viewer } = make();
  assert.equal(viewer.summary, 'Shows no model.');
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'block');
  await viewer.show(golf.Part.cylinder(2, 10), 'pin', {
    at: [golf.Location.translation(20, 0, 0), golf.Location.translation(30, 0, 0)],
  });
  viewer.addSection({ plane: [0, 0, 1, 2] });
  viewer.select(viewer.shown.find('block') as Instance);
  assert.equal(
    viewer.summary,
    'Shows 1 model. shown: 3 parts, block, pin (2 times). Cut by 1 section. Selected: block.',
  );
});

test('the default wheel zooms with or without Ctrl', () => {
  const { viewer, renderer } = make();
  try {
    viewer.set({ motionSmoothing: 'none' });
    const before = viewer.camera.height;
    renderer.send(wheelInput(10, 10, 100));
    const plain = viewer.camera.height;
    assert.notEqual(plain, before);
    renderer.send(wheelInput(10, 10, 100, { ctrlKey: true }));
    assert.notEqual(viewer.camera.height, plain);
  } finally {
    viewer.dispose();
  }
});

test('keyframes ease numbers, triples and colours, and repeat', async () => {
  const { viewer, renderer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'a');
  const a = viewer.shown.find('a') as Instance;
  const run = viewer.animate(
    a,
    [
      { at: 0, opacity: 1, color: '#000000', position: [0, 0, 0] },
      { at: 0.5, opacity: 0.5 },
      { at: 1, opacity: 0, color: '#ff0000', position: [0, 0, 10] },
    ],
    { duration: 100, repeat: 2 },
  );
  const now = () => a.style() as { opacity: number; color: string; position: number[] };
  renderer.tick(1000);
  renderer.tick(1025);
  assert.ok(Math.abs(now().opacity - 0.75) < 1e-9, `${now().opacity}`);
  assert.equal(now().color, '#400000');
  assert.deepEqual(now().position, [0, 0, 2.5]);
  renderer.tick(1150);
  assert.ok(Math.abs(now().opacity - 0.5) < 1e-9, 'the second run is half way');
  renderer.tick(1200);
  assert.equal(now().opacity, 0);
  assert.equal(renderer.steps.length, 0, 'it ends after two runs');
  run.stop();
  assert.throws(() => viewer.animate(a, [{ at: 0 }], { duration: 1 }), ViewerError);
  assert.throws(() => viewer.animate(a, [{ at: 0.5 }, { at: 0.2 }], { duration: 1 }), ViewerError);
  assert.throws(() => viewer.animate(a, [{ at: 0 }, { at: 1 }], { duration: 0 }), ViewerError);
});

test('difference and intersection are golf Booleans of two instances where they are drawn', async () => {
  const { viewer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'a');
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'b');
  const a = viewer.shown.find('a') as Instance;
  const b = viewer.shown.find('b') as Instance;
  // b moved half its width by a style: they share half of a.
  b.style({ position: [5, 0, 0] });
  const volumeOf = async (instance: Instance) => {
    const { volume } = await instance.info();
    assert.ok(typeof volume === 'number', 'the info has a volume');
    return volume;
  };
  const cut = await viewer.difference(a, b);
  const left = cut.find('a-minus-b') as Instance;
  const leftVolume = await volumeOf(left);
  assert.ok(Math.abs(leftVolume - 500) < 1e-6, `${leftVolume}`);
  const both = await viewer.intersection(a, b, { name: 'shared' });
  const shared = both.find('shared') as Instance;
  assert.ok(Math.abs((await volumeOf(shared)) - 500) < 1e-6);
  assert.equal(both.name, 'comparison');
  await assert.rejects(() => viewer.difference(a, 7 as never), ViewerError);
});

test('a getter fork finds its source until it is shown under its own name', async () => {
  const { viewer } = make();
  const box = golf.Part.cuboid(4, 5, 6);
  const model = await viewer.show(box, 'left');
  const left = model.instance('/0').part;
  assert.ok('fork' in left);
  assert.deepEqual(
    model.instancesOf(left).map((i) => i.path),
    ['/0'],
  );
  await viewer.show(left, 'right');
  assert.deepEqual(
    model.instancesOf(left).map((i) => i.path),
    ['/1'],
  );
  const edited = golf.Part.sphere(2);
  await model.replace(left, edited);
  left.set_name('independent');
  left.free();
  assert.deepEqual(
    model.instancesOf(edited).map((i) => i.path),
    ['/1'],
  );
  assert.deepEqual(
    model.instancesOf(box).map((i) => i.path),
    ['/0'],
  );
  viewer.dispose();
});

test('a show captures its version before awaiting and ambiguous definitions need a name', async () => {
  const { viewer } = make();
  const box = golf.Part.cuboid(4, 5, 6);
  const first = viewer.show(box, 'blank');
  box.move_by(golf.Location.translation(20, 0, 0));
  const second = viewer.show(box, 'placed');
  await first;
  const model = await second;
  const blank = model.instance('/0').part;
  assert.ok('fork' in blank);
  assert.equal(blank.bounding_box().min()[0], -2);
  assert.deepEqual(
    model.instancesOf(box).map((i) => i.path),
    ['/1'],
  );
  await viewer.show(box, 'copy');
  const ambiguous = /placed.*copy.*definition name as a string/;
  assert.throws(() => model.instancesOf(box), ambiguous);
  await assert.rejects(model.replace(box, blank), ambiguous);
  await model.replace('placed', blank);
  assert.deepEqual(
    model.instancesOf(box).map((i) => i.path),
    ['/2'],
  );
  blank.free();
  viewer.dispose();
});

test('a rename distinguishes shown definitions on the same stream', async () => {
  const { viewer } = make();
  const box = golf.Part.cuboid(4, 5, 6);
  box.set_name('rough');
  const model = await viewer.show(box, 'first');
  const key = box.revision_id();
  box.set_name('finished');
  await viewer.show(box, 'second');
  assert.notEqual(box.revision_id(), key);
  assert.deepEqual(
    model.instancesOf(box).map((i) => i.path),
    ['/1'],
  );
  const sphere = golf.Part.sphere(2);
  await model.replace(box, sphere);
  assert.deepEqual(
    model.instancesOf(sphere).map((i) => i.path),
    ['/1'],
  );
  viewer.dispose();
});
