// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Picking through each body's hierarchies against testing every triangle and segment.

import assert from 'node:assert/strict';
import { test } from 'node:test';
import type { CameraState } from '../../src/core/camera.ts';
import { type BodyChanges, meshByFace, sampleEdges } from '../../src/kernel/mesh.ts';
import {
  faceEdgeLines,
  facesTouchingBox,
  type Hit,
  PickScene,
  pickAt,
  pickRay,
  snapAt,
  triangleOverlapsBox,
} from '../../src/render/pick.ts';
import { golf } from './golf.ts';
import { scanAt, scanRay } from './pick-scan.ts';

test('triangle overlap finds crossings even with no vertex inside the box', () => {
  const box = { left: 0, top: 0, right: 10, bottom: 10 };
  const point = (x: number, y: number) => ({ x, y });
  assert.equal(triangleOverlapsBox([point(-5, 5), point(15, 5), point(5, 6)], box), true);
  assert.equal(triangleOverlapsBox([point(-10, -10), point(20, -10), point(5, 20)], box), true);
  assert.equal(triangleOverlapsBox([point(-5, 4), point(0, 5), point(-5, 6)], box), true);
  assert.equal(triangleOverlapsBox([point(-5, -5), point(-1, -5), point(-5, -1)], box), false);
  assert.equal(triangleOverlapsBox([point(5, 5), point(5, 5), point(5, 5)], box), false);
});

const IDENTITY = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];
const up = (z: number) => IDENTITY.map((v, i) => (i === 14 ? z : v));

/** Two 10 mm cubes, one 20 mm above the other, as instances /0 and /1. */
const stacked = () => {
  const box = golf.Part.cuboid(10, 10, 10);
  const mesh = meshByFace(box, 0.12, 15);
  const scene = new PickScene();
  scene.updateBody({
    model: 'm',
    body: 'box',
    whole: true,
    faces: mesh.faces,
    removedFaces: [],
    edges: sampleEdges(box, 0.12),
    removedEdges: [],
    bounds: mesh.bounds,
    closed: mesh.closed,
    warnings: [],
  });
  scene.setInstances('m', 'box', [
    { path: '/0', matrix: IDENTITY },
    { path: '/1', matrix: up(20) },
  ]);
  return { box, scene };
};

test('faces touching a perspective box omit triangles behind the eye and cut-away faces', () => {
  const { scene } = stacked();
  scene.setInstances('m', 'box', [
    { path: '/front', matrix: IDENTITY },
    { path: '/behind', matrix: up(100) },
  ]);
  const camera: CameraState = {
    projection: 'perspective',
    direction: [0, 0, -1],
    up: [0, 1, 0],
    target: [0, 0, 0],
    height: 50,
    fov: 50,
    distance: 50,
  };
  const box = { left: 48, top: 48, right: 52, bottom: 52 };
  const rect = { left: 0, top: 0, width: 100, height: 100 };
  const faces = facesTouchingBox(scene, camera, box, rect);
  assert.ok(faces.length > 0 && faces.every((f) => f.instance === '/front'));
  assert.deepEqual(
    facesTouchingBox(scene, camera, box, rect, () => false),
    [],
  );
});

test('face edges are drawn once per instance, in the group colour and on top', () => {
  const { scene } = stacked();
  const face = [...scene.bodies.values()][0].faces.values().next().value;
  assert.ok(face?.edges?.length);
  const faces = [
    { model: 'm', instance: '/0', id: face.id },
    { model: 'm', instance: '/0', id: face.id },
    { model: 'm', instance: '/1', id: face.id },
  ];
  const shapes = faceEdgeLines(scene, faces, '#00ff00');
  assert.equal(shapes.length, new Set(face.edges).size * 2);
  for (const shape of shapes) {
    assert.equal(shape.type, 'line');
    assert.equal(shape.style.color, '#00ff00');
    assert.equal(shape.style.depth, 'front');
  }
});

const random = (seed: number) => () => {
  seed = (seed * 1664525 + 1013904223) >>> 0;
  return seed / 2 ** 32;
};

