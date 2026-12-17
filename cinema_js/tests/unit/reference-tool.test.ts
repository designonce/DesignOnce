// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { ARTIFACT_LIMITS, record } from '../../examples/selection.js';
import { FakeRenderer } from '../../src/api/fake-renderer.ts';
import { groupHex } from '../../src/api/groups.ts';
import type { Instance } from '../../src/api/model.ts';
import { Session } from '../../src/api/session.ts';
import { createViewer } from '../../src/api/viewer.ts';
import type { CameraState } from '../../src/core/camera.ts';
import { ViewerError } from '../../src/core/errors.ts';
import { project } from '../../src/core/projection.ts';
import type { Shape } from '../../src/core/shapes.ts';
import { Vec3 } from '../../src/core/vec3.ts';
import { directTransport } from '../../src/kernel/client.ts';
import { createKernel } from '../../src/kernel/kernel.ts';
import { dataModuleLoader } from '../../src/kernel/module-loader.ts';
import { PickScene, snapAt } from '../../src/render/pick.ts';
import { golf } from './golf.ts';
import { keyboard } from './input.ts';

async function setup(size = 10) {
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
  await viewer.show(golf.Part.cuboid(size, size, size), 'box');
  viewer.camera.setView('top');
  viewer.referenceTool.on = true;
  const click = (
    x = 200,
    y = 150,
    keys: { shiftKey?: boolean; ctrlKey?: boolean; altKey?: boolean; metaKey?: boolean } = {},
  ) => renderer.send({ type: 'click', x, y, clientX: x, clientY: y, ...keys });
  const press = keyboard();
  const key = (type: 'keydown' | 'keyup', name: string) => renderer.send(press(type, name));
  return { viewer, renderer, click, key };
}

function frontEdge(renderer: FakeRenderer) {
  const camera = renderer.camera;
  assert.ok(camera);
  const surface = renderer.pickSurface(camera, 200, 150);
  assert.ok(surface);
  const axis = surface.normal.toArray().findIndex((x) => Math.abs(x) > 0.9);
  const level = surface.point[axis];
  const body = [...renderer.picks.bodies.values()][0];
  const matrix = body.instances[0].matrix;
  const placed = (points: Float32Array) =>
    [0, 3].flatMap((start) =>
      [0, 1, 2].map(
        (row) =>
          matrix[row] * points[start] +
          matrix[row + 4] * points[start + 1] +
          matrix[row + 8] * points[start + 2] +
          matrix[row + 12],
      ),
    );
  const edge = [...body.edges.values()]
    .map((e) => ({ ...e, points: placed(e.points) }))
    .find(
      (e) =>
        Math.abs(e.points[axis] - level) < 1e-5 &&
        Math.abs(e.points[axis + 3] - level) < 1e-5 &&
        e.vertices[0],
    );
  assert.ok(edge);
  return edge;
}

test('a cap places points, axes and planes without attaching to a face behind it', async () => {
  const { viewer, renderer, click } = await setup();
  try {
    const original = renderer.pickSurface.bind(renderer);
    const camera = renderer.camera;
    assert.ok(camera);
    const surface = original(camera, 200, 150);
    assert.ok(surface);
    renderer.pickSurface = () => ({
      ...surface,
      id: '',
      point: new Vec3(1, 2, 3),
      normal: new Vec3(0, 0, 1),
    });
    renderer.snapAt = () => {
      throw new Error('must not snap through a cap');
    };
    renderer.pickReference = () => null;
    for (const kind of ['point', 'axis', 'plane'] as const) {
      viewer.referenceTool.kind = kind;
      click(200, 150, { ctrlKey: true });
      const placed = viewer.references.at(-1);
      assert.ok(placed);
      assert.equal(placed.kind, kind);
      assert.equal(placed.options.on, undefined);
      if (placed.kind === 'point') assert.deepEqual(placed.options.at.toArray(), [1, 2, 3]);
      if (placed.kind === 'axis') {
        assert.deepEqual(placed.options.anchor.toArray(), [1, 2, 3]);
        assert.deepEqual(placed.options.direction.toArray(), [0, 0, 1]);
      }
      if (placed.kind === 'plane') {
        assert.deepEqual(placed.options.origin.toArray(), [1, 2, 3]);
        assert.deepEqual(placed.options.normal.toArray(), [0, 0, 1]);
      }
    }
  } finally {
    viewer.dispose();
  }
});

