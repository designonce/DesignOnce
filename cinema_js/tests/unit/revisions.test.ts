// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { FakeRenderer } from '../../src/api/fake-renderer.ts';
import type { InstanceStyle } from '../../src/api/port.ts';
import {
  ADDED_COLOR,
  ADDED_OPACITY,
  ADDED_TINT,
  curveAt,
  mixColor,
  REMOVED_COLOR,
  REMOVED_OPACITY,
  REMOVED_TINT,
  revisionFrameEntries,
  SURFACE_FADE,
  transitionFrames,
} from '../../src/api/revisions.ts';
import { Session } from '../../src/api/session.ts';
import { createViewer } from '../../src/api/viewer.ts';
import { directTransport } from '../../src/kernel/client.ts';
import { createKernel } from '../../src/kernel/kernel.ts';
import { dataModuleLoader } from '../../src/kernel/module-loader.ts';
import { golf } from './golf.ts';

const pair = (common: readonly never[] = []) => ({
  common,
  removed: [] as never[],
  added: [] as never[],
  method: 'exact' as const,
  fallback: null,
  deviation: null,
  ignored: 0,
  totals: { common: 0, removed: 0, added: 0, net: 0 },
});

test('revision stops retain source styles; intermediate frames fade regions without changing authored styles', async () => {
  const port = new FakeRenderer();
  const session = new Session(async (s) => {
    s.host = createKernel(golf, 'page', dataModuleLoader);
    return directTransport(s.host);
  }, 'page');
  const viewer = createViewer({} as HTMLElement, { kernel: 'page' }, { session, port: () => port });
  const source = golf.Part.cuboid(10, 10, 10);
  source.set_face_colour(source.faces().to_array()[0], Float64Array.of(0, 0, 1));
  const bytes = golf.export_transfer(new golf.Group('root').with_part(source), 0.1, 15);
  const a = await viewer.load(bytes),
    b = await viewer.load(bytes);
  const shared = await viewer.load(bytes),
    removed = await viewer.load(bytes),
    added = await viewer.load(bytes);
  const path = viewer.nodes(a.name).find((n) => n.part !== undefined)?.path ?? '';
  const later = viewer.nodes(b.name).find((n) => n.part !== undefined)?.path ?? '';
  a.style({ color: '#224466' });
  b.style({ color: '#ccddee' });
  const options = {
    stops: [
      { key: 'a', label: 'A', objects: [a], base: { model: a.name, path } },
      { key: 'b', label: 'B', objects: [b], base: { model: b.name, path: later } },
    ],
    pairs: [{ ...pair(), common: [shared], removed: [removed], added: [added] }],
  };
  assert.equal(viewer.effectiveBaseColor(options.stops[0].base), '#224466');
  const events: Array<{ committed: boolean }> = [];
  viewer.on('revisionschange', (event) => events.push(event as { committed: boolean }));
  const faceId = viewer.nodes(added.name).find((n) => n.part !== undefined)?.path ?? '';
  added.instance(faceId).faces('Face(1v1)').style({ color: '#ff00ff' });
  shared
    .instance(
      (
        viewer.nodes(shared.name).find((n) => n.part !== undefined) ??
        assert.fail('missing shared part')
      ).path,
    )
    .faces('Face(1v1)')
    .style({ color: '#0000ff' });
  let treeRefreshes = 0;
  port.refreshAssemblyTree = () => {
    treeRefreshes++;
  };
  const slider = viewer.revisions(options);
  const near = (value: number | undefined, expected: number) =>
    value !== undefined && Math.abs(value - expected) < 1e-9;
  const row = (model: string) => {
    const calls = port.of('setStyles').filter((c) => c[0] === model);
    return (calls.at(-1)?.[2] as InstanceStyle[])[0];
  };
  await Promise.resolve();
  assert.equal(row(b.name).face.visible, true);
  assert.equal(row(b.name).faces.find((face) => face.id === 'Face(1v1)')?.style.color, '#ccddee');
  assert.equal(
    row(shared.name).faces.find((face) => face.id === 'Face(1v1)')?.style.color,
    '#0000ff',
  );
  assert.equal(row(a.name).face.visible, false);
  const treeHidden = (model: string) =>
    viewer.tree.rows.find((entry) => entry.target.model === model)?.effectiveHidden;
  assert.equal(treeHidden(a.name), false, 'temporary masks do not change tree visibility');
  assert.equal(treeHidden(b.name), false);
  for (const position of [0.25, 0.5, 0.75]) {
    const red = curveAt(REMOVED_OPACITY, position);
    const green = curveAt(ADDED_OPACITY, position);
    slider.setPosition(position);
    port.tick(0);
    await Promise.resolve();
    // Between the surface fades only the stops' edges are drawn: the prior's fade out with the
    // removed region, the latter's fade in with the added region.
    assert.equal(row(a.name).face.visible, false);
    assert.equal(row(a.name).pickable, false);
    assert.equal(row(a.name).edge.visible, true);
    assert.equal(row(a.name).edge.opacity, red);
    assert.equal(row(b.name).face.visible, false);
    assert.equal(row(b.name).edge.visible, true);
    assert.equal(row(b.name).edge.opacity, green);
    assert.equal(row(shared.name).face.color, mixColor('#224466', '#ccddee', position));
    assert.equal(row(shared.name).face.opacity, 1);
    assert.equal(row(removed.name).face.opacity, red);
    assert.equal(row(added.name).face.opacity, green);
    for (const region of [shared, removed, added]) {
      assert.equal(row(region.name).edge.visible, false, 'regions never draw edges');
      assert.equal(row(region.name).edge.opacity, 0);
    }
    assert.equal(treeHidden(a.name), false, 'a source drawing its edges stays visible');
    assert.equal(treeHidden(added.name), false, 'a partly transparent region remains visible');
    assert.equal(
      row(added.name).faces.find((face) => face.id === 'Face(1v1)')?.style.color,
      mixColor('#2eb842', '#ccddee', curveAt(ADDED_TINT, position)),
    );
    assert.equal(
      row(shared.name).faces.find((face) => face.id === 'Face(1v1)')?.style.color,
      mixColor('#224466', '#ccddee', position),
    );
  }
  assert.ok(treeRefreshes <= 3, 'tree refreshes are bounded across three drag frames');
  assert.equal(row(removed.name).face.color, '#db2924');
  assert.equal(
    row(added.name).face.color,
    mixColor('#2eb842', '#ccddee', curveAt(ADDED_TINT, 0.75)),
  );
  // A kind of region turned off by its badge draws nothing; the stops' edges are unchanged.
  slider.setPosition(0.5);
  port.tick(0);
  await Promise.resolve();
  assert.equal(row(added.name).face.visible, true);
  viewer.setRevisionRegion('added', false);
  port.tick(0);
  await Promise.resolve();
  assert.equal(row(added.name).face.visible, false, 'the setter repaints without slider input');
  assert.equal(row(added.name).edge.visible, false);
  assert.equal(row(removed.name).face.opacity, curveAt(REMOVED_OPACITY, 0.5));
  assert.equal(row(b.name).edge.opacity, curveAt(ADDED_OPACITY, 0.5));
  viewer.setRevisionRegion('removed', false);
  viewer.setRevisionRegion('common', false);
  slider.setPosition(0.6);
  port.tick(0);
  await Promise.resolve();
  for (const region of [shared, removed, added])
    assert.equal(row(region.name).face.visible, false, 'all regions off draws no region surface');
  assert.equal(row(a.name).edge.opacity, curveAt(REMOVED_OPACITY, 0.6));
  assert.equal(row(b.name).edge.opacity, curveAt(ADDED_OPACITY, 0.6));
  for (const region of ['added', 'removed', 'common'] as const)
    viewer.setRevisionRegion(region, true);
  // The stops' surfaces fade over the regions just after leaving a stop and just before the next.
  slider.setPosition(0.02);
  port.tick(0);
  await Promise.resolve();
  assert.ok(near(row(a.name).face.opacity, 0.6));
  assert.equal(row(a.name).face.visible, true);
  assert.equal(row(a.name).face.color, '#224466', 'the fading source keeps its own colour');
  assert.equal(row(shared.name).face.opacity, 1, 'the shared region is solid under it');
  assert.equal(row(b.name).face.visible, false);
  slider.setPosition(0.98);
  port.tick(0);
  await Promise.resolve();
  assert.ok(near(row(b.name).face.opacity, 0.6));
  assert.equal(
    row(b.name).edge.opacity,
    1,
    "the later source's edges are whole before its surfaces",
  );
  assert.equal(row(a.name).face.visible, false);
  assert.equal(row(a.name).edge.visible, false, "the earlier source's edges are gone");
  slider.setPosition(0, { commit: true });
  port.tick(0);
  await Promise.resolve();
  assert.equal(row(a.name).face.color, '#224466');
  assert.equal(row(a.name).faces.find((face) => face.id === 'Face(1v1)')?.style.color, '#224466');
  assert.equal(
    row(added.name).faces.find((face) => face.id === 'Face(1v1)')?.style.color,
    '#ff00ff',
  );
  assert.equal(row(removed.name).face.visible, false);
  assert.equal(treeHidden(added.name), false, 'the layer does not change tree visibility');
  assert.equal(treeHidden(a.name), false, 'source row is visible at its stop');
  assert.deepEqual(slider.state, { position: 0, from: 'a', to: 'a', fraction: 0 });
  assert.equal(events.at(-1)?.committed, true);
  const eventCount = events.length;
  slider.setPosition(0);
  slider.setPosition(-1);
  assert.equal(events.length, eventCount, 'unchanged and clamped positions do not emit');
  slider.setPosition(0, { commit: true });
  assert.equal(events.length, eventCount + 1, 'commits still emit at the same position');
  viewer.setDisplayLayer('page', [{ target: a, style: { color: '#123456', hidden: true } }]);
  assert.equal(row(a.name).face.color, '#123456', 'an omitted revision color keeps a prior layer');
  assert.equal(row(a.name).face.visible, false, 'a revision stop cannot undo an earlier hide');
  viewer.setDisplayLayer('page', null);
  slider.dispose();
  await new Promise((resolve) => setImmediate(resolve));
  assert.equal(row(added.name).face.visible, true);
  assert.equal(a.style()?.color, '#224466');
  assert.equal(b.style()?.color, '#ccddee');
  assert.throws(() => viewer.revisions({ ...options, pairs: [] }));
  assert.throws(() => viewer.revisions({ ...options, position: NaN }));
  assert.throws(() =>
    viewer.revisions({ ...options, stops: [options.stops[0], options.stops[0]] }),
  );
  assert.throws(() =>
    viewer.revisions({
      ...options,
      stops: [
        {
          ...options.stops[0],
          base: {
            model: shared.name,
            path: (
              viewer.nodes(shared.name).find((n) => n.part !== undefined) ??
              assert.fail('missing shared part')
            ).path,
          },
        },
        options.stops[1],
      ],
    }),
  );
  const occurrence = (model: typeof a) =>
    model.node(
      (viewer.nodes(model.name).find((n) => n.part !== undefined) ?? assert.fail('missing part'))
        .path,
    );
  const packed = viewer.revisions({
    stops: [
      { key: 'a', label: 'A', objects: [occurrence(a)], base: options.stops[0].base },
      { key: 'b', label: 'B', objects: [occurrence(b)], base: options.stops[1].base },
    ],
    pairs: [
      {
        ...pair(),
        common: [occurrence(shared)],
        removed: [occurrence(removed)],
        added: [occurrence(added)],
      },
    ],
  });
  packed.setPosition(0.5);
  port.tick(0);
  await Promise.resolve();
  assert.equal(row(removed.name).face.opacity, 0.65);
  packed.setSuspended('playback', true);
  packed.setSuspended('presentation', true);
  port.tick(0);
  await Promise.resolve();
  assert.equal(row(a.name).face.visible, true);
  packed.setSuspended('playback', false);
  port.tick(0);
  await Promise.resolve();
  assert.equal(row(a.name).face.visible, true, 'presentation still suspends');
  packed.setSuspended('presentation', false);
  port.tick(0);
  await Promise.resolve();
  assert.equal(row(a.name).face.visible, false);
  assert.equal(viewer.revisions(null), null);
  await new Promise((resolve) => setImmediate(resolve));
  assert.equal(row(a.name).face.visible, true);

  // An old queued callback must not prevent a new controller from painting.
  viewer.setDisplayLayer('page', [{ target: b, style: { color: '#123456', hidden: true } }]);
  const old = viewer.revisions(options);
  assert.equal(row(b.name).face.color, '#123456', 'a stop omits undefined colour keys');
  assert.equal(row(b.name).face.visible, false, 'a stop does not clear an earlier hide');
  viewer.setDisplayLayer('page', null);
  old.setPosition(0.25);
  const replacement = viewer.revisions(options);
  replacement.setPosition(0.5, { commit: true });
  port.tick(0);
  await Promise.resolve();
  assert.equal(row(added.name).face.opacity, 0.65);
  replacement.setPosition(0.25);
  const suspended = viewer.revisions(options);
  let revisionPaints = 0;
  const origSetDisplayLayer = viewer.setDisplayLayer.bind(viewer);
  viewer.setDisplayLayer = ((
    name: string,
    entries: Parameters<typeof viewer.setDisplayLayer>[1],
  ) => {
    if (name === 'revisions') revisionPaints += 1;
    return origSetDisplayLayer(name, entries);
  }) as typeof viewer.setDisplayLayer;
  suspended.setSuspended('presentation', false);
  suspended.setSuspended('playback', false);
  assert.equal(revisionPaints, 0, 'no-op setSuspended(false) does not paint');
  suspended.setSuspended('presentation', true);
  assert.equal(revisionPaints, 1, 'changing to suspended paints once');
  suspended.setSuspended('presentation', true);
  assert.equal(revisionPaints, 1, 'repeated setSuspended(true) does not paint again');
  viewer.setDisplayLayer = origSetDisplayLayer;
  port.tick(0);
  await Promise.resolve();
  assert.equal(row(a.name).face.visible, true);
  suspended.dispose();

  const c = await viewer.load(bytes);
  c.style({ color: '#334455' });
  const third = viewer.revisions({
    stops: [
      ...options.stops,
      {
        key: 'c',
        label: 'C',
        objects: [c],
        base: {
          model: c.name,
          path: (
            viewer.nodes(c.name).find((n) => n.part !== undefined) ??
            assert.fail('missing third part')
          ).path,
        },
      },
    ],
    pairs: [options.pairs[0], { ...options.pairs[0] }],
    position: 1.5,
  });
  await Promise.resolve();
  assert.equal(
    row(shared.name).face.color,
    mixColor('#ccddee', '#334455', 0.5),
    'the second pair turns from its earlier source to its later one',
  );
  assert.equal(row(b.name).edge.opacity, 0.65, 'the second pair fades its earlier source');
  third.setPosition(2);
  port.tick(0);
  await Promise.resolve();
  assert.equal(row(c.name).face.color, '#334455');
  assert.equal(row(c.name).face.visible, true);
  third.dispose();
  shared.style({ color: '#112233' });
  removed.style({ color: '#445566' });
  added.style({ color: '#778899' });
  const perRegion = viewer.revisions({
    stops: options.stops.map(({ key, label, objects }) => ({ key, label, objects })),
    pairs: options.pairs,
    position: 0.1,
  });
  assert.equal(row(shared.name).face.color, '#112233');
  assert.equal(
    row(removed.name).face.color,
    mixColor('#445566', REMOVED_COLOR, curveAt(REMOVED_TINT, 0.1)),
  );
  perRegion.setPosition(0.9);
  port.tick(0);
  assert.equal(row(added.name).face.color, '#778899');
  perRegion.dispose();
  viewer.dispose();
});

