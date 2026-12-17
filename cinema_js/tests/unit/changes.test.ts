// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { bodyChanges, changedFaces } from '../../src/kernel/changes.ts';
import { localBodies, releaseBodies, snapshot } from '../../src/kernel/golf-types.ts';
import { KernelHost } from '../../src/kernel/host.ts';
import { type BodyChanges, meshByFace } from '../../src/kernel/mesh.ts';
import type { KernelEvent } from '../../src/kernel/protocol.ts';
import { PickScene, pickAt } from '../../src/render/pick.ts';
import { golf, wireAndPoint } from './golf.ts';

const filleted = () => {
  const box = golf.Part.cuboid(10, 10, 10);
  const edges = new golf.EdgeList();
  edges.push(box.edges().to_array()[0]);
  const before = snapshot(box);
  box.fillet(edges, 1);
  return { box: before, next: box };
};

test('the same part shown again changes nothing', () => {
  const box = golf.Part.cuboid(10, 10, 10);
  const result = changedFaces(box, box);
  assert.ok(!result.whole && result.faces.size === 0);
});

test('an edit changes its own faces and the faces next to them', () => {
  const { box, next } = filleted();
  const result = changedFaces(box, next);
  assert.ok(!result.whole);
  const record = next.debug_record();
  for (const key of [...(record?.made_keys() ?? []), ...(record?.changed_keys() ?? [])]) {
    const id = key.text();
    if (id.startsWith('Face')) {
      assert.ok(result.faces.has(id), id);
    }
  }
  // golf gives a changed face a new id, and an untouched face keeps its own.
  const before = new Set(
    box
      .faces()
      .to_array()
      .map((f) => f.debug_record_key().text()),
  );
  const changed =
    record
      ?.changed_keys()
      .map((k) => k.text())
      .filter((id) => id.startsWith('Face')) ?? [];
  assert.ok(changed.length > 0 && changed.every((id) => !before.has(id)));
  const kept = next
    .faces()
    .to_array()
    .filter((f) => before.has(f.debug_record_key().text()));
  assert.ok(
    kept.length > 0 &&
      kept.every((f) => !result.whole && !result.removed.has(f.debug_record_key().text())),
  );
});

test('a rebuilt part is replaced whole and a rigid move keeps all local mesh records', () => {
  const a = golf.Part.cuboid(80, 60, 10);
  assert.equal(changedFaces(a, golf.Part.cuboid(80, 60, 12)).whole, true);
  assert.equal(changedFaces(a, a.fork()).whole, true);
  const colourBranch = a.fork();
  const original = snapshot(colourBranch);
  colourBranch.set_colour(Float64Array.of(1, 0, 0));
  assert.equal(changedFaces(original, colourBranch).whole, true);
  const beforeMove = snapshot(a);
  a.move_by(golf.Location.translation(1, 0, 0));
  assert.deepEqual(changedFaces(beforeMove, a), {
    whole: false,
    faces: new Set(),
    edges: new Set(),
    removed: new Set(),
  });
  assert.equal(changedFaces(undefined, a).whole, true);
});

test('the kernel sends the tree, then the changed faces of a part shown again', async () => {
  const { box, next } = filleted();
  const host = new KernelHost(golf, 'page');
  const events: KernelEvent[] = [];
  host.emit = (event) => events.push(event);
  const show = (id: number, part: typeof box) =>
    host.handle({ v: 1, id, kind: 'show', payload: { model: 'm', name: 'p', part } });
  await show(1, box);
  await show(2, next);
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.deepEqual(
    events.map((e) => e.kind),
    ['tree', 'changes', 'tree', 'changes'],
  );
  const bodies = events.filter((e) => e.kind === 'changes').map((e) => e.payload as BodyChanges);
  assert.ok(bodies[0].whole && bodies[0].faces.length === 6);
  assert.ok(!bodies[1].whole && bodies[1].faces.length > 0);
});