test('a touch tap places a reference through the public viewer input path', async () => {
  const { viewer, renderer } = await setup();
  try {
    const pointer = (type: 'pointerdown' | 'pointerup') => ({
      type,
      id: 19,
      device: 'touch' as const,
      button: 0,
      buttons: type === 'pointerdown' ? 1 : 0,
      x: 200,
      y: 150,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
    });
    renderer.send(pointer('pointerdown'));
    renderer.send(pointer('pointerup'));
    renderer.send({ ...pointer('pointerup'), type: 'click', clientX: 200, clientY: 150 });
    assert.equal(viewer.references.length, 1);
    assert.equal(viewer.references[0]?.kind, 'point');
  } finally {
    viewer.dispose();
  }
});

test('pointer snapshots replace reference holds without keyup', async () => {
  const { viewer, renderer, click } = await setup();
  renderer.send({
    type: 'pointermove',
    id: 1,
    device: 'mouse',
    button: -1,
    buttons: 0,
    x: 200,
    y: 150,
    shiftKey: false,
    ctrlKey: false,
    altKey: true,
    metaKey: false,
  });
  renderer.send({
    type: 'pointermove',
    id: 1,
    device: 'mouse',
    button: -1,
    buttons: 0,
    x: 200,
    y: 150,
    shiftKey: false,
    ctrlKey: false,
    altKey: false,
    metaKey: false,
  });
  const preview = renderer
    .of('setOverlay')
    .filter((row) => row[0] === 'reference-preview')
    .at(-1)?.[1] as Array<{ type: string }>;
  assert.equal(preview?.[0]?.type, 'point');
  click();
  assert.equal(viewer.references[0]?.kind, 'point');
  viewer.dispose();
});

test('the axis choice previews and places without Alt, then resets on activation', async () => {
  const { viewer, renderer, click } = await setup();
  assert.equal(viewer.referenceTool.kind, 'point');
  viewer.referenceTool.kind = 'axis';
  try {
    renderer.send({
      type: 'pointermove',
      id: 1,
      device: 'mouse',
      button: -1,
      buttons: 0,
      x: 200,
      y: 150,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
    });
    const preview = renderer
      .of('setOverlay')
      .filter((row) => row[0] === 'reference-preview')
      .at(-1)?.[1] as Array<{ type: string }>;
    assert.equal(preview?.[0]?.type, 'line');
    click();
    assert.equal(viewer.references[0]?.kind, 'axis');
    assert.equal(viewer.referenceTool.kind, 'axis');
    renderer.send({
      type: 'keydown',
      key: 'Escape',
      code: 'Escape',
      repeat: false,
      shiftKey: false,
      ctrlKey: false,
      altKey: false,
      metaKey: false,
    });
    assert.equal(viewer.referenceTool.kind, 'axis');
    viewer.referenceTool.on = false;
    viewer.referenceTool.on = true;
    assert.equal(viewer.referenceTool.kind, 'point');
    assert.throws(() => {
      viewer.referenceTool.kind = 'line' as never;
    }, ViewerError);
  } finally {
    viewer.dispose();
  }
});