test('the slider shows only its stop and can be turned off to give the scene back', async () => {
  const port = new FakeRenderer();
  const session = new Session(async (s) => {
    s.host = createKernel(golf, 'page', dataModuleLoader);
    return directTransport(s.host);
  }, 'page');
  const viewer = createViewer({} as HTMLElement, { kernel: 'page' }, { session, port: () => port });
  const bytes = golf.export_transfer(
    new golf.Group('root').with_part(golf.Part.cuboid(10, 10, 10)),
    0.1,
    15,
  );
  const [a, b, added, other] = [
    await viewer.load(bytes),
    await viewer.load(bytes),
    await viewer.load(bytes),
    await viewer.load(bytes),
  ];
  const base = (model: typeof a) => ({
    model: model.name,
    path: viewer.nodes(model.name).find((n) => n.part !== undefined)?.path ?? '',
  });
  const slider = viewer.revisions({
    stops: [
      { key: 'a', label: 'A', objects: [a], base: base(a) },
      { key: 'b', label: 'B', objects: [b], base: base(b) },
    ],
    pairs: [{ ...pair(), added: [added] }],
    position: 0,
  });
  const shown = async (model: typeof a) => {
    port.tick(0);
    await new Promise((resolve) => setImmediate(resolve));
    const calls = port.of('setStyles').filter((c) => c[0] === model.name);
    return (calls.at(-1)?.[2] as InstanceStyle[])[0].face.visible;
  };
  assert.equal(await shown(a), true);
  for (const model of [b, added, other])
    assert.equal(await shown(model), false, 'a stop hides every model but its own');
  slider.setPosition(0.5);
  assert.equal(await shown(other), false, 'between stops an unrelated model is hidden');
  const late = await viewer.load(bytes);
  assert.equal(await shown(late), false, 'a model loaded later is hidden too');

  assert.equal(viewer.revisionsShown, true);
  viewer.setRevisionsShown(false);
  for (const model of [a, b, other, late])
    assert.equal(await shown(model), true, 'off, the slider leaves visibility to the user');
  assert.equal(await shown(added), false, 'off, the regions stay hidden');
  other.visible = false;
  assert.equal(await shown(other), false, 'off, a hide by the user applies');
  other.visible = true;
  const again = viewer.revisions({
    stops: [
      { key: 'a', label: 'A', objects: [a], base: base(a) },
      { key: 'b', label: 'B', objects: [b], base: base(b) },
    ],
    pairs: [{ ...pair(), added: [added] }],
    position: 1,
  });
  assert.equal(await shown(a), true, 'a new slider keeps the comparison off');
  viewer.setRevisionsShown(true);
  assert.equal(await shown(a), false);
  assert.equal(await shown(b), true);
  assert.throws(() => viewer.setRevisionsShown('no' as unknown as boolean));
  again.dispose();
  viewer.dispose();
});

