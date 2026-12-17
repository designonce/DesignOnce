// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { Scene, type WebGLRenderer } from 'three';
import { edgeDisplayStyles } from '../../src/api/display-layer.ts';
import { FakeRenderer } from '../../src/api/fake-renderer.ts';
import { type Instance, Model } from '../../src/api/model.ts';
import type { CapturedFrame, RenderPort, SectionDraw } from '../../src/api/port.ts';
import {
  applyDisplay,
  applyModelDisplay,
  applyRender,
  CAPTURE_SAMPLES,
  captureRenderTiles,
  cuts,
  type DisplayRecord,
  drawRender,
  linearToHex,
  RENDER_RECIPE,
  renderCamera,
} from '../../src/api/render-request.ts';
import { Session } from '../../src/api/session.ts';
import { createViewer } from '../../src/api/viewer.ts';
import { cameraState } from '../../src/core/camera.ts';
import { ViewerError } from '../../src/core/errors.ts';
import { look } from '../../src/core/look.ts';
import { directTransport } from '../../src/kernel/client.ts';
import { createKernel } from '../../src/kernel/kernel.ts';
import { dataModuleLoader } from '../../src/kernel/module-loader.ts';
import { createPresenter } from '../../src/present/present.ts';
import { Sections } from '../../src/render/sections.ts';
import { nextEdgeDisplay } from '../../src/ui/cube-icons.ts';
import { golf } from './golf.ts';

const make = () => {
  const session = new Session(async (s) => {
    s.host = createKernel(golf, 'page', dataModuleLoader);
    return directTransport(s.host);
  }, 'page');
  const renderer = new FakeRenderer();
  const viewer = createViewer(
    {} as HTMLElement,
    { kernel: 'page' },
    { session, port: () => renderer },
  );
  return { viewer, renderer };
};

test('edge display cycles and wireframe overrides copies of instance and face styles', () => {
  const modes = ['visible', 'hidden', 'wireframe', 'visible'];
  for (let i = 0; i < 3; i++)
    assert.equal(nextEdgeDisplay(modes[i] as 'visible' | 'hidden' | 'wireframe'), modes[i + 1]);
  const row = {
    face: { surface: 'shaded', color: '#123456' },
    faces: [{ id: 'face', style: { surface: 'edges', color: '#abcdef' } }],
    edge: { visible: true, color: '#111111' },
    edges: [{ ids: ['edge'], color: '#222222' }],
    contours: [{ id: 'face', style: { color: '#333333', width: 3 } }],
    wireframeContours: [
      { id: 'face', style: { color: '#333333', width: 3 } },
      { id: 'smooth-face', style: { color: '#444444', width: 1 } },
    ],
  } as unknown as Parameters<typeof edgeDisplayStyles>[0][number];
  const [wire] = edgeDisplayStyles([row], 'wireframe', '#eeeeee');
  assert.equal(wire.face.surface, 'wireframe');
  assert.equal(wire.faces[0].style.surface, 'wireframe');
  assert.equal(wire.edge.visible, true, 'edges remain available for picking');
  assert.equal(wire.edge.color, '#eeeeee');
  assert.equal(wire.edges[0].color, '#eeeeee');
  assert.deepEqual(
    wire.contours.map(({ id, style }) => [id, style.color, style.width]),
    [
      ['face', '#eeeeee', 3],
      ['smooth-face', '#eeeeee', 1],
    ],
  );
  assert.equal(row.wireframeContours?.[1].style.color, '#444444');
  assert.equal(row.edge.color, '#111111');
  assert.equal(row.face.surface, 'shaded');
  assert.equal(row.faces[0].style.surface, 'edges');
  assert.equal(edgeDisplayStyles([row], 'visible')[0], row);
});

test('applyModelDisplay applies a model display', async () => {
  const { viewer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'plate');
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'cap');
  const display: DisplayRecord = {
    parts: [
      { name: 'plate', faint: true, hidden: false, highlight: [] },
      { name: 'cap', faint: false, hidden: true, highlight: [] },
    ],
    view: null,
    section: [],
    section_ghost: false,
    show_hidden_edges: false,
    frame: [],
    frame_box: null,
  };
  const model = new Model(viewer, viewer.shown.name, display);
  assert.notEqual(applyModelDisplay(viewer, model), null);
  assert.equal(
    (viewer.shown.find('plate')?.style() as { opacity: number }).opacity,
    look.faintOpacity,
  );
  assert.equal((viewer.shown.find('cap')?.style() as { visible: boolean }).visible, false);
});

test("a render's clear after its model was removed only takes off the section and hidden edges", async () => {
  const { viewer } = make();
  const model = await viewer.load(
    golf.export_transfer(new golf.Group('').with_part(golf.Part.cuboid(10, 10, 10)), 0.1, 15),
  );
  const part = model.children[0] as Instance;
  const path = part.path;
  const scene = applyRender(viewer, model, {
    section: [[1, 0, 0, 0]],
    show_hidden_edges: true,
    faint: [part.name],
  });
  assert.equal((part.style() as { opacity: number }).opacity, look.faintOpacity);
  assert.equal(viewer.sections.length, 1);
  assert.equal(viewer.hiddenEdges, true);
  await model.remove();
  scene.clear();
  assert.equal(viewer.sections.length, 0);
  assert.equal(viewer.hiddenEdges, false);
  assert.deepEqual(
    viewer.styles.own({ model: model.name, path }),
    {},
    'no style of the gone model',
  );
});