test('tool writes check values and blur clears holds but keeps references', async () => {
  const { viewer, renderer, click } = await setup();
  click();
  const point = viewer.references[0]?.name;
  assert.throws(
    () => {
      (viewer.referenceTool as unknown as { on: unknown }).on = 1;
    },
    (error: unknown) => error instanceof ViewerError && error.code === 'InvalidValue',
  );
  assert.equal(viewer.referenceTool.on, true);
  renderer.send({
    type: 'keydown',
    key: 'Alt',
    code: 'AltLeft',
    repeat: false,
    shiftKey: false,
    ctrlKey: false,
    altKey: true,
    metaKey: false,
  });
  renderer.send({ type: 'blur' });
  click(210);
  assert.equal(viewer.references[0]?.name, point);
  assert.equal(viewer.references[1]?.kind, 'point');
  const key = { type: 'keydown', key: 'r', code: 'KeyR', repeat: false } as const;
  const dispatch = viewer as unknown as {
    boundAction(
      command: { action: 'toggleTool'; tool: 'reference' },
      input: typeof key,
    ): { consumed: boolean };
  };
  assert.equal(
    dispatch.boundAction({ action: 'toggleTool', tool: 'reference' }, key).consumed,
    true,
  );
  assert.equal(viewer.referenceTool.on, false);
  assert.equal(viewer.references.length, 2);
  viewer.referenceTool.on = true;
  assert.equal(viewer.referenceTool.on, true);
  viewer.dispose();
});

test('bound placement keeps gizmo priority and selection still emits pick', async () => {
  const { viewer, renderer, click } = await setup();
  const port = renderer as FakeRenderer & { pickReference: FakeRenderer['pickReference'] };
  const original = port.pickReference.bind(port);
  port.pickReference = () => 'existing';
  click();
  assert.equal(viewer.references.length, 0);
  port.pickReference = original;
  const tool = viewer.referenceTool as typeof viewer.referenceTool & { input: () => boolean };
  tool.input = () => {
    throw new Error('private reference input used');
  };
  click();
  assert.equal(viewer.references[0]?.kind, 'point');
  viewer.referenceTool.on = false;
  let picks = 0;
  viewer.on('pick', () => picks++);
  click();
  assert.equal(picks, 1);
  assert.equal(viewer.selection.length, 1);
  viewer.dispose();
});

test('bound actions carry resolved placement, face and box modes', async () => {
  const { viewer, renderer, click } = await setup();
  const host = viewer as unknown as {
    selectionAction: (action: {
      type: string;
      payload: {
        modes?: { kind?: string; xray?: boolean; inclusive?: boolean };
        mode?: string;
        group: string;
      };
    }) => boolean;
  };
  const original = host.selectionAction.bind(host);
  const actions: Array<{
    type: string;
    modes?: { kind?: string; xray?: boolean; inclusive?: boolean };
    mode?: string;
    group: string;
  }> = [];
  host.selectionAction = (action) => {
    actions.push({
      type: action.type,
      modes: action.payload.modes && { ...action.payload.modes },
      mode: action.payload.mode,
      group: action.payload.group,
    });
    return original(action);
  };
  viewer.referenceTool.kind = 'axis';
  click(200, 150);
  assert.equal(actions.at(-1)?.type, 'placeReference');
  assert.equal(actions.at(-1)?.modes?.kind, 'axis');
  viewer.referenceTool.on = false;
  const pickReference = renderer.pickReference.bind(renderer);
  renderer.pickReference = () => null;
  click();
  renderer.pickReference = pickReference;
  assert.equal(actions.at(-1)?.type, 'selectFace');
  assert.equal(actions.at(-1)?.mode, 'replaceGroup');
  const pointer = (type: 'pointerdown' | 'pointermove' | 'pointerup', x: number) =>
    renderer.send({
      type,
      id: 2,
      device: 'mouse',
      button: 0,
      buttons: type === 'pointerup' ? 0 : 1,
      x,
      y: x,
      shiftKey: false,
      ctrlKey: true,
      altKey: true,
      metaKey: false,
    });
  pointer('pointerdown', 100);
  pointer('pointermove', 170);
  pointer('pointerup', 170);
  assert.equal(actions.at(-1)?.type, 'selectBox');
  assert.equal(actions.at(-1)?.modes?.xray, true);
  assert.equal(actions.at(-1)?.modes?.inclusive, true);
  assert.equal(actions.at(-1)?.group, viewer.selectionGroup);
  viewer.dispose();
});