test('transition frames meet the stops without a jump', () => {
  const near = (a: number | undefined, b: number) =>
    assert.ok(Math.abs((a ?? 1) - b) < 1e-6, `${a} is not ${b}`);
  for (const u of [1e-9, 0.01, 0.02, SURFACE_FADE, 0.1, 0.5, 0.9, 0.98, 1 - 1e-9]) {
    const at = transitionFrames(u, '#224466', '#ccddee');
    near(at.prior.edgeOpacity, at.removed.faceOpacity ?? 1);
    near(at.removed.faceOpacity, curveAt(REMOVED_OPACITY, u));
    near(at.latter.edgeOpacity, at.added.faceOpacity ?? 1);
    near(at.added.faceOpacity, curveAt(ADDED_OPACITY, u));
    near(at.common.faceOpacity, 1);
    for (const region of [at.common, at.removed, at.added]) near(region.edgeOpacity, 0);
    near(at.prior.faceOpacity, Math.max(0, 1 - u / SURFACE_FADE));
    near(at.latter.faceOpacity, Math.max(0, (u - 1 + SURFACE_FADE) / SURFACE_FADE));
    assert.equal(at.prior.color, undefined, "a stop's own colours are kept");
    assert.equal(at.latter.color, undefined);
  }
  const start = transitionFrames(1e-9, '#224466', '#ccddee');
  near(start.prior.faceOpacity, 1);
  assert.equal(start.common.color, '#224466');
  assert.equal(start.removed.color, '#224466');
  const end = transitionFrames(1 - 1e-9, '#224466', '#ccddee');
  near(end.latter.faceOpacity, 1);
  assert.equal(end.common.color, '#ccddee');
  assert.equal(end.added.color, '#ccddee');
  near(transitionFrames(SURFACE_FADE, '#224466', '#ccddee').prior.faceOpacity, 0);
  near(transitionFrames(1 - SURFACE_FADE, '#224466', '#ccddee').latter.faceOpacity, 0);
  // While a stop's own surfaces fade, the regions under them are already as the stop shows them:
  // the removed material solid, the added material solid and in the later base colour.
  for (const u of [1e-9, SURFACE_FADE / 2, SURFACE_FADE]) {
    near(transitionFrames(u, '#224466', '#ccddee').removed.faceOpacity, 1);
    near(transitionFrames(u, '#224466', '#ccddee').prior.edgeOpacity, 1);
  }
  for (const u of [1 - SURFACE_FADE, 1 - SURFACE_FADE / 2, 1 - 1e-9]) {
    const at = transitionFrames(u, '#224466', '#ccddee');
    near(at.added.faceOpacity, 1);
    near(at.latter.edgeOpacity, 1);
    near(at.removed.faceOpacity, 0);
    assert.equal(at.added.color, '#ccddee');
  }
});