test('recolouring and clearing a face sends just its unchanged id', () => {
  const part = golf.Part.cuboid(2, 3, 4);
  const face = part.faces().to_array()[0];
  for (const colour of [Float64Array.of(1, 0, 0), undefined]) {
    const before = snapshot(part);
    part.set_face_colour(face, colour);
    assert.deepEqual(changedFaces(before, part), {
      whole: false,
      faces: new Set([face.debug_record_key().text()]),
      edges: new Set(),
      removed: new Set(),
    });
    before.free();
  }
});

test('editing a free edge and a point updates the draw, picks and bounds beside a kept box', () => {
  const solid = golf.Part.cuboid(1, 1, 1);
  const list = <T>(items: T[]) => ({ to_array: () => items, free: () => {} });
  const empty = () => list([]);
  const revision = (version: number, x?: number): typeof solid => {
    const edge = {
      debug_record_key: () => golf.VolatileRecordKey.parse(`Edge(40v${version})`),
      kind: () => 0,
      length: () => 2,
      radius: () => undefined,
      faces: empty,
      vertices: empty,
      point_at: (_: unknown, t: number) => [x, 2 * t, 0],
    };
    const point = {
      debug_record_key: () => golf.VolatileRecordKey.parse(`Vertex(50v${version})`),
      edges: empty,
      point: () => [(x ?? 0) + 5, 0, 0],
    };
    return Object.assign(Object.create(solid), {
      revision_id: () =>
        `${'0'.repeat(47)}1.${'0'.repeat(15)}1.${version.toString(16).padStart(16, '0')}`,
      part_stream: () => `${'0'.repeat(47)}1.${'0'.repeat(15)}1`,
      edges: () => list([...solid.edges().to_array(), ...(x === undefined ? [] : [edge])]),
      vertices: () => list([...solid.vertices().to_array(), ...(x === undefined ? [] : [point])]),
    });
  };
  const scene = new PickScene();
  const hit = (x: number, y: number) =>
    pickAt(
      scene,
      {
        direction: [0, 0, -1],
        up: [0, 1, 0],
        target: [x, y, 0],
        height: 2,
      },
      50,
      50,
      { left: 0, top: 0, width: 100, height: 100 },
    ).map((h) => h.id);
  let previous: typeof solid | undefined;
  for (const [v, x] of [
    [1, 10],
    [3, 20],
    [5, undefined],
  ] as const) {
    const next = revision(v, x);
    const draw = bodyChanges('m', 'box', previous, next, 0.1, 15);
    assert.ok(draw);
    assert.equal(draw.faces.length, previous ? 0 : 6);
    scene.updateBody(draw);
    scene.setInstances('m', 'box', [
      { path: '/0', matrix: [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1] },
    ]);
    if (x !== undefined) {
      assert.equal(draw.bounds.max[0], x + 5);
      assert.ok(draw.edges.some((e) => e.free && e.id === `Edge(40v${v})`));
      assert.ok(hit(x, 1).includes(`Edge(40v${v})`));
      assert.ok(hit(x + 5, 0).includes(`Vertex(50v${v})`));
    } else {
      assert.ok(draw.bounds.max[0] <= 1);
    }
    if (previous) {
      const oldX = v === 3 ? 10 : 20;
      assert.deepEqual(hit(oldX, 1), []);
      assert.deepEqual(hit(oldX + 5, 0), []);
    }
    previous = next;
  }
});

test('the live stage draws only the product of a part, and nothing of an empty product', async () => {
  const solids = new golf.PartList();
  solids.push(golf.Part.cuboid(2, 2, 2));
  solids.push(golf.Part.cuboid(2, 2, 2, golf.Location.translation(20, 0, 0)));
  const part = golf.Part.union(solids);
  const [first] = part.bodies().to_array();
  const chosen = new golf.BodyList();
  chosen.push(first);
  part.set_product(chosen, new golf.SheetList(), new golf.WireframeList());
  const host = new KernelHost(golf, 'page');
  const events: KernelEvent[] = [];
  host.emit = (e) => events.push(e);
  const show = (id: number) =>
    host.handle({ v: 1, kind: 'show', id, payload: { model: 'm', name: 'p', part } });
  await show(1);
  part.set_product(new golf.BodyList(), new golf.SheetList(), new golf.WireframeList());
  await show(2);
  await new Promise((resolve) => setTimeout(resolve, 0));
  const drawn = events
    .filter((e) => e.kind === 'changes')
    .map((e) => e.payload as BodyChanges)
    .map((c) => [c.whole, c.faces.length, c.edges.length, c.points?.length]);
  // The tool cube is not drawn; then nothing is.
  assert.deepEqual(drawn, [
    [true, 6, 12, 0],
    [true, 0, 0, 0],
  ]);
  host.close();
});