test('applyDisplay restyles once for many styled parts', async () => {
  const { viewer } = make();
  for (const name of ['a', 'b', 'c']) {
    await viewer.show(golf.Part.cuboid(10, 10, 10), name);
  }
  const original = viewer.restyle.bind(viewer);
  let calls = 0;
  viewer.restyle = (...args) => {
    calls += 1;
    original(...args);
  };
  const scene = applyDisplay(viewer, viewer.shown, {
    parts: [
      { name: 'a', faint: true, hidden: false, highlight: ['Face(1v1)'] },
      { name: 'b', faint: false, hidden: true, highlight: [] },
      { name: 'c', faint: true, hidden: false, highlight: ['Face(1v1)'] },
    ],
    view: null,
    section: [],
    section_ghost: false,
    show_hidden_edges: false,
    frame: [],
    frame_box: null,
  });
  assert.equal(calls, 1);
  assert.equal((viewer.shown.find('a')?.style() as { opacity: number }).opacity, look.faintOpacity);
  assert.equal((viewer.shown.find('b')?.style() as { visible: boolean }).visible, false);
  assert.equal(
    (viewer.shown.find('c') as Instance).faces('Face(1v1)').style()?.color,
    look.highlight,
  );
  scene.clear();
  assert.equal(calls, 2);
});

test('sparse display styles keep unstyled parts visible and highlights with their owner', async () => {
  const { viewer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'a');
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'b');
  const a = viewer.shown.find('a') as Instance;
  const b = viewer.shown.find('b') as Instance;
  const display: DisplayRecord = {
    parts: [],
    view: null,
    section: [],
    section_ghost: false,
    show_hidden_edges: false,
    frame: [],
    frame_box: null,
  };
  let scene = applyDisplay(viewer, viewer.shown, display);
  assert.deepEqual(
    scene.visible.map((part) => part.name),
    ['a', 'b'],
  );
  scene.clear();
  display.parts = [{ name: 'a', faint: false, hidden: false, highlight: ['Face(1v1)'] }];
  scene = applyDisplay(viewer, viewer.shown, display);
  assert.deepEqual(
    scene.visible.map((part) => part.name),
    ['a', 'b'],
  );
  assert.equal(a.faces('Face(1v1)').style()?.color, look.highlight);
  assert.notEqual(b.faces('Face(1v1)').style()?.color, look.highlight);
  scene.clear();
  display.parts.push({ name: 'b', faint: true, hidden: false, highlight: [] });
  scene = applyDisplay(viewer, viewer.shown, display);
  assert.notEqual(b.faces('Face(1v1)').style()?.color, look.highlight);
  scene.clear();
  display.parts[1].highlight = ['Face(1v1)'];
  scene = applyDisplay(viewer, viewer.shown, display);
  assert.equal(a.faces('Face(1v1)').style()?.color, look.highlight);
  assert.equal(b.faces('Face(1v1)').style()?.color, look.highlight);
  scene.clear();
  assert.notEqual(a.faces('Face(1v1)').style()?.color, look.highlight);
});

test('display applies named and vector cameras with framing, even without a new view', async () => {
  const { viewer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'cube');
  for (const view of ['top', [1, 0, 0], null] as const) {
    const display: DisplayRecord = {
      parts: [],
      view: view === null || typeof view === 'string' ? view : [...view],
      section: [],
      section_ghost: false,
      show_hidden_edges: false,
      frame: [],
      frame_box: [100, 100, 100, 101, 101, 101],
    };
    const direction = viewer.camera.direction;
    const scene = applyDisplay(viewer, viewer.shown, display);
    assert.deepEqual(cameraState(viewer.camera), cameraState(scene.camera(view ?? direction)));
    assert.deepEqual(viewer.camera.target.toArray(), [100.5, 100.5, 100.5]);
    scene.clear();
  }
});

test('display frames named parts without selecting only those parts', async () => {
  const { viewer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'near');
  await viewer.show(golf.Part.cuboid(10, 10, 10, golf.Location.translation(20, 0, 0)), 'far');
  const scene = applyDisplay(viewer, viewer.shown, {
    parts: [],
    view: null,
    section: [],
    section_ghost: false,
    show_hidden_edges: false,
    frame: ['far'],
    frame_box: null,
  });
  assert.deepEqual(
    scene.visible.map((part) => part.name),
    ['near', 'far'],
  );
  assert.deepEqual(viewer.camera.target.toArray(), [20, 0, 0]);
});