test('the transition curves hold their values at their points and never turn back', () => {
  const near = (a: number | undefined, b: number, what: string) =>
    assert.ok(Math.abs((a ?? 1) - b) < 1e-9, `${what}: ${a} is not ${b}`);
  const frames = (u: number) => transitionFrames(u, '#000000', '#ffffff');
  for (const [u, value] of [
    [0, 1],
    [0.1, 1],
    [0.2, 1],
    [0.35, 0.825],
    [0.5, 0.65],
    [0.65, 0.325],
    [0.8, 0],
    [0.9, 0],
    [1, 0],
  ])
    near(frames(u).removed.faceOpacity, value, `removed opacity at ${u}`);
  for (const [u, value] of [
    [0, 0],
    [0.15, 0],
    [0.325, 0.325],
    [0.5, 0.65],
    [0.625, 0.825],
    [0.75, 1],
    [1, 1],
  ])
    near(frames(u).added.faceOpacity, value, `added opacity at ${u}`);
  near(curveAt(REMOVED_TINT, 0.2), 0.5, 'removed tint at its middle');
  assert.equal(frames(0.4).removed.color, REMOVED_COLOR, 'removed material is red by 0.4');
  assert.equal(frames(0.5).added.color, ADDED_COLOR, 'added material is green until the middle');
  assert.equal(frames(0.9).added.color, '#ffffff', 'added material is its later colour by 0.9');
  near(curveAt(ADDED_TINT, 0.7), 0.5, 'added tint at its middle');
  // Each curve moves one way only, with a slope that is zero at its points: no corners.
  for (const [curve, sign] of [
    [REMOVED_OPACITY, -1],
    [ADDED_OPACITY, 1],
    [REMOVED_TINT, 1],
    [ADDED_TINT, 1],
  ] as const) {
    let previous = curveAt(curve, 0);
    for (let i = 1; i <= 1000; i++) {
      const value = curveAt(curve, i / 1000);
      assert.ok(sign * (value - previous) >= -1e-12, `${curve} turns back at ${i / 1000}`);
      previous = value;
    }
    for (const [u] of curve) {
      const h = 1e-6;
      const slope = (curveAt(curve, u + h) - curveAt(curve, u - h)) / (2 * h);
      assert.ok(Math.abs(slope) < 1e-4, `slope ${slope} at ${u}`);
    }
  }
});