test('moving one of two bodies updates both live occurrences without a mesh payload', async () => {
  const solids = new golf.PartList();
  solids.push(golf.Part.cuboid(2, 2, 2));
  solids.push(golf.Part.cuboid(2, 2, 2, golf.Location.translation(20, 0, 0)));
  const part = golf.Part.union(solids);
  const host = new KernelHost(golf, 'page');
  const events: KernelEvent[] = [];
  host.emit = (e) => events.push(e);
  const show = (id: number) =>
    host.handle({
      v: 1,
      kind: 'show',
      id,
      payload: {
        model: 'm',
        name: 'pair',
        part,
        options: { at: [golf.Location.IDENTITY, golf.Location.translation(0, 10, 0)] },
      },
    });
  const first = await show(1);
  assert.deepEqual((first.payload as { effect: { added: string[] } }).effect.added, [
    '/0',
    '/0/0',
    '/0/0/0',
    '/0/0/1',
    '/0/1',
    '/0/1/0',
    '/0/1/1',
  ]);
  assert.equal(host.model('m')?.instance('/0/0'), undefined);
  const keys = host
    .model('m')
    ?.definition('pair')
    ?.bodies?.map((b) => b.part.revision_id());
  assert.equal(keys?.length, 2);
  assert.equal(keys?.[0], keys?.[1], 'both meshes read the same local part');
  const leaves = () =>
    host
      .treeOf('m')
      .nodes.filter((n) => n.kind === 'instance')
      .map((n) => {
        assert.ok(n.part && n.location);
        return { path: n.path, part: n.part, location: n.location };
      });
  const before = leaves();
  assert.equal(before.length, 4);
  const changes = events.filter((e) => e.kind === 'changes');
  assert.equal(changes.length, 2);
  const picks = new PickScene();
  for (const event of changes) picks.updateBody(event.payload as BodyChanges);
  const place = () => {
    for (const name of new Set(leaves().map((n) => n.part))) {
      picks.setInstances(
        'm',
        name,
        leaves()
          .filter((n) => n.part === name)
          .map((n) => ({ path: n.path, matrix: n.location })),
      );
    }
  };
  const hit = (x: number, y: number) =>
    pickAt(picks, { direction: [0, 0, -1], up: [0, 1, 0], target: [x, y, 0], height: 4 }, 50, 50, {
      left: 0,
      top: 0,
      width: 100,
      height: 100,
    }).map((h) => h.instance);
  place();
  assert.ok(hit(0, 0).includes(before[0].path));
  part
    .bodies()
    .to_array()[0]
    .move_by(part, golf.Location.translation(7, 0, 0));
  events.length = 0;
  const again = await show(2);
  assert.deepEqual(
    (again.payload as { effect: { replaced: string[] } }).effect.replaced,
    before.map((leaf) => leaf.path),
  );
  assert.deepEqual(
    host
      .model('m')
      ?.definition('pair')
      ?.bodies?.map((b) => b.part.revision_id()),
    keys,
  );
  assert.deepEqual(
    events.map((e) => e.kind),
    ['tree'],
  );
  assert.deepEqual(
    leaves().map((n, i) => n.location[12] - before[i].location[12]),
    [7, 0, 7, 0],
  );
  place();
  assert.deepEqual(hit(0, 0), []);
  assert.ok(hit(7, 0).includes(before[0].path));
  assert.ok(hit(7, 10).includes(before[2].path));
  assert.ok(hit(20, 0).includes(before[1].path));
  host.close();
});