/** A body of `faces` faces of random triangles, and `edges` random polylines, in a 40 mm cube. */
function body(name: string, seed: number, faces = 6, edges = 8): BodyChanges {
  const r = random(seed);
  const point = () => [r() * 40 - 20, r() * 40 - 20, r() * 40 - 20];
  return {
    model: 'm',
    body: name,
    whole: true,
    faces: Array.from({ length: faces }, (_, f) => {
      const count = 20;
      const positions = new Float32Array(count * 9);
      for (let i = 0; i < count; i++) {
        const a = point();
        for (let j = 0; j < 3; j++) {
          for (let k = 0; k < 3; k++) positions[i * 9 + j * 3 + k] = a[k] + r() * 8 - 4;
        }
      }
      return {
        id: `Face(${f + 1}v1)`,
        positions,
        normals: new Float32Array(positions.length),
        triangles: Uint32Array.from({ length: count * 3 }, (_, i) => i),
      };
    }),
    removedFaces: [],
    edges: Array.from({ length: edges }, (_, e) => {
      const n = e === 0 ? 1 : 2 + Math.floor(r() * 6);
      const points = new Float32Array(n * 3);
      let at = point();
      for (let i = 0; i < n; i++) {
        at = at.map((x) => x + r() * 6 - 3);
        points.set(at, i * 3);
      }
      return {
        id: `Edge(${e + 1}v1)`,
        points,
        vertices: [`Vertex(${e * 2 + 1}v1)`, `Vertex(${e * 2 + 2}v1)`],
      };
    }),
    removedEdges: [],
    bounds: { min: [-30, -30, -30], max: [30, 30, 30] },
    closed: false,
    warnings: [],
  };
}

const key = (h: Hit) => `${h.instance}|${h.kind}|${h.id}|${h.depth.toFixed(6)}`;
const same = (a: Hit[], b: Hit[], what: string) =>
  assert.deepEqual(a.map(key).sort(), b.map(key).sort(), what);

test('picking through the hierarchies finds what testing every triangle and segment finds', () => {
  const scene = new PickScene();
  const turn = (deg: number, x: number): number[] => {
    const c = Math.cos((deg * Math.PI) / 180);
    const s = Math.sin((deg * Math.PI) / 180);
    return [c, s, 0, 0, -s, c, 0, 0, 0, 0, 1, 0, x, 3, -2, 1];
  };
  for (const [i, name] of ['a', 'b', 'c'].entries()) {
    scene.updateBody(body(name, i + 1));
    scene.setInstances('m', name, [
      { path: `/${name}0`, matrix: turn(0, 0) },
      { path: `/${name}1`, matrix: turn(30 * (i + 1), 50) },
      {
        path: `/${name}2`,
        matrix: turn(-45, -40),
        offset: { position: [5, -7, 9], rotation: [20, -35, 60] },
      },
      { path: `/${name}3`, matrix: turn(10, 90), pickable: false },
    ]);
  }
  const r = random(99);
  for (let q = 0; q < 60; q++) {
    const origin: [number, number, number] = [r() * 160 - 60, r() * 80 - 40, 200];
    const direction: [number, number, number] = [r() - 0.5, r() - 0.5, -1];
    same(pickRay(scene, origin, direction), scanRay(scene, origin, direction), `ray ${q}`);
  }
  const rect = { left: 0, top: 0, width: 400, height: 300 };
  let found = 0;
  for (let q = 0; q < 60; q++) {
    // A camera's up is at right angles to its direction, as Camera keeps it.
    const d = [r() - 0.5, r() - 0.5, r() - 0.5];
    const dn = Math.hypot(...d);
    const direction = d.map((x) => x / dn) as [number, number, number];
    const z = [0, 0, 1];
    const along = direction[2];
    const u = z.map((x, k) => x - along * direction[k]);
    const un = Math.hypot(...u);
    const camera: CameraState = {
      target: [r() * 100 - 30, r() * 40 - 20, r() * 40 - 20],
      direction,
      up: u.map((x) => x / un) as [number, number, number],
      height: 20 + r() * 100,
    };
    const x = r() * 400;
    const y = r() * 300;
    const fast = pickAt(scene, camera, x, y, rect);
    found += fast.filter((h) => h.kind !== 'face').length;
    same(fast, scanAt(scene, camera, x, y, rect), `at ${q}`);
  }
  assert.ok(found > 0, 'some picks found edges or vertices, so the comparison means something');
});

test('a pick finds an instance where its position and rotation styles moved it', () => {
  const scene = new PickScene();
  scene.updateBody(body('a', 7, 1, 1));
  const identity = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];
  scene.setInstances('m', 'a', [{ path: '/a', matrix: identity }]);
  const before = pickRay(scene, [0, 0, 100], [0, 0, -1]).length;
  scene.setInstances('m', 'a', [
    { path: '/a', matrix: identity, offset: { position: [1000, 0, 0], rotation: [0, 0, 0] } },
  ]);
  assert.equal(pickRay(scene, [0, 0, 100], [0, 0, -1]).length, 0, 'nothing left where it was');
  assert.equal(pickRay(scene, [1000, 0, 100], [0, 0, -1]).length, before, 'found where it went');
});