test('a styled run transfer loads and applies its sparse styles without loading the kernel', async () => {
  const run = new golf.Run();
  const part = golf.Part.cuboid(10, 10, 10);
  const faces = part.faces();
  const face = faces.to_array()[0];
  run.show(part, 'a', undefined, undefined, undefined, false, false, [face], false, undefined);
  face.free();
  faces.free();
  part.free();
  run.show(
    golf.Part.cuboid(10, 10, 10),
    'b',
    undefined,
    undefined,
    undefined,
    true,
    false,
    undefined,
    false,
    undefined,
  );
  run.show(
    golf.Part.cuboid(10, 10, 10),
    'c',
    undefined,
    undefined,
    undefined,
    false,
    false,
    undefined,
    false,
    undefined,
  );
  run.set_display(JSON.stringify({ view: [1, 0, 0], frame_box: [100, 100, 100, 101, 101, 101] }));
  const reply = new golf.Session().check_run(run, undefined);
  const output = reply.outputs().find((file) => file.name() === 'model.golf-transfer');
  assert.ok(output);
  const session = new Session(async () => {
    throw new Error('kernel loading unavailable');
  }, 'worker');
  const viewer = createViewer(
    {} as HTMLElement,
    { kernel: 'worker' },
    { session, port: () => new FakeRenderer() },
  );
  // No page kernel is installed; transfer viewing must not call pageGolf either.
  const model = await viewer.load(output.bytes());
  const scene = applyModelDisplay(viewer, model);
  assert.deepEqual(
    scene?.visible.map((part) => part.name),
    ['a', 'b', 'c'],
  );
  assert.equal((model.find('a') as Instance).faces('Face(1v1)').style()?.color, look.highlight);
  assert.notEqual((model.find('b') as Instance).faces('Face(1v1)').style()?.color, look.highlight);
  assert.equal((model.find('b')?.style() as { opacity: number }).opacity, look.faintOpacity);
  assert.deepEqual(viewer.camera.target.toArray(), [100.5, 100.5, 100.5]);
  assert.deepEqual(viewer.camera.direction, [1, 0, 0]);
});

test('applyDisplay sets the section', async () => {
  const { viewer, renderer } = make();
  await viewer.show(golf.Part.cuboid(1, 1, 1), 'part');
  applyDisplay(viewer, viewer.shown, {
    parts: [],
    view: null,
    section: [[0, 0, 1, 4]],
    section_ghost: false,
    show_hidden_edges: false,
    frame: [],
    frame_box: null,
  });
  assert.deepEqual(sectionPlanes(renderer), [[0, 0, 1, 4]]);
});

test('applyDisplay draws every plane as one capped, outlined section view, with its ghost', async () => {
  const { viewer, renderer } = make();
  await viewer.show(golf.Part.cuboid(1, 1, 1), 'part');
  const scene = applyDisplay(viewer, viewer.shown, {
    parts: [],
    view: null,
    section: [
      [2, 0, 0, 4],
      [0, 1, 0, 3],
    ],
    section_ghost: true,
    show_hidden_edges: false,
    frame: [],
    frame_box: null,
  });
  const draws = renderer.of('setSections').at(-1)?.[0] as SectionDraw[];
  assert.deepEqual(
    draws.map((d) => [d.plane, d.models, d.cap, d.outline, d.union, d.ghost]),
    [
      [[1, 0, 0, 2], [viewer.shown.name], look.sectionFill, OUTLINE, true, true],
      [[0, 1, 0, 3], [viewer.shown.name], look.sectionFill, OUTLINE, true, true],
    ],
  );
  scene.clear();
  assert.deepEqual(sectionPlanes(renderer), []);
});

test('feature cuts last one presentation and leave user and page sections alone', async () => {
  const { viewer, renderer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'part');
  const user = viewer.addSection({ name: 'user', plane: [0, 0, 1, 0] });
  const page = viewer.addSection({ name: 'page', plane: [1, 0, 0, 0] });
  const presenter = createPresenter(
    viewer,
    {
      model: () => {
        throw new Error('unexpected load');
      },
      hatchSections: true,
    },
    viewer.shown,
  );
  await presenter.present({ feature_section: { planes: [[0, 1, 0, 0]], ghost: true } }, null);
  assert.deepEqual(presenter.sections, []);
  const feature = viewer.sections[2];
  assert.equal(feature.name, undefined);
  assert.equal(feature.options.hatch, true);
  assert.equal(feature.options.ghost, true);
  assert.equal(feature.options.union, true);
  assert.deepEqual(feature.options.models, [viewer.shown.name]);
  assert.deepEqual(sectionPlanes(renderer), [user.plane, page.plane, feature.plane]);
  await presenter.present({}, null);
  assert.deepEqual(viewer.sections, [user, page]);
  assert.deepEqual(sectionPlanes(renderer), [user.plane, page.plane]);
  await presenter.present({ sections: [{ name: 'user', remove: true }] }, null);
  assert.deepEqual(viewer.userSectionState, { plane: [0, 0, 1, 0], on: false });
  presenter.dispose();
});