test('moving a live wire or isolated point sends only its new placement', async () => {
  const group = new golf.Group('').with_part(wireAndPoint(0, [1, 0, 0]));
  const bytes = golf.export_transfer(group, 0.1, 15);
  // Each leaf of the file is a part of its own: the cube, the wire and the point.
  const parts = golf
    .import_transfer(bytes)
    .fork_parts()
    .filter((part) => part.num_wireframes() > 0);
  assert.equal(parts.length, 2);
  for (const part of parts) {
    const host = new KernelHost(golf, 'page');
    const events: KernelEvent[] = [];
    host.emit = (event) => events.push(event);
    const show = (id: number) =>
      host.handle({
        v: 1,
        id,
        kind: 'show',
        payload: { model: 'm', name: 'body', part },
      });
    await show(1);
    assert.ok(events.some((e) => e.kind === 'changes'));
    part.move_by(golf.Location.translation(5, 0, 0));
    events.length = 0;
    await show(2);
    assert.deepEqual(
      events.map((e) => e.kind),
      ['tree'],
    );
    host.close();
  }
});

/** The change messages a host sends for the first show of `part`. */
async function shownChanges(part: ReturnType<typeof golf.Part.empty>) {
  const host = new KernelHost(golf, 'page');
  const events: KernelEvent[] = [];
  host.emit = (e) => events.push(e);
  const reply = await host.handle({
    v: 1,
    id: 1,
    kind: 'show',
    payload: { model: 'm', name: 'p', part },
  });
  assert.equal(reply.kind, 'result');
  const changes = events.filter((e) => e.kind === 'changes').map((e) => e.payload as BodyChanges);
  return { host, changes };
}

/** What `run` gives, and the kernel's mesh calls on parts, bodies and sheets while it runs. */
async function meshCalls<T>(run: () => Promise<T>): Promise<[T, string[]]> {
  type Meshed = { prototype: { mesh: (...args: unknown[]) => unknown } };
  const calls: string[] = [];
  const classes: [string, Meshed][] = [
    ['Part', golf.Part as unknown as Meshed],
    ['Body', golf.Body as unknown as Meshed],
    ['Sheet', golf.Sheet as unknown as Meshed],
  ];
  const originals = classes.map(([name, kind]) => {
    const original = kind.prototype.mesh;
    kind.prototype.mesh = function (this: unknown, ...args: unknown[]) {
      calls.push(name);
      return original.apply(this, args);
    };
    return original;
  });
  try {
    return [await run(), calls];
  } finally {
    classes.forEach(([, kind], i) => {
      kind.prototype.mesh = originals[i];
    });
  }
}

/** The box round some points, each list flat x, y, z. */
function boundsOf(lists: Float32Array[]): BodyChanges['bounds'] {
  const min = [Infinity, Infinity, Infinity];
  const max = [-Infinity, -Infinity, -Infinity];
  for (const list of lists) {
    for (let i = 0; i < list.length; i += 1) {
      min[i % 3] = Math.min(min[i % 3], list[i]);
      max[i % 3] = Math.max(max[i % 3], list[i]);
    }
  }
  return { min, max };
}

test('the viewer row of a moved body meshes in the body s own frame', async () => {
  const part = golf.Part.cuboid(2, 3, 4);
  const [body] = part.bodies().to_array();
  body.move_by(part, golf.Location.translation(4, 0, 0));
  const { host, changes } = await shownChanges(part);
  assert.equal(changes.length, 1);
  assert.deepEqual(changes[0].bounds, { min: [0, 0, 0], max: [2, 3, 4] });
  const [leaf] = host.treeOf('m').nodes.filter((n) => n.kind === 'instance');
  assert.deepEqual(leaf.location?.slice(12, 15), [3, -1.5, -2]);
  host.close();
});