test('an instance is drawn unless its styles hide it or make it fully transparent', () => {
  const { scene } = stacked();
  scene.setInstances('m', 'box', [
    { path: '/0', matrix: IDENTITY, drawn: false },
    { path: '/1', matrix: up(20) },
  ]);
  assert.deepEqual(
    ['/0', '/1', '/2'].map((path) => scene.isDrawn('m', path)),
    [false, true, false],
  );
});

test('an instance is shown unless its styles hide it; a transparent one is shown', () => {
  const { scene } = stacked();
  scene.setInstances('m', 'box', [
    { path: '/0', matrix: IDENTITY, drawn: false, shown: false },
    { path: '/1', matrix: up(20), drawn: false },
  ]);
  assert.deepEqual(
    ['/0', '/1', '/2'].map((path) => scene.isShown('m', path)),
    [false, true, false],
  );
});

test('ray and screen picking ignore hidden or transparent instances, including edges', () => {
  const { scene } = stacked();
  const rect = { left: 0, top: 0, width: 100, height: 100 };
  const camera: CameraState = {
    projection: 'perspective',
    direction: [0, 0, -1],
    up: [0, 1, 0],
    target: [0, 0, 0],
    height: 50,
    fov: 50,
    distance: 50,
  };
  for (const hidden of [false, true]) {
    scene.setInstances('m', 'box', [
      { path: '/0', matrix: IDENTITY },
      { path: '/1', matrix: up(20), drawn: false, pickable: hidden },
    ]);
    for (const hits of [
      pickRay(scene, [0, 0, 100], [0, 0, -1]),
      pickAt(scene, camera, 50, 50, rect),
      pickAt(scene, { ...camera, projection: 'orthographic' }, 50, 50, rect),
      pickAt(scene, camera, 60, 50, rect),
    ]) {
      assert.ok(hits.length > 0);
      assert.ok(
        hits.every((hit) => hit.instance === '/0'),
        JSON.stringify(hits),
      );
    }
  }
});

test('excluded face styles neither pick nor occlude a snap on a visible face', () => {
  const scene = new PickScene();
  const face = (id: string, z: number) => ({
    id,
    positions: new Float32Array([-5, -5, z, 5, -5, z, 5, 5, z, -5, 5, z]),
    normals: new Float32Array(12),
    triangles: new Uint32Array([0, 1, 2, 0, 2, 3]),
  });
  scene.updateBody({
    model: 'm',
    body: 'b',
    whole: true,
    faces: [face('Face(front)', 10), face('Face(back)', 0)],
    removedFaces: [],
    edges: [{ id: 'Edge(back)', points: new Float32Array([0, -1, 0, 0, 1, 0]), vertices: [] }],
    removedEdges: [],
    bounds: { min: [-5, -5, 0], max: [5, 5, 10] },
    closed: false,
    warnings: [],
  });
  const camera: CameraState = {
    direction: [0, 0, -1],
    up: [0, 1, 0],
    target: [0, 0, 0],
    height: 20,
  };
  const rect = { left: 0, top: 0, width: 100, height: 100 };
  scene.setInstances('m', 'b', [{ path: '/b', matrix: IDENTITY }]);
  assert.equal(pickRay(scene, [0, 0, 20], [0, 0, -1])[0].id, 'Face(front)');
  assert.equal(snapAt(scene, camera, 50, 50, 8, rect), null, 'front face occludes back edge');
  scene.setInstances('m', 'b', [{ path: '/b', matrix: IDENTITY, excludedFaces: ['Face(front)'] }]);
  assert.deepEqual(
    pickRay(scene, [0, 0, 20], [0, 0, -1]).map((hit) => hit.id),
    ['Face(back)', 'Face(back)'],
  );
  for (const view of [
    camera,
    { ...camera, projection: 'perspective' as const, distance: 30, fov: 50 },
  ]) {
    assert.equal(
      pickAt(scene, view, 50, 50, rect).find((hit) => hit.kind === 'face')?.id,
      'Face(back)',
    );
  }
  assert.equal(snapAt(scene, camera, 50, 50, 8, rect)?.id, 'Edge(back)');
});