test('a slider move draws its object moved only while the comparison is shown', async () => {
  const port = new FakeRenderer();
  const session = new Session(async (s) => {
    s.host = createKernel(golf, 'page', dataModuleLoader);
    return directTransport(s.host);
  }, 'page');
  const viewer = createViewer({} as HTMLElement, { kernel: 'page' }, { session, port: () => port });
  const bytes = golf.export_transfer(
    new golf.Group('root').with_part(golf.Part.cuboid(10, 10, 10)),
    0.1,
    15,
  );
  const [a, b] = [await viewer.load(bytes), await viewer.load(bytes)];
  const base = (model: typeof a) => ({
    model: model.name,
    path: viewer.nodes(model.name).find((n) => n.part !== undefined)?.path ?? '',
  });
  const placed = async () => {
    port.tick(0);
    await new Promise((resolve) => setImmediate(resolve));
    const calls = port.of('setStyles').filter((c) => c[0] === b.name);
    return (calls.at(-1)?.[2] as InstanceStyle[])[0].matrix[12];
  };
  const at = await placed();
  const shift = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 100, 0, 0, 1];
  const options = {
    stops: [
      { key: 'a', label: 'A', objects: [a], base: base(a) },
      { key: 'b', label: 'B', objects: [b], base: base(b) },
    ],
    pairs: [{ ...pair(), added: [b] }],
    moves: [{ object: b, transform: shift }],
  };
  assert.throws(
    () => viewer.revisions({ ...options, moves: [{ object: b, transform: [1] }] }),
    /finite rigid 4×4 placement/,
  );
  assert.throws(
    () =>
      viewer.revisions({ ...options, moves: [{ object: b, transform: [2, ...shift.slice(1)] }] }),
    /finite rigid 4×4 placement/,
  );
  const camera = viewer.camera as unknown as { fit: (...args: unknown[]) => void };
  const fit = camera.fit;
  camera.fit = () => {
    throw new Error('fit failed');
  };
  assert.throws(() => viewer.revisions(options), /fit failed/);
  assert.equal(await placed(), at, 'a failed fit clears the moves layer');
  camera.fit = fit;
  const slider = viewer.revisions(options);
  assert.equal(await placed(), at + 100, 'the moved object is drawn moved');
  assert.equal(b.bounds()?.min[0], (a.bounds()?.min[0] ?? 0) + 100, 'and measured where drawn');
  slider.setPosition(0.5);
  assert.equal(await placed(), at + 100, 'a region also stays moved during comparison');
  slider.setPosition(1);
  assert.equal(await placed(), at + 100);
  viewer.setRevisionsShown(false);
  assert.equal(await placed(), at, 'off, the object is back in its own place');
  viewer.setRevisionsShown(true);
  assert.equal(await placed(), at + 100);
  slider.setSuspended('playback', true);
  assert.equal(await placed(), at, 'suspended, the object is in its own place');
  slider.setSuspended('playback', false);
  assert.equal(await placed(), at + 100);
  slider.dispose();
  assert.equal(await placed(), at, 'disposal puts it back');
  assert.equal(b.bounds()?.min[0], a.bounds()?.min[0]);
  viewer.dispose();
});