test('click places a point on the face', async () => {
  const { viewer, click } = await setup();
  viewer.selectionGroup = 'green';
  click();
  const [point] = viewer.references;
  assert.equal(point.kind, 'point');
  if (point.kind === 'point') {
    assert.equal(point.options.group, 'green');
    assert.ok(point.options.on?.id.startsWith('Face'));
    assert.equal(point.options.at[2], 5);
  }
  assert.equal(viewer.selection.length, 0);
  viewer.dispose();
});

test('measure and references exclude each other while retaining shared selection colours', async () => {
  const { viewer, renderer, click } = await setup();
  viewer.referenceTool.on = false;
  click();
  assert.equal(viewer.selection.length, 1);
  const instance = viewer.shown.find('box') as Instance;
  instance.faces(instance.faceIds[0]).style({ color: '#123456' });
  viewer.measureTool.on = true;
  assert.equal(viewer.referenceTool.on, false);
  await new Promise<void>((resolve) => queueMicrotask(resolve));
  const rows = renderer.of('setStyles').at(-1)?.[2] as Array<{
    faces: Array<{ style: { color: string } }>;
    render: { outline: string | null };
  }>;
  assert.ok(rows);
  assert.equal(rows[0].render.outline, null);
  assert.ok(
    rows.some((row) => row.faces.length > 0),
    'measure mode still draws face styles',
  );
  assert.ok(
    rows.flatMap((row) => row.faces).some((face) => face.style.color === groupHex('orange')),
  );
  click(220);
  assert.equal(viewer.selection.length, 1);
  const measuredSelection = viewer.selection[0];
  viewer.referenceTool.on = true;
  assert.equal(viewer.measureTool.on, false);
  assert.deepEqual(viewer.selection[0], measuredSelection);
  await new Promise<void>((resolve) => queueMicrotask(resolve));
  const restored = renderer.of('setStyles').at(-1)?.[2] as typeof rows;
  assert.ok(restored[0].faces.some((face) => face.style.color === groupHex('orange')));
  viewer.dispose();
});

test('a plain point starts a Shift chain', async () => {
  const { viewer, click } = await setup();
  click(190, 150);
  click(210, 150, { shiftKey: true });
  const [first, second, line] = viewer.references;
  assert.deepEqual([first.kind, second.kind, line.kind], ['point', 'point', 'line']);
  assert.equal(line.kind === 'line' && line.options.from, first.name);
  assert.equal(line.kind === 'line' && line.options.to, second.name);
  viewer.dispose();
});

test('a rejected Shift chain adds no point or line and does not escape the input handler', async () => {
  const { viewer, click } = await setup();
  click(190, 150);
  const before = viewer.references.map((ref) => ({
    name: ref.name,
    kind: ref.kind,
    removed: ref.removed,
    options: ref.options,
  }));
  let events = 0;
  const stop = viewer.on('referencechange', () => events++);
  const store = (
    viewer as unknown as { referenceStore: { addChain: (...args: unknown[]) => unknown } }
  ).referenceStore;
  const addChain = store.addChain;
  store.addChain = () => {
    throw new ViewerError('InvalidValue', 'rejected line');
  };
  try {
    assert.doesNotThrow(() => click(210, 150, { shiftKey: true }));
    assert.deepEqual(
      viewer.references.map((ref) => ({
        name: ref.name,
        kind: ref.kind,
        removed: ref.removed,
        options: ref.options,
      })),
      before,
    );
    assert.equal(events, 0);
  } finally {
    stop();
    store.addChain = addChain;
    viewer.dispose();
  }
});

test('a Shift chain starts fresh after a group change', async () => {
  const { viewer, click } = await setup();
  click(190, 150);
  viewer.selectionGroup = 'green';
  click(210, 150, { shiftKey: true });
  assert.deepEqual(
    viewer.references.map((reference) => reference.kind),
    ['point', 'point'],
  );
  assert.deepEqual(
    viewer.references.map((reference) => reference.options.group),
    ['orange', 'green'],
  );
  viewer.dispose();
});