test('snap checks beyond four occluded candidates, keeping vertex priority', () => {
  const scene = new PickScene();
  scene.updateBody({
    model: 'm',
    body: 'snap',
    whole: true,
    faces: [
      {
        id: 'Face(occluder)',
        positions: new Float32Array([-1, -1, 1, 1, -1, 1, 1, 1, 1, -1, 1, 1]),
        normals: new Float32Array(12),
        triangles: new Uint32Array([0, 1, 2, 0, 2, 3]),
      },
    ],
    removedFaces: [],
    edges: Array.from({ length: 6 }, (_, i) => ({
      id: `Edge(${i})`,
      points: new Float32Array([i < 5 ? 0 : 1.2, 0, i < 5 ? 0 : 2, 5, 0, i < 5 ? 0 : 2]),
      vertices: [`Vertex(${i})`, `Vertex(end${i})`],
    })),
    removedEdges: [],
    bounds: { min: [-1, -1, 0], max: [5, 1, 2] },
    closed: false,
    warnings: [],
  });
  scene.setInstances('m', 'snap', [{ path: '/snap', matrix: IDENTITY }]);
  const camera: CameraState = {
    direction: [0, 0, -1],
    up: [0, 1, 0],
    target: [0, 0, 0],
    height: 20,
  };
  const hit = snapAt(scene, camera, 50, 50, 8, { left: 0, top: 0, width: 100, height: 100 });
  assert.equal(hit?.id, 'Vertex(5)');
});

test('snap checks beyond four occluded edge points when there are no vertices', () => {
  const scene = new PickScene();
  scene.updateBody({
    model: 'm',
    body: 'edges',
    whole: true,
    faces: [
      {
        id: 'Face(occluder)',
        positions: new Float32Array([-1, -1, 1, 1, -1, 1, 1, 1, 1, -1, 1, 1]),
        normals: new Float32Array(12),
        triangles: new Uint32Array([0, 1, 2, 0, 2, 3]),
      },
    ],
    removedFaces: [],
    edges: Array.from({ length: 5 }, (_, i) => ({
      id: `Edge(${i})`,
      points: new Float32Array([
        i < 4 ? 0 : 1.2,
        -0.5,
        i < 4 ? 0 : 2,
        i < 4 ? 0 : 1.2,
        0.5,
        i < 4 ? 0 : 2,
      ]),
      vertices: [],
    })),
    removedEdges: [],
    bounds: { min: [-1, -1, 0], max: [1.2, 1, 2] },
    closed: false,
    warnings: [],
  });
  scene.setInstances('m', 'edges', [{ path: '/edges', matrix: IDENTITY }]);
  const camera: CameraState = {
    direction: [0, 0, -1],
    up: [0, 1, 0],
    target: [0, 0, 0],
    height: 20,
  };
  const hit = snapAt(scene, camera, 50, 50, 8, { left: 0, top: 0, width: 100, height: 100 });
  assert.equal(hit?.id, 'Edge(4)');
});

test('dense Ctrl snap picks the nearest vertex with few whole-scene ray picks', () => {
  const scene = new PickScene();
  const edges = Array.from({ length: 300 }, (_, i) => ({
    id: `Edge(${i})`,
    points: new Float32Array([i * 0.001, i * 0.001, 0, i * 0.001 + 0.01, i * 0.001, 0]),
    vertices: [`Vertex(${i * 2})`, `Vertex(${i * 2 + 1})`],
  }));
  scene.updateBody({
    model: 'm',
    body: 'dense',
    whole: true,
    faces: [
      {
        id: 'Face(back)',
        positions: new Float32Array([-10, -10, -1, 10, -10, -1, 10, 10, -1, -10, 10, -1]),
        normals: new Float32Array(12),
        triangles: new Uint32Array([0, 1, 2, 0, 2, 3]),
      },
    ],
    removedFaces: [],
    edges,
    removedEdges: [],
    bounds: { min: [-10, -10, -1], max: [10, 10, 0] },
    closed: false,
    warnings: [],
  });
  scene.setInstances('m', 'dense', [{ path: '/dense', matrix: IDENTITY }]);
  const camera: CameraState = {
    direction: [0, 0, -1],
    up: [0, 1, 0],
    target: [0, 0, 0],
    height: 20,
  };
  const rect = { left: 0, top: 0, width: 100, height: 100 };
  // pickRay iterates bodies.values once. snapAt itself also iterates it once.
  let scans = 0;
  const values = scene.bodies.values.bind(scene.bodies);
  scene.bodies.values = () => {
    scans++;
    return values();
  };
  const run = () => snapAt(scene, camera, 50, 50, 8, rect);
  const hit = run();
  assert.equal(hit?.id, 'Vertex(0)');
  assert.deepEqual(hit?.point.toArray(), [0, 0, 0]);
  assert.ok(scans - 1 <= 9, `expected at most nine whole-scene ray picks, got ${scans - 1}`);
});

