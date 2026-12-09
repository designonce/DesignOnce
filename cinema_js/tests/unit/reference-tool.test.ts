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
import { project } from '../../src/core/projection.ts';
import { Vec3 } from '../../src/core/vec3.ts';
import { directTransport } from '../../src/kernel/client.ts';
import { createKernel } from '../../src/kernel/kernel.ts';
import { dataModuleLoader } from '../../src/kernel/module-loader.ts';
import { PickScene, snapAt } from '../../src/render/pick.ts';
import { golf } from './golf.ts';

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
  const key = (type: 'keydown' | 'keyup', name: string) =>
    renderer.send({
      type,
      key: name,
      shiftKey: name === 'Shift' && type === 'keydown',
      repeat: false,
    });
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

test('click places a point on the face', async () => {
  const { viewer, click } = await setup();
  viewer.group = 'green';
  click();
  const [point] = viewer.references.list();
  assert.equal(point.kind, 'point');
  if (point.kind === 'point') {
    assert.equal(point.colour, 'green');
    assert.ok(point.on?.id.startsWith('Face'));
    assert.equal(point.at[2], 5);
  }
  assert.equal(viewer.selection.length, 0);
  viewer.dispose();
});

test('measure and references exclude each other without changing the saved selection', async () => {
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
    rows.flatMap((row) => row.faces).every((face) => face.style.color !== groupHex('orange')),
  );
  click(220);
  assert.equal(viewer.selection.length, 1);
  viewer.referenceTool.on = true;
  assert.equal(viewer.measureTool.on, false);
  assert.equal(viewer.selection.length, 1);
  await new Promise<void>((resolve) => queueMicrotask(resolve));
  const restored = renderer.of('setStyles').at(-1)?.[2] as typeof rows;
  assert.ok(restored[0].faces.some((face) => face.style.color === groupHex('orange')));
  viewer.dispose();
});

test('a plain point starts a Shift chain', async () => {
  const { viewer, click } = await setup();
  click(190, 150);
  click(210, 150, { shiftKey: true });
  const [first, second, line] = viewer.references.list();
  assert.deepEqual([first.kind, second.kind, line.kind], ['point', 'point', 'line']);
  assert.equal(line.kind === 'line' && line.from, first.name);
  assert.equal(line.kind === 'line' && line.to, second.name);
  viewer.dispose();
});

test('a plain point replaces the previous chain endpoint', async () => {
  const { viewer, click } = await setup();
  click(180, 150);
  click(200, 150);
  click(220, 150, { shiftKey: true });
  const [first, second, third, line] = viewer.references.list();
  assert.deepEqual(
    [first.kind, second.kind, third.kind, line.kind],
    ['point', 'point', 'point', 'line'],
  );
  assert.equal(line.kind === 'line' && line.from, second.name);
  assert.equal(line.kind === 'line' && line.to, third.name);
  viewer.dispose();
});