test('node moves replace model moves at every stop and fit the moved bounds', async () => {
  const port = new FakeRenderer();
  const session = new Session(async (s) => {
    s.host = createKernel(golf, 'page', dataModuleLoader);
    return directTransport(s.host);
  }, 'page');
  const viewer = createViewer({} as HTMLElement, { kernel: 'page' }, { session, port: () => port });
  const bytes = golf.export_transfer(
    new golf.Group('root').with_part(golf.Part.cuboid(10, 10, 10)),
    0.1,
    15,
  );
  const a = await viewer.load(bytes);
  const b = await viewer.load(bytes);
  const node = b.node(
    viewer.nodes(b.name).find((n) => n.part !== undefined)?.path ?? assert.fail('missing part'),
  );
  const original = node.bounds() ?? assert.fail('missing bounds');
  const shift = (x: number) => [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, x, 0, 0, 1];
  const camera = viewer.camera as unknown as {
    fit: (target: { bounds: () => { min: number[]; max: number[] } }) => void;
  };
  const fit = camera.fit;
  const fitted: { min: number[]; max: number[] }[] = [];
  camera.fit = (target) => {
    fitted.push(target.bounds());
    fit.call(camera, target);
  };
  const options = {
    stops: [
      { key: 'a', label: 'A', objects: [a] },
      { key: 'b', label: 'B', objects: [b] },
    ],
    pairs: [pair()],
    position: 0,
    moves: [
      { object: b, transform: shift(100) },
      { object: node, transform: shift(-100) },
    ],
  };
  const placed = async () => {
    port.tick(0);
    await new Promise((resolve) => setImmediate(resolve));
    const calls = port.of('setStyles').filter((c) => c[0] === b.name);
    return (calls.at(-1)?.[2] as InstanceStyle[])[0].matrix[12];
  };
  const at = await placed();
  const slider = viewer.revisions(options);
  assert.equal(fitted.length, 1);
  assert.ok(fitted[0].min[0] <= original.min[0] - 100, 'fit includes the moved node');
  assert.ok(fitted[0].max[0] >= original.max[0], 'fit includes the before model');
  assert.equal(await placed(), at - 100, 'the node move applies at Before');
  slider.setPosition(0.5);
  assert.equal(
    await placed(),
    at - 100,
    'the node move replaces, not composes with, the model move',
  );
  slider.setPosition(0.75);
  assert.equal(await placed(), at - 100);
  slider.setPosition(1);
  assert.equal(await placed(), at - 100, 'the node move still applies at After');
  slider.setPosition(0);
  assert.equal(await placed(), at - 100, 'the node move also applies at Before');
  viewer.setRevisionsShown(false);
  assert.equal(await placed(), at);
  viewer.setRevisionsShown(true);
  assert.equal(await placed(), at - 100);
  slider.setSuspended('playback', true);
  assert.equal(await placed(), at);
  slider.setSuspended('playback', false);
  assert.equal(await placed(), at - 100);
  slider.dispose();
  assert.equal(await placed(), at);
  viewer.dispose();
});