test('a mark is hit as a mark, with no vertices at its ends', () => {
  const { scene } = stacked();
  const mark = {
    id: 'Mark(1v1)',
    points: new Float32Array([-2, -3, 5, 3, 4, 5]),
    vertices: [],
    face: 'Face(1v1)',
  };
  const body = [...scene.bodies.values()][0];
  scene.updateBody({
    model: 'm',
    body: 'box',
    whole: false,
    faces: [],
    removedFaces: [],
    edges: [mark],
    removedEdges: [],
    bounds: { min: [-5, -5, -5], max: [5, 5, 5] },
    closed: true,
    warnings: [],
  });
  assert.equal(body.edges.get(mark.id), mark);
  // Looking down, 50 mm high on a 100 px canvas: (0.5, 0.5) on the mark is at (51, 49), and its
  // end (3, 4) at (56, 42).
  const camera = { direction: [0, 0, -1], up: [0, 1, 0], target: [0, 0, 0], height: 50 } as const;
  const rect = { left: 0, top: 0, width: 100, height: 100 };
  for (const view of [camera, { ...camera, projection: 'perspective', fov: 50, distance: 50 }]) {
    const hits = pickAt(scene, view as CameraState, 51, 49, rect).filter(
      (h) => h.kind !== 'face' && h.instance === '/0',
    );
    assert.deepEqual(
      hits.map((h) => [h.kind, h.id]),
      [['mark', mark.id]],
    );
    const end = pickAt(scene, view as CameraState, 56, 42, rect);
    assert.ok(!end.some((h) => h.kind === 'vertex' && h.id.startsWith('Mark')));
  }
});

test("a thread's line is hit as a mark of the thread", () => {
  const { scene } = stacked();
  const line = {
    id: 'Thread(2v1)/3',
    record: 'Thread(2v1)',
    points: new Float32Array([-2, -3, 5, 3, 4, 5]),
    vertices: [],
    face: 'Face(1v1)',
  };
  scene.updateBody({
    model: 'm',
    body: 'box',
    whole: false,
    faces: [],
    removedFaces: [],
    edges: [line],
    removedEdges: [],
    bounds: { min: [-5, -5, -5], max: [5, 5, 5] },
    closed: true,
    warnings: [],
  });
  const camera = { direction: [0, 0, -1], up: [0, 1, 0], target: [0, 0, 0], height: 50 } as const;
  const rect = { left: 0, top: 0, width: 100, height: 100 };
  for (const view of [camera, { ...camera, projection: 'perspective', fov: 50, distance: 50 }]) {
    const hits = pickAt(scene, view as CameraState, 51, 49, rect).filter(
      (h) => h.kind !== 'face' && h.instance === '/0',
    );
    assert.deepEqual(
      hits.map((h) => [h.kind, h.id]),
      [['mark', 'Thread(2v1)']],
    );
  }
});

test('an edge 4 px from the cursor is hit, and one 8 px away is not', () => {
  const { scene } = stacked();
  // Looking down, 50 mm high on a 100 px canvas: 0.5 mm per pixel; the edge x = 5 is at 60 px.
  const camera = { direction: [0, 0, -1], up: [0, 1, 0], target: [0, 0, 0], height: 50 } as const;
  const rect = { left: 0, top: 0, width: 100, height: 100 };
  const near = pickAt(scene, { ...camera }, 56, 50, rect);
  assert.ok(near.some((h) => h.kind === 'edge'));
  const far = pickAt(scene, { ...camera }, 52, 50, rect);
  assert.ok(!far.some((h) => h.kind === 'edge'));
  const corner = pickAt(scene, { ...camera }, 58, 42, rect);
  assert.ok(corner.some((h) => h.kind === 'vertex'));
});

test('two placements of an isolated point pick their real vertex', () => {
  const scene = new PickScene();
  scene.updateBody({
    ...body('point', 1, 0, 0),
    points: [{ id: 'Vertex(3v7)', position: new Float32Array([0, 0, 0]) }],
  });
  scene.setInstances('m', 'point', [
    { path: '/0', matrix: IDENTITY },
    { path: '/1', matrix: up(5) },
  ]);
  const rect = { left: 0, top: 0, width: 100, height: 100 };
  for (const projection of ['perspective', 'orthographic'] as const) {
    const camera: CameraState = {
      target: [0, 0, 0],
      direction: [0, 0, -1],
      up: [0, 1, 0],
      height: 50,
      fov: 50,
      distance: 50,
      projection,
    };
    const hits = pickAt(scene, camera, 50, 50, rect);
    assert.deepEqual(hits.map((h) => [h.instance, h.kind, h.id]).sort(), [
      ['/0', 'vertex', 'Vertex(3v7)'],
      ['/1', 'vertex', 'Vertex(3v7)'],
    ]);
    assert.deepEqual(pickAt(scene, camera, 80, 80, rect), []);
  }
});