test('named presentation unions keep the ordinary user cut in drawing and picks', async () => {
  const { viewer, renderer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'part');
  viewer.addSection({ name: 'user', plane: [0, 0, 1, 0] });
  const presenter = createPresenter(
    viewer,
    {
      model: () => {
        throw new Error('unexpected load');
      },
    },
    viewer.shown,
  );
  await presenter.present(
    {
      sections: [
        { name: 'render-1', plane: [1, 0, 0, 0], union: true, ghost: true },
        { name: 'render-2', plane: [0, 1, 0, 0], union: true, ghost: true },
      ],
    },
    null,
  );
  assert.deepEqual(
    presenter.sections.map((s) => s.name),
    ['render-1', 'render-2'],
  );
  const draws = renderer.of('setSections').at(-1)?.[0] as SectionDraw[];
  assert.deepEqual(
    draws.map((d) => d.union),
    [false, true, true],
  );
  const sections = new Sections(new Scene(), {} as WebGLRenderer, () => '#fff');
  sections.set(draws);
  assert.equal(sections.keeps(viewer.shown.name, [1, -1, 1]), true);
  assert.equal(sections.keeps(viewer.shown.name, [-1, 1, 1]), true);
  assert.equal(sections.keeps(viewer.shown.name, [-1, -1, 1]), false);
  assert.equal(sections.keeps(viewer.shown.name, [1, 1, -1]), false);
  presenter.dispose();
});

const OUTLINE = { color: look.sectionEdge, width: look.sectionEdgeWidth };

test('a render request takes at most three valid section planes', async () => {
  const { viewer } = make();
  const plane = [0, 0, 1, 0];
  for (const section of [[plane, plane, plane, plane], [[0, 0, 0, 1]], [[0, 0, 1]]]) {
    assert.throws(() => applyRender(viewer, viewer.shown, { section }), ViewerError);
  }
});

test('the section view keeps what any plane keeps: it cuts a box only below all planes', () => {
  const box = {
    min: [0, 0, 0] as [number, number, number],
    max: [10, 10, 10] as [number, number, number],
  };
  // One plane through the box cuts it; one at its face or past it does not.
  assert.equal(cuts([[0, 0, 1, 5]], box), true);
  assert.equal(cuts([[0, 0, 1, 0]], box), false);
  assert.equal(cuts([[0, 0, -1, -10]], box), false);
  // Two planes cut away only what is below both: a quarter here, and nothing when one keeps all.
  assert.equal(
    cuts(
      [
        [1, 0, 0, 5],
        [0, 1, 0, 5],
      ],
      box,
    ),
    true,
  );
  assert.equal(
    cuts(
      [
        [1, 0, 0, 5],
        [0, 1, 0, -1],
      ],
      box,
    ),
    false,
  );
  // A slab cut away through the middle, which holds no corner of the box, and one past it.
  assert.equal(
    cuts(
      [
        [0, 0, 1, 6],
        [0, 0, -1, -4],
      ],
      box,
    ),
    true,
  );
  assert.equal(
    cuts(
      [
        [0, 0, 1, 14],
        [0, 0, -1, -12],
      ],
      box,
    ),
    false,
  );
});

test('a part a section view cuts is not made faint by its highlighted faces', async () => {
  const { viewer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'cut');
  await viewer.show(golf.Part.cuboid(10, 10, 10, golf.Location.translation(100, 0, 0)), 'whole');
  const [cut, whole] = ['cut', 'whole'].map((name) => viewer.shown.find(name) as Instance);
  const { min, max } = cut.bounds();
  const scene = applyRender(viewer, viewer.shown, {
    highlight: ['Face(1v1)', 'Face(2v1)'],
    section: [[1, 0, 0, (min[0] + max[0]) / 2]],
  });
  assert.deepEqual(
    scene.clipped.map((i) => i.name),
    ['cut'],
  );
  assert.equal(cut.style()?.opacity ?? 1, 1);
  assert.equal(cut.style()?.side, 'double');
  assert.equal(cut.faces('Face(1v1)').style()?.color, look.highlight);
  assert.equal(cut.faces('Face(1v1)').style()?.side, 'double');
  // A part the plane does not reach keeps the highlight rule.
  assert.equal(whole.style()?.opacity, look.faintOpacity);
  scene.clear();
  assert.equal(cut.style()?.side, 'front');
  assert.equal(cut.faces('Face(1v1)').style()?.side, 'front');
});

test('a highlighted cube stays solid when two planes remove a slab between its vertices', async () => {
  const { viewer } = make();
  await viewer.show(golf.Part.cuboid(1, 1, 1), 'box');
  const box = viewer.shown.find('box') as Instance;
  const { min } = box.bounds();
  const section = [
    [1, 0, 0, min[0] + 0.75],
    [-1, 0, 0, -(min[0] + 0.25)],
  ];
  const scene = applyRender(viewer, viewer.shown, {
    section,
    highlight: ['Face(1v1)'],
  });
  assert.deepEqual(
    scene.clipped.map((part) => part.name),
    ['box'],
  );
  assert.equal(box.style()?.opacity ?? 1, 1);
  scene.clear();
  const outside = applyRender(viewer, viewer.shown, {
    section: [
      [1, 0, 0, min[0] + 1.75],
      [-1, 0, 0, -(min[0] + 1.25)],
    ],
    highlight: ['Face(1v1)'],
  });
  assert.deepEqual(outside.clipped, []);
  assert.equal(box.style()?.opacity, look.faintOpacity);
  outside.clear();
});