test('Escape ends a chain started by a plain point', async () => {
  const { viewer, click, key } = await setup();
  click(190, 150);
  key('keydown', 'Escape');
  click(210, 150, { shiftKey: true });
  assert.deepEqual(
    viewer.references.list().map((r) => r.kind),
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
    viewer.references.list().map((r) => r.kind),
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
  assert.equal(viewer.references.list()[0]?.kind, 'point');
  assert.equal(
    viewer.references.list()[0]?.kind === 'point' && viewer.references.list()[0].snap,
    'vertex',
  );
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
  assert.equal(
    viewer.references.list()[0]?.kind === 'point' && viewer.references.list()[0].snap,
    'edge',
  );
  viewer.dispose();
});

test('snapped edges retain their own model and instance even without a surface hit', async () => {
  const { viewer, renderer, click } = await setup();
  const originalSnap = renderer.snapAt.bind(renderer);
  const originalSurface = renderer.pickSurface.bind(renderer);
  renderer.snapAt = () => ({
    point: new Vec3(1, 2, 3),
    kind: 'edge',
    id: 'Edge(1)',
    model: 'other',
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
  assert.deepEqual(viewer.references.list()[0], {
    kind: 'point',
    name: 'orange point 1',
    colour: 'orange',
    model: 'other',
    at: new Vec3(1, 2, 3),
    snap: 'edge',
    on: { model: 'other', path: '/2', instance: '/2', id: 'Edge(1)' },
  });
  renderer.pickSurface = () => null;
  click(200, 150, { ctrlKey: true });
  assert.deepEqual(
    viewer.references.list()[1]?.kind === 'point' && viewer.references.list()[1].on,
    { model: 'other', path: '/2', instance: '/2', id: 'Edge(1)' },
  );
  renderer.snapAt = originalSnap;
  renderer.pickSurface = originalSurface;
  viewer.dispose();
});

test('removing a point badge ends a pending chain', async () => {
  const { viewer, renderer, click } = await setup();
  click(190, 150, { shiftKey: true });
  viewer.references.removeKind('orange', 'point');
  click(210, 150, { shiftKey: true });
  assert.deepEqual(
    viewer.references.list().map((r) => r.kind),
    ['point'],
  );
  assert.ok(
    !viewer.references.list().some((r) => r.kind === 'line'),
    'no deleted endpoint reaches the shared references',
  );
  const shapes = renderer
    .of('setOverlay')
    .filter(([name]) => name === 'references')
    .at(-1)?.[1];
  assert.ok(Array.isArray(shapes) && !shapes.some((s) => s.type === 'line'));
  click(190, 150, { shiftKey: true });
  assert.deepEqual(
    viewer.references.list().map((r) => r.kind),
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
  assert.deepEqual(viewer.references.list(), []);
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
  const at = project(camera, rect, hit.point);
  assert.ok(Math.abs(at.x - (a.x + b.x) / 2) < 1e-6);
});

test('alt plane uses one quarter of the model bounding-box diagonal even below 1 mm', async () => {
  const { viewer, click, renderer } = await setup(0.2);
  click(200, 150, { altKey: true, shiftKey: true });
  const overlays = renderer.of('setOverlay').filter(([name]) => name === 'references');
  const shapes = overlays.at(-1)?.[1];
  assert.ok(Array.isArray(shapes));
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

test('alt click places one axis', async () => {
  const { viewer, click, key, renderer } = await setup();
  click(200, 150, { altKey: true });
  assert.deepEqual(
    viewer.references.list().map((r) => r.kind),
    ['axis'],
  );
  key('keyup', 'Alt');
  assert.equal(viewer.references.list().length, 1);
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

test('alt and shift preview and place one plane with the surface normal', async () => {
  const { viewer, click, renderer } = await setup();
  renderer.send({
    type: 'pointermove',
    id: 1,
    device: 'mouse',
    x: 210,
    y: 150,
    button: -1,
    shiftKey: true,
    ctrlKey: false,
    altKey: true,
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
  click(210, 150, { altKey: true, shiftKey: true });
  const [plane] = viewer.references.list();
  assert.equal(plane.kind, 'plane');
  if (plane.kind === 'plane') assert.ok(Math.abs(plane.normal[2]) > 0.9);
  viewer.dispose();
});

test('a plane picked on a face retains its surface in the format 2 record', async () => {
  const { viewer, renderer, click } = await setup();
  const camera = renderer.camera;
  assert.ok(camera);
  const surface = renderer.pickSurface(camera, 200, 150);
  assert.ok(surface);
  click(200, 150, { altKey: true, shiftKey: true });
  const [plane] = viewer.references.list();
  assert.equal(plane.kind, 'plane');
  if (plane.kind === 'plane')
    assert.deepEqual(plane.on, {
      model: surface.model,
      path: surface.instance,
      instance: surface.instance,
      id: surface.id,
    });
  const value = record(
    viewer,
    { state: { generation: 'fixture' } },
    { version: 1, model: viewer.shownModel },
    ARTIFACT_LIMITS,
  );
  assert.equal(value?.format, 2);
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
  viewer.group = 'green';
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
  assert.ok(
    Array.isArray(preview()) && preview().some((shape) => shape.type === 'point'),
    JSON.stringify(
      renderer
        .of('setOverlay')
        .filter(([name]) => name === 'reference-preview')
        .at(-1),
    ),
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
  assert.equal(viewer.references.list().length, 0);
  viewer.dispose();
});