test('a plain point replaces the previous chain endpoint', async () => {
  const { viewer, click } = await setup();
  click(180, 150);
  click(200, 150);
  click(220, 150, { shiftKey: true });
  const [first, second, third, line] = viewer.references;
  assert.deepEqual(
    [first.kind, second.kind, third.kind, line.kind],
    ['point', 'point', 'point', 'line'],
  );
  assert.equal(line.kind === 'line' && line.options.from, second.name);
  assert.equal(line.kind === 'line' && line.options.to, third.name);
  viewer.dispose();
});

test('Escape ends a chain started by a plain point', async () => {
  const { viewer, click, key } = await setup();
  click(190, 150);
  key('keydown', 'Escape');
  click(210, 150, { shiftKey: true });
  assert.deepEqual(
    viewer.references.map((r) => r.kind),
    ['point', 'point'],
  );
  viewer.dispose();
});

test('shift chains points with lines', async () => {
  const { viewer, click } = await setup();
  click(190, 150, { shiftKey: true });
  click(210, 150, { shiftKey: true });
  click(200, 150);
  assert.deepEqual(
    viewer.references.map((r) => r.kind),
    ['point', 'point', 'line', 'point'],
  );
  viewer.dispose();
});

test('ctrl snaps to a vertex within 8 px', async () => {
  const { viewer, renderer, click } = await setup();
  const edge = frontEdge(renderer);
  const point = [edge.points[0], edge.points[1], edge.points[2]] as [number, number, number];
  const at = viewer.screenPosition(point);
  click(at.x + 2, at.y, { ctrlKey: true });
  assert.equal(viewer.references[0]?.kind, 'point');
  assert.equal(
    viewer.references[0]?.kind === 'point' && viewer.references[0].options.snap,
    'vertex',
  );
  viewer.dispose();
});

test('public pointer path previews empty space and a snapped point before placement', async () => {
  const { viewer, renderer, click } = await setup();
  const move = (x: number, y: number, ctrlKey: boolean) =>
    renderer.send({
      type: 'pointermove',
      id: 1,
      device: 'mouse',
      button: -1,
      buttons: 0,
      x,
      y,
      shiftKey: false,
      ctrlKey,
      altKey: false,
      metaKey: false,
    });
  const preview = () =>
    renderer
      .of('setOverlay')
      .filter(([name]) => name === 'reference-preview')
      .at(-1)?.[1];
  move(5, 5, false);
  assert.equal(preview(), null);
  click(5, 5);
  assert.equal(viewer.references.length, 0);
  const edge = frontEdge(renderer);
  const p = edge.points;
  const at = viewer.screenPosition([(p[0] + p[3]) / 2, (p[1] + p[4]) / 2, (p[2] + p[5]) / 2]);
  move(at.x, at.y + 2, true);
  const shape = (preview() as Array<{ type: string; position: readonly number[] }> | null)?.[0];
  assert.equal(shape?.type, 'point');
  click(at.x, at.y + 2, { ctrlKey: true });
  const point = viewer.references[0];
  assert.equal(point?.kind, 'point');
  if (point.kind === 'point') assert.deepEqual(shape?.position, point.options.at.toArray());
  viewer.dispose();
});

test('ctrl snaps to an edge when no vertex is near', async () => {
  const { viewer, renderer, click } = await setup();
  const edge = frontEdge(renderer);
  const p = edge.points;
  const at = viewer.screenPosition([(p[0] + p[3]) / 2, (p[1] + p[4]) / 2, (p[2] + p[5]) / 2]);
  renderer.send({
    type: 'pointermove',
    id: 1,
    device: 'mouse',
    x: at.x,
    y: at.y + 2,
    button: -1,
    buttons: 0,
    shiftKey: false,
    ctrlKey: true,
    altKey: false,
    metaKey: false,
  });
  assert.ok(
    renderer
      .of('setOverlay')
      .some(
        ([name, shapes]) =>
          name === 'reference-preview' &&
          Array.isArray(shapes) &&
          shapes.some((shape) => shape.type === 'point'),
      ),
  );
  click(at.x, at.y + 2, { ctrlKey: true });
  assert.equal(viewer.references[0]?.kind === 'point' && viewer.references[0].options.snap, 'edge');
  viewer.dispose();
});