test("golf-live's cut list decides which parts a section cuts, not their boxes", async () => {
  const { viewer } = make();
  await viewer.show(golf.Part.cuboid(1, 1, 1), 'box');
  const box = viewer.shown.find('box') as Instance;
  const { min } = box.bounds();
  // The plane cuts the box's bounding box; the empty cut list says golf-live's test of the box's
  // mesh did not, and the list decides.
  const section = [[1, 0, 0, min[0] + 0.5]];
  const kept = applyRender(viewer, viewer.shown, { section, cut: [], highlight: ['Face(1v1)'] });
  assert.deepEqual(kept.clipped, []);
  assert.equal(box.style()?.opacity, look.faintOpacity);
  assert.equal(box.faces('Face(1v1)').style()?.side, 'double');
  kept.clear();
  const cut = applyRender(viewer, viewer.shown, {
    section,
    cut: ['box'],
    highlight: ['Face(1v1)'],
  });
  assert.deepEqual(
    cut.clipped.map((part) => part.name),
    ['box'],
  );
  assert.equal(box.style()?.opacity ?? 1, 1);
  cut.clear();
});

test('drawRender captures each view of a model, then removes the model and its styles', async () => {
  const run = new golf.Run();
  run.show(
    golf.Part.cuboid(10, 10, 10),
    'a',
    undefined,
    undefined,
    undefined,
    false,
    false,
    undefined,
    false,
    undefined,
  );
  run.show(
    golf.Part.cuboid(10, 10, 10),
    'b',
    undefined,
    undefined,
    undefined,
    false,
    false,
    undefined,
    false,
    undefined,
  );
  const output = new golf.Session()
    .check_run(run, undefined)
    .outputs()
    .find((file) => file.name() === 'model.golf-transfer');
  assert.ok(output);
  const session = new Session(async () => {
    throw new Error('kernel loading unavailable');
  }, 'worker');
  const renderer = new FakeRenderer();
  const viewer = createViewer(
    {} as HTMLElement,
    { kernel: 'worker' },
    { session, port: () => renderer },
  );
  const captured: Array<{ hidden: string[]; highlighted: boolean }> = [];
  const capture = viewer.capture.bind(viewer);
  viewer.capture = async (options) => {
    const [model] = viewer.models;
    const a = model.find('a') as Instance;
    captured.push({
      hidden: model.children.filter((part) => part.style()?.visible === false).map((p) => p.name),
      highlighted: a.faces('Face(1v1)').style()?.color === look.highlight,
    });
    return capture(options);
  };
  const images = await drawRender(
    viewer,
    output.bytes(),
    { parts: ['a'], highlight: { a: ['Face(1v1)'] }, views: ['top', 'iso'], size: [200, 150] },
    { theme: 'dark' },
  );
  assert.equal(images.length, 2);
  // Each view draws `a` only, with its face highlighted by part.
  assert.deepEqual(captured, [
    { hidden: ['b'], highlighted: true },
    { hidden: ['b'], highlighted: true },
  ]);
  assert.equal(viewer.themeName(), 'dark');
  assert.deepEqual(viewer.models, []);
});

test('applyRender styles only the edges a part draws', async () => {
  const { viewer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'box');
  const box = viewer.shown.find('box') as Instance;
  const styled: Array<string | undefined> = [];
  const applyStyles = viewer.applyStyles.bind(viewer);
  viewer.applyStyles = (model, entries) => {
    styled.push(...entries.map((entry) => entry.entity));
    applyStyles(model, entries);
  };
  const [edge] = box.edgeIds;
  const scene = applyRender(viewer, viewer.shown, { highlight: [edge, 'Edge(999v1)'] });
  assert.deepEqual(styled, [edge]);
  assert.equal(box.edges(edge).style()?.color, look.highlight);
  scene.clear();
});

test('an explicit frame box uses the projected width and capture aspect', async () => {
  const { viewer } = make();
  await viewer.show(golf.Part.cuboid(1, 1, 1), 'part');
  const scene = applyRender(viewer, viewer.shown, {
    frame_box: [0, 0, 0, 100, 1, 1],
    size: [800, 600],
  });
  assert.ok(Math.abs(scene.camera('top').height - 83.33333333333333) < 1e-10);
  assert.ok(Math.abs(scene.camera([0, 0, -1]).height - 83.33333333333333) < 1e-10);
});