test('a region that is a stop part keeps its edges between stops', () => {
  // As in an assembly comparison: the regions are the two stops' own parts.
  const kept = { model: 'a', path: '/kept' };
  const gone = { model: 'a', path: '/gone' };
  const added = { model: 'b', path: '/new' };
  const [a, b] = [{ model: 'a' }, { model: 'b' }] as never[];
  const objects = new Map<unknown, { model: string; path: string }>([
    [a, { model: 'a', path: '' }],
    [b, { model: 'b', path: '' }],
    [kept, kept],
    [gone, gone],
    [added, added],
  ]);
  const parts: Record<string, { path: string; part: string }[]> = {
    a: [
      { path: '/kept', part: 'p' },
      { path: '/gone', part: 'p' },
    ],
    b: [{ path: '/new', part: 'p' }],
  };
  const frame = (position: number, shown: boolean) =>
    revisionFrameEntries(
      [
        { key: 'a', label: 'A', objects: [a] },
        { key: 'b', label: 'B', objects: [b] },
      ],
      [{ ...pair(), common: [kept as never], removed: [gone as never], added: [added as never] }],
      position,
      new Set(['a', 'b']),
      objects as never,
      { added: true, removed: true, common: true },
      shown,
      false,
      (model, path) => parts[model].filter((n) => n.path.startsWith(path)),
      (model, path) => ({ model, path }) as never,
      () => '#808080',
    );
  const entries = frame(0.5, true);
  const edges = (path: string) =>
    entries.find((e) => (e.target as unknown as { path: string }).path === path)?.style
      .edgeOpacity as number;
  assert.equal(edges('/kept'), 1, 'a shared part keeps its edges');
  assert.equal(edges('/gone'), curveAt(REMOVED_OPACITY, 0.5), 'removed edges fade with it');
  assert.equal(edges('/new'), curveAt(ADDED_OPACITY, 0.5), 'added edges appear with it');
  // With the comparison off, regions that are the models' own parts are ordinary geometry.
  assert.deepEqual(frame(0.5, false), [], "comparison off hides none of the models' parts");
});