test('snapped edges use a face attachment only on the same occurrence', async () => {
  const { viewer, renderer, click } = await setup();

  const originalSnap = renderer.snapAt.bind(renderer);
  const originalSurface = renderer.pickSurface.bind(renderer);
  renderer.snapAt = () => ({
    point: new Vec3(1, 2, 3),
    kind: 'edge',
    id: 'Edge(1)',
    model: 'shown',
    instance: '/2',
  });
  renderer.pickSurface = () => {
    const camera = renderer.camera;
    assert.ok(camera, 'setup provides a camera');
    const surface = originalSurface(camera, 200, 150);
    assert.ok(surface, 'the test point hits a surface');
    return { ...surface, model: 'box', instance: '/0' };
  };
  click(200, 150, { ctrlKey: true });
  assert.deepEqual(viewer.references[0].options, {
    kind: 'point',
    name: 'orange point 1',
    group: 'orange',
    model: 'shown',
    at: new Vec3(1, 2, 3),
    snap: 'edge',
  });
  renderer.pickSurface = () => null;
  click(200, 150, { ctrlKey: true });
  assert.equal(
    viewer.references[1]?.kind === 'point' && viewer.references[1].options.on,
    undefined,
  );
  renderer.snapAt = originalSnap;
  renderer.pickSurface = originalSurface;
  viewer.dispose();
});

test('removing a point badge ends a pending chain', async () => {
  const { viewer, renderer, click } = await setup();
  click(190, 150, { shiftKey: true });
  viewer.references
    .filter((r) => r.kind === 'point' && r.options.group === 'orange')
    .forEach((r) => {
      r.remove();
    });
  click(210, 150, { shiftKey: true });
  assert.deepEqual(
    viewer.references.map((r) => r.kind),
    ['point'],
  );
  assert.ok(
    !viewer.references.some((r) => r.kind === 'line'),
    'no deleted endpoint reaches the shared references',
  );
  const shapes = renderer
    .of('setOverlay')
    .filter(([name]) => name === 'references')
    .at(-1)?.[1];
  assert.ok(Array.isArray(shapes) && !shapes.some((s) => s.type === 'line'));
  click(190, 150, { shiftKey: true });
  assert.deepEqual(
    viewer.references.map((r) => r.kind),
    ['point', 'point', 'line'],
  );
  viewer.dispose();
});

test('snap on leaves a face untouched when no edge or vertex is within 8 px', async () => {
  const { viewer, renderer, click } = await setup();
  const camera = renderer.camera;
  assert.ok(camera);
  assert.ok(renderer.pickSurface(camera, 200, 150));
  assert.equal(renderer.snapAt(camera, 200, 150, 8), null);
  click(200, 150, { ctrlKey: true });
  assert.equal(viewer.references.length, 0);
  viewer.dispose();
});

function edgeScene(a: [number, number, number], b: [number, number, number]): PickScene {
  const scene = new PickScene();
  scene.updateBody({
    model: 'm',
    body: 'edge',
    whole: true,
    faces: [],
    removedFaces: [],
    edges: [{ id: 'edge', points: new Float32Array([...a, ...b]), vertices: ['a', 'b'] }],
    removedEdges: [],
    bounds: { min: a, max: b },
    closed: false,
    warnings: [],
  });
  scene.setInstances('m', 'edge', [
    { path: '/0', matrix: [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1] },
  ]);
  return scene;
}