test('a thread a part records is drawn on its body in the body s own frame', async () => {
  const part = golf.Part.cylinder(3, 10);
  const [body] = part.bodies().to_array();
  body.move_by(part, golf.Location.translation(4, 0, 0));
  const { host, changes } = await shownChanges(part);
  // The body's own frame puts the rod's ends at z 0 and 10.
  assert.deepEqual([changes[0].bounds.min[2], changes[0].bounds.max[2]], [0, 10]);
  assert.deepEqual(changes[0].threads, []);
  const edit = part.thread(
    part.faces().of_kind(part, golf.SurfaceKind.Cylinder),
    'M6',
    undefined,
    undefined,
    undefined,
    undefined,
    undefined,
  );
  const [group] = edit.groups();
  const thread = group.thread();
  if (!thread) throw new Error('the thread is recorded');
  const id = thread.debug_record_key().text();
  const faces = thread
    .faces(part)
    .to_array()
    .map((f) => f.debug_record_key().text());
  const events: KernelEvent[] = [];
  host.emit = (e) => events.push(e);
  const shown = await host.handle({
    v: 1,
    id: 2,
    kind: 'show',
    payload: { model: 'm', name: 'p', part },
  });
  assert.equal(shown.kind, 'result');
  const [change] = events.filter((e) => e.kind === 'changes').map((e) => e.payload as BodyChanges);
  assert.deepEqual([change.whole, change.faces.length], [false, 0]);
  const [shade] = change.threads ?? [];
  assert.deepEqual(
    [shade.id, shade.faces, shade.origin, shade.axis, shade.extent, shade.external],
    [id, faces, [0, 0, 0], [0, 0, 1], [0, 10], true],
  );
  const circles = change.edges.filter((e) => e.record === id);
  assert.deepEqual(
    circles.map((e) => [e.id, e.face, e.points[2]]),
    [
      [`${id}/0`, faces[0], 0],
      [`${id}/1`, faces[0], 10],
    ],
  );
  host.close();
});

test('a wireframe row of an arc is bounded by its drawn line, with no kernel mesh', async () => {
  const box = golf.Part.cuboid(2, 2, 2);
  const corner = box.vertices().highest(box, golf.Axis.Z).to_array()[0];
  const [cx, cy, cz] = corner.point(box);
  const only = new golf.VertexList();
  only.push(corner);
  // A vertex turned about an axis 3 mm from it sweeps a quarter circle.
  const axis = new golf.Axis(Float64Array.of(cx - 3, cy, cz), Float64Array.of(0, 0, 1));
  const part = box
    .revolve_entities(new golf.FaceList(), new golf.EdgeList(), only, axis, 90)
    .part();
  assert.equal(part.num_wireframes(), 1);
  part.set_product(new golf.BodyList(), new golf.SheetList(), part.wireframes());
  const [shown, calls] = await meshCalls(() => shownChanges(part));
  assert.deepEqual(calls, []);
  assert.equal(shown.changes.length, 1);
  const [arc] = shown.changes;
  assert.deepEqual(arc.faces, []);
  assert.equal(arc.closed, false);
  assert.equal(arc.edges.length, 1);
  // A quarter circle of radius 3 at the host's 0.12 mm chord and 15 degrees: 6 segments, 7 points.
  assert.equal(arc.edges[0].points.length, 21);
  assert.deepEqual(arc.points, []);
  assert.deepEqual(arc.bounds, boundsOf(arc.edges.map((e) => e.points)));
  shown.host.close();
  // The row's own mesh is empty, with empty bounds, so the drawn line alone bounds the row.
  const [row] = localBodies(part);
  const [own, ownCalls] = await meshCalls(async () =>
    meshByFace(row.part, 0.1, 15, undefined, row),
  );
  assert.deepEqual(ownCalls, []);
  assert.deepEqual(own, {
    faces: [],
    closed: false,
    warnings: [],
    bounds: { min: [Infinity, Infinity, Infinity], max: [-Infinity, -Infinity, -Infinity] },
  });
  releaseBodies([row]);
});

test('a product of a cube, a wire and a point meshes the cube alone', async () => {
  const part = wireAndPoint(0, [1, 0, 0]);
  const [shown, calls] = await meshCalls(() => shownChanges(part));
  assert.deepEqual(calls, ['Body']);
  const drawn = shown.changes.map((c) => [c.faces.length, c.edges.length, c.points?.length]);
  assert.deepEqual(drawn, [
    [6, 12, 0],
    [0, 0, 1],
    [0, 1, 0],
  ]);
  for (const change of shown.changes.slice(1)) {
    assert.deepEqual(
      change.bounds,
      boundsOf([
        ...change.edges.map((e) => e.points),
        ...(change.points ?? []).map((p) => p.position),
      ]),
    );
  }
  shown.host.close();
});