test('a frame box under perspective fits the whole box, as the viewer camera would', async () => {
  const { viewer } = make();
  await viewer.show(golf.Part.cuboid(1, 1, 1), 'part');
  viewer.camera.projection = 'perspective';
  const scene = applyRender(viewer, viewer.shown, {
    frame_box: [0, 0, 0, 100, 1, 1],
    size: [800, 600],
  });
  const camera = scene.camera('top');
  assert.equal(camera.projection, 'perspective');
  const fitted = viewer.camera.clone().setView('top', { fit: false });
  fitted.fit({ bounds: () => ({ min: [0, 0, 0], max: [100, 1, 1] }) });
  assert.deepEqual(cameraState(camera), cameraState(fitted));
});

test('a named frame fits the projected part rather than its bounding sphere', async () => {
  const { viewer } = make();
  await viewer.show(golf.Part.cuboid(100, 1, 1), 'bar');
  const scene = applyRender(viewer, viewer.shown, { frame: ['bar'], size: [800, 600] });
  assert.ok(Math.abs(scene.camera('top').height - 83.33333333333333) < 1e-10);
});

test('renderCamera frames a render as its scene does, and changes nothing in the viewer', async () => {
  const { viewer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'kept');
  await viewer.show(golf.Part.cuboid(10, 10, 10, golf.Location.translation(100, 0, 0)), 'cut');
  const kept = viewer.shown.find('kept') as Instance;
  const cut = viewer.shown.find('cut') as Instance;
  // The user's own styles and view, which a render must leave alone.
  cut.style({ opacity: 0.4 });
  const before = cameraState(viewer.camera);
  const request = { hidden: ['cut'], size: [800, 600] };
  for (const view of ['iso', 'top', [0, 0, -1]] as const) {
    const camera = renderCamera(viewer, viewer.shown, request, view);
    const scene = applyRender(viewer, viewer.shown, request);
    assert.deepEqual(cameraState(camera), cameraState(scene.camera(view)));
    scene.clear();
  }
  cut.style({ opacity: 0.4 });
  renderCamera(viewer, viewer.shown, { ...request, show_hidden_edges: true, faint: ['kept'] });
  assert.equal(cut.style()?.opacity, 0.4);
  assert.equal(cut.style()?.visible, true);
  assert.equal(kept.style()?.opacity, 1);
  assert.deepEqual(cameraState(viewer.camera), before);
});

test('applyModelDisplay leaves a model without display unchanged', async () => {
  const { viewer, renderer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'plate');
  const model = new Model(viewer, viewer.shown.name);
  const instance = model.find('plate');
  const beforeRenderer = { calls: [...renderer.calls], camera: renderer.camera };
  const beforeStyle = instance?.style();

  assert.equal(applyModelDisplay(viewer, model), null);
  assert.deepEqual({ calls: renderer.calls, camera: renderer.camera }, beforeRenderer);
  assert.deepEqual(instance?.style(), beforeStyle);
});

/** The planes of the sections the viewer last sent to the drawing layer. */
function sectionPlanes(renderer: FakeRenderer): number[][] {
  const draws = renderer.of('setSections').at(-1)?.[0] as { plane: number[] }[] | undefined;
  return (draws ?? []).map((draw) => draw.plane);
}

test('a part with highlighted faces is drawn faint, with those faces solid on both sides', async () => {
  const { viewer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'a');
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'b');
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'c');
  const [a, b, c] = ['a', 'b', 'c'].map((name) => viewer.shown.find(name) as Instance);
  const scene = applyDisplay(viewer, viewer.shown, {
    parts: [
      { name: 'a', faint: false, hidden: false, highlight: ['Face(1v1)'], opaque: false },
      { name: 'b', faint: false, hidden: false, highlight: ['Face(1v1)'], opaque: true },
      { name: 'c', faint: false, hidden: false, highlight: ['Edge(1v1)'], opaque: false },
    ],
    view: null,
    section: [],
    section_ghost: false,
    show_hidden_edges: false,
    frame: [],
    frame_box: null,
  });
  const face = (i: Instance) => i.faces('Face(1v1)').style() as Record<string, unknown>;
  // The focused part: faint, its face solid and seen from either side.
  assert.equal(a.style()?.opacity, look.faintOpacity);
  assert.deepEqual([face(a).color, face(a).opacity, face(a).side], [look.highlight, 1, 'double']);
  // `opaque` keeps the part solid, and its face front-sided as the part's.
  assert.equal(b.style()?.opacity, 1);
  assert.deepEqual([face(b).color, face(b).side], [look.highlight, 'front']);
  // An edge alone does not make its part faint.
  assert.equal(c.style()?.opacity, 1);
  scene.clear();
  assert.equal(a.style()?.opacity, 1);
  assert.equal(face(a).side, 'front');
});