test('snap finds an edge across the canvas with both endpoints off screen', () => {
  const scene = edgeScene([-10, 0, 0], [10, 0, 0]);
  const camera: CameraState = {
    target: [0, 0, 0],
    direction: [0, 0, -1],
    up: [0, 1, 0],
    height: 2,
  };
  const rect = { left: 0, top: 0, width: 100, height: 100 };
  assert.equal(project(camera, rect, [-10, 0, 0]).visible, false);
  assert.equal(project(camera, rect, [10, 0, 0]).visible, false);
  const hit = snapAt(scene, camera, 50, 52, 8, rect);
  assert.equal(hit?.model, 'm');
  assert.equal(hit?.instance, '/0');
  assert.equal(hit?.kind, 'edge');
  assert.ok(Math.abs(hit.point[0]) < 1e-6);
});

test('snap interpolates a perspective edge at different depths', () => {
  const scene = edgeScene([-2, 0, 0], [2, 0, -10]);
  const camera: CameraState = {
    projection: 'perspective',
    target: [0, 0, 0],
    direction: [0, 0, -1],
    up: [0, 1, 0],
    height: 10,
    distance: 10,
  };
  const rect = { left: 0, top: 0, width: 100, height: 100 };
  const a = project(camera, rect, [-2, 0, 0]),
    b = project(camera, rect, [2, 0, -10]);
  const hit = snapAt(scene, camera, (a.x + b.x) / 2, 50, 8, rect);
  assert.equal(hit?.kind, 'edge');
  assert.ok(Math.abs(hit.point[0] + 2 / 3) < 1e-6);
  assert.ok(Math.abs(hit.point[2] + 10 / 3) < 1e-6);
  const at = project(camera, rect, hit.point.toArray());
  assert.ok(Math.abs(at.x - (a.x + b.x) / 2) < 1e-6);
});

test('a chosen plane uses one quarter of the model bounding-box diagonal even below 1 mm', async () => {
  const { viewer, click, renderer } = await setup(0.2);
  viewer.referenceTool.kind = 'plane';
  click(200, 150);
  const overlays = renderer.of('setOverlay').filter(([name]) => name === 'references');
  const sent = overlays.at(-1)?.[1];
  assert.ok(Array.isArray(sent));
  const shapes: readonly Shape[] = sent;
  const polygon = shapes.find((shape) => shape.type === 'polygon');
  assert.ok(polygon?.type === 'polygon');
  const outline = shapes.find((shape) => shape.type === 'line');
  assert.ok(outline?.type === 'line');
  assert.equal(polygon.style.depth, 'model');
  assert.equal(outline.style.depth, 'model');
  assert.deepEqual(outline.points, [...polygon.points, polygon.points[0]]);
  const [a, b] = polygon.points;
  const side = Math.hypot(...a.map((v, i) => v - b[i]));
  assert.ok(Math.abs(side - (Math.sqrt(3) * 0.2) / 4) < 1e-5);
  const candidate = renderer.of('setReferenceCandidates').at(-1)?.[0];
  assert.ok(Array.isArray(candidate) && candidate.length === 1);
  assert.ok(Math.abs(candidate[0].size - side) < 1e-5, 'the hit square matches the drawn plane');
  viewer.dispose();
});

test('the axis choice ignores Shift for placement', async () => {
  const { viewer, click, key, renderer } = await setup();
  viewer.referenceTool.kind = 'axis';
  click(200, 150, { shiftKey: true });
  assert.deepEqual(
    viewer.references.map((r) => r.kind),
    ['axis'],
  );
  key('keyup', 'Shift');
  assert.equal(viewer.references.length, 1);
  assert.ok(
    renderer
      .of('setOverlay')
      .some(
        ([name, shapes]) =>
          name === 'references' &&
          Array.isArray(shapes) &&
          shapes.some((s) => s.type === 'line' && s.arrows === 'end'),
      ),
  );
  viewer.dispose();
});