test("a render request with the script's styles draws them as the live page sends them", async () => {
  const { viewer } = make();
  for (const name of ['ghost', 'gone', 'marked', 'solid'])
    await viewer.show(golf.Part.cuboid(10, 10, 10), name);
  const [ghost, gone, marked, solid] = ['ghost', 'gone', 'marked', 'solid'].map(
    (name) => viewer.shown.find(name) as Instance,
  );
  // golf-live's resolved request: styles by part name, and highlights by part.
  const scene = applyRender(
    viewer,
    viewer.shown,
    { faint: ['ghost', 'marked'], hidden: ['gone'], opaque: ['solid'], show_hidden_edges: true },
    [
      { name: 'marked', highlight: ['Face(1v1)', 'Edge(1v1)'] },
      { name: 'solid', highlight: ['Face(1v1)'] },
    ],
  );
  assert.deepEqual(
    scene.visible.map((part) => part.name),
    ['ghost', 'marked', 'solid'],
  );
  assert.equal(ghost.style()?.opacity, look.faintOpacity);
  assert.equal(gone.style()?.visible, false);
  assert.equal(marked.style()?.opacity, look.faintOpacity);
  const face = (i: Instance) => i.faces('Face(1v1)').style() as Record<string, unknown>;
  assert.deepEqual([face(marked).color, face(marked).side], [look.highlight, 'double']);
  assert.equal(marked.edges('Edge(1v1)').style()?.color, look.highlight);
  assert.equal(solid.style()?.opacity, 1);
  assert.deepEqual([face(solid).color, face(solid).side], [look.highlight, 'front']);
  scene.clear();
  assert.equal(gone.style()?.visible, true);
  assert.equal(ghost.style()?.opacity, 1);
});

test("a render request's clear puts back the styles and hidden edges a page had before", async () => {
  const { viewer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'kept');
  await viewer.show(golf.Part.cuboid(10, 10, 10, golf.Location.translation(100, 0, 0)), 'gone');
  await viewer.show(golf.Part.cuboid(10, 10, 10, golf.Location.translation(200, 0, 0)), 'ghost');
  const [kept, gone, ghost] = ['kept', 'gone', 'ghost'].map(
    (name) => viewer.shown.find(name) as Instance,
  );
  // The page's own styles: a colour and a hidden part of its own.
  kept.style({ color: '#123456' });
  gone.style({ visible: false, pickable: 'hidden' });
  viewer.setEdgeDisplay('wireframe');
  assert.equal(viewer.edgeDisplay, 'wireframe');
  assert.equal(viewer.hiddenEdges, true);
  viewer.setHiddenEdges(true);
  assert.equal(viewer.edgeDisplay, 'hidden');
  const { min, max } = kept.bounds();
  const scene = applyRender(viewer, viewer.shown, {
    hidden: ['gone'],
    faint: ['ghost'],
    highlight: { kept: ['Face(1v1)'] },
    section: [[1, 0, 0, (min[0] + max[0]) / 2]],
    show_hidden_edges: false,
  });
  assert.equal(viewer.hiddenEdges, false);
  assert.equal(viewer.sections.length, 1);
  assert.equal(ghost.style()?.opacity, look.faintOpacity);
  // Other code changes the faint part's opacity while the request shows.
  ghost.style({ opacity: 0.5 });
  scene.clear();
  assert.equal(viewer.hiddenEdges, true, 'the hidden edges are drawn again');
  assert.equal(viewer.sections.length, 0);
  assert.equal(kept.style()?.color, '#123456', 'the page’s colour stays');
  assert.equal(kept.style()?.side, 'front');
  assert.equal(kept.faces('Face(1v1)').style()?.color, '#123456');
  assert.equal(gone.style()?.visible, false, 'the part the page hid stays hidden');
  assert.equal(gone.style()?.pickable, 'hidden');
  assert.equal(ghost.style()?.opacity, 0.5, 'a change made since stays');
});

test('a capture puts back only the styles it set, and keeps a change made while it draws', async () => {
  const { viewer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'a');
  await viewer.show(golf.Part.cuboid(10, 10, 10, golf.Location.translation(100, 0, 0)), 'b');
  const [a, b] = ['a', 'b'].map((name) => viewer.shown.find(name) as Instance);
  a.style({ color: '#123456' });
  const picture = viewer.capture({ style: [{ target: a, style: { color: '#ff0000' } }] });
  // Other code styles a part while the picture is drawn: its change stays afterwards.
  b.style({ opacity: 0.5 });
  await picture;
  assert.equal(a.style()?.color, '#123456', 'the capture’s colour goes');
  assert.equal(b.style()?.opacity, 0.5, 'a style set during the capture stays');
});

/** A renderer that says which camera each capture used: its height, in place of matrices. */
class FramedRenderer extends FakeRenderer {
  captureFrame(options: Parameters<RenderPort['capture']>[0]): Promise<CapturedFrame> {
    const width = Math.round((options.width ?? 1) * (options.dpr ?? 1));
    const height = Math.round((options.height ?? 1) * (options.dpr ?? 1));
    const projection = options.camera?.projection ?? 'orthographic';
    return Promise.resolve({
      png: new Blob([], { type: 'image/png' }),
      camera: {
        projection,
        view: Array.from({ length: 16 }, () => options.camera?.height ?? 0),
        projectionMatrix: Array.from({ length: 16 }, (_, i) => i),
        near: 1,
        far: 2,
      },
      width,
      height,
    });
  }
}