test('the plane choice previews and places one plane with the surface normal', async () => {
  const { viewer, click, renderer } = await setup();
  viewer.referenceTool.kind = 'plane';
  renderer.send({
    type: 'pointermove',
    id: 1,
    device: 'mouse',
    x: 210,
    y: 150,
    button: -1,
    buttons: 0,
    shiftKey: true,
    ctrlKey: false,
    altKey: false,
    metaKey: false,
  });
  assert.ok(
    renderer
      .of('setOverlay')
      .some(
        ([name, shapes]) =>
          name === 'reference-preview' &&
          Array.isArray(shapes) &&
          shapes.some((s) => s.type === 'polygon' && s.style.depth === 'model') &&
          shapes.some((s) => s.type === 'line' && s.style.depth === 'model'),
      ),
  );
  click(210, 150, { shiftKey: true });
  const [plane] = viewer.references;
  assert.equal(plane.kind, 'plane');
  if (plane.kind === 'plane') assert.ok(Math.abs(plane.options.normal[2]) > 0.9);
  viewer.dispose();
});

test('a plane picked on a face retains its surface in the format 5 record', async () => {
  const { viewer, renderer, click } = await setup();
  const camera = renderer.camera;
  assert.ok(camera);
  const surface = renderer.pickSurface(camera, 200, 150);
  assert.ok(surface);
  viewer.referenceTool.kind = 'plane';
  click(200, 150);
  const [plane] = viewer.references;
  assert.equal(plane.kind, 'plane');
  if (plane.kind === 'plane')
    assert.deepEqual(plane.options.on, {
      path: surface.instance,
      id: surface.id,
    });
  const value = record(
    viewer,
    { state: { generation: 'fixture' } },
    { version: 1, model: viewer.shownModel },
    ARTIFACT_LIMITS,
  );
  assert.equal(value?.format, 5);
  assert.deepEqual(value?.tree, { selected: null, hidden: [] });
  assert.equal(value?.revisions, null);
  const shared = value?.groups[0].references[0];
  assert.equal(shared.kind, 'plane');
  assert.deepEqual(shared.on, {
    part: 'box',
    id: surface.id,
    instance: surface.instance,
  });
  viewer.dispose();
});

test('changing the group recolours the current reference preview without moving', async () => {
  const { viewer, renderer } = await setup();
  renderer.send({
    type: 'pointermove',
    id: 1,
    device: 'mouse',
    x: 200,
    y: 150,
    button: -1,
    buttons: 0,
    shiftKey: false,
    ctrlKey: false,
    altKey: false,
    metaKey: false,
  });
  const preview = () =>
    renderer
      .of('setOverlay')
      .filter(([name]) => name === 'reference-preview')
      .at(-1)?.[1] as Array<{ style: { color: string } }> | null;
  assert.equal(preview()?.[0].style.color, groupHex('orange'));
  viewer.selectionGroup = 'green';
  assert.equal(preview()?.[0].style.color, groupHex('green'));
  viewer.dispose();
});

test('plain move previews the point and leaving clears it', async () => {
  const { viewer, renderer } = await setup();
  renderer.send({
    type: 'pointermove',
    id: 1,
    device: 'mouse',
    x: 200,
    y: 150,
    button: -1,
    buttons: 0,
    shiftKey: false,
    ctrlKey: false,
    altKey: false,
    metaKey: false,
  });
  const preview = () =>
    renderer
      .of('setOverlay')
      .filter(([name]) => name === 'reference-preview')
      .at(-1)?.[1];
  const shown = preview();
  assert.ok(
    Array.isArray(shown) && shown.some((shape) => shape.type === 'point'),
    JSON.stringify(shown),
  );
  renderer.send({ type: 'pointerleave' });
  assert.equal(preview(), null);
  viewer.dispose();
});

test('modifiers do nothing new when the tool is off', async () => {
  const { viewer, click } = await setup();
  viewer.referenceTool.on = false;
  click(200, 150, { ctrlKey: true, altKey: true });
  assert.equal(viewer.selection.length, 1);
  click(200, 150, { shiftKey: true });
  assert.equal(viewer.selection.length, 0);
  assert.equal(viewer.references.length, 0);
  viewer.dispose();
});