/** Gives 2D canvases and bitmaps that draw nothing while `run` runs, as a contact sheet needs. */
async function withCanvases<T>(run: () => Promise<T>): Promise<T> {
  const global = globalThis as Record<string, unknown>;
  const saved = { bitmap: global.createImageBitmap, canvas: global.OffscreenCanvas };
  global.createImageBitmap = async () => ({ width: 200, height: 150, close() {} });
  global.OffscreenCanvas = class {
    getContext() {
      return { drawImage() {} };
    }
    convertToBlob() {
      return Promise.resolve(new Blob([], { type: 'image/png' }));
    }
  };
  try {
    return await run();
  } finally {
    global.createImageBitmap = saved.bitmap;
    global.OffscreenCanvas = saved.canvas;
  }
}

test('captureRenderTiles gives each view its own image, tile and fitted camera', async () => {
  const session = new Session(async (s) => {
    s.host = createKernel(golf, 'page', dataModuleLoader);
    return directTransport(s.host);
  }, 'page');
  const renderer = new FramedRenderer();
  const viewer = createViewer(
    {} as HTMLElement,
    { kernel: 'page' },
    { session, port: () => renderer },
  );
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'box');
  const request = { views: ['top', 'iso'] as Array<'top' | 'iso'>, size: [200, 150] };
  const scene = applyRender(viewer, viewer.shown, request);
  const drawn = await captureRenderTiles(viewer, scene, request);
  assert.equal(drawn.recipe, RENDER_RECIPE);
  assert.equal(drawn.samples, CAPTURE_SAMPLES);
  assert.equal(drawn.images.length, 2);
  assert.deepEqual(
    drawn.tiles.map((tiles) => tiles.map((tile) => tile.rect)),
    [[[0, 0, 200, 150]], [[0, 0, 200, 150]]],
  );
  // Each tile has the camera the request frames its view with.
  assert.deepEqual(
    drawn.tiles.map(([tile]) => tile.camera.view[0]),
    ['top', 'iso'].map((view) => scene.camera(view as 'top' | 'iso').height),
  );
  scene.clear();
});

test('captureRenderTiles lays the tiles of a sheet out as its grid, left to right then down', async () => {
  const session = new Session(async (s) => {
    s.host = createKernel(golf, 'page', dataModuleLoader);
    return directTransport(s.host);
  }, 'page');
  const renderer = new FramedRenderer();
  const viewer = createViewer(
    {} as HTMLElement,
    { kernel: 'page' },
    { session, port: () => renderer },
  );
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'box');
  const request = { sheet: true, size: [200, 150] };
  const scene = applyRender(viewer, viewer.shown, request);
  const drawn = await withCanvases(() => captureRenderTiles(viewer, scene, request));
  assert.equal(drawn.images.length, 1);
  assert.deepEqual(
    drawn.tiles[0].map((tile) => tile.rect),
    [
      [0, 0, 200, 150],
      [200, 0, 200, 150],
      [0, 150, 200, 150],
      [200, 150, 200, 150],
    ],
  );
  assert.deepEqual(
    drawn.tiles[0].map((tile) => tile.camera.view[0]),
    (['top', 'front', 'right', 'iso'] as const).map((view) => scene.camera(view).height),
  );
  scene.clear();
});

test('a viewer whose renderer cannot say where it looks refuses captureTiles', async () => {
  const { viewer } = make();
  await assert.rejects(viewer.captureTiles(), /cannot say where its captures look/);
});

test('highlight_colours draw each face and edge of a part in its own colour', async () => {
  const { viewer } = make();
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'box');
  await viewer.show(golf.Part.cuboid(10, 10, 10), 'other');
  const box = viewer.shown.find('box') as Instance;
  const other = viewer.shown.find('other') as Instance;
  const [edge] = box.edgeIds;
  const scene = applyRender(viewer, viewer.shown, {
    highlight: { box: ['Face(2v1)'] },
    highlight_colours: {
      box: [
        { id: 'Face(1v1)', colour: [1, 0, 0] },
        { id: edge, colour: [0, 0, 1] },
      ],
    },
    opaque: ['box'],
  });
  assert.equal(box.faces('Face(1v1)').style()?.color, '#ff0000');
  assert.equal(box.faces('Face(2v1)').style()?.color, look.highlight);
  assert.equal(box.edges(edge).style()?.color, '#0000ff');
  // The colours are the named part's only.
  assert.notEqual(other.faces('Face(1v1)').style()?.color, '#ff0000');
  scene.clear();
  assert.notEqual(box.faces('Face(1v1)').style()?.color, '#ff0000');
  assert.throws(
    () =>
      applyRender(viewer, viewer.shown, {
        highlight_colours: { box: [{ id: 'Face(1v1)', colour: [2, 0, 0] }] },
      }),
    ViewerError,
  );
});

test('linearToHex converts linear components to sRGB hex', () => {
  assert.equal(linearToHex([0, 1, 0.5]), '#00ffbc');
  assert.equal(linearToHex([0.0031308, 0.214, 0.0]), '#0a7f00');
});
