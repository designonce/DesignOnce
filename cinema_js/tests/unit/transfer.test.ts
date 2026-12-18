// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Transfer files written by golf_js, read without the kernel.

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { KernelHost } from '../../src/kernel/host.ts';
import { registerInspect } from '../../src/kernel/inspect.ts';
import { fileKind, registerLoad } from '../../src/kernel/load.ts';
import type { BodyChanges } from '../../src/kernel/mesh.ts';
import type { KernelEvent } from '../../src/kernel/protocol.ts';
import { decode } from '../../src/transfer/msgpack.ts';
import { faceSuccessors, project, replayOwned } from '../../src/transfer/ownership.ts';
import {
  asBody,
  asId,
  asTransform,
  faceIdentity,
  fileLocalPartRevision,
  idText,
  instanceColours,
  instances,
  isTransfer,
  joinTransfer,
  modelEvents,
  readTransfer,
  type TransferFace,
  type TransferModel,
  type TransferThread,
  threadLines,
  threadShades,
} from '../../src/transfer/read.ts';
import { golf, wireAndPoint } from './golf.ts';
import { asInstance } from './instances.ts';

const assembly = () => {
  const block = golf.Part.cuboid(10, 8, 6);
  block.set_name('block');
  const pin = golf.Part.cylinder(2, 12);
  pin.set_name('pin');
  const placed = pin.fork();
  placed.move_by(golf.Location.translation(30, 0, 0));
  const placed2 = pin.fork();
  placed2.move_by(golf.Location.translation(20, 0, 0));
  return new golf.Group('assembly').with_part(block).with_part(placed2).with_part(placed);
};

const model = (bytes: Uint8Array): TransferModel => {
  const file = readTransfer(bytes);
  assert.equal(file.kind, 'model');
  return (file as { model: TransferModel }).model;
};

test('transfer mesh openings stay in the body frame and missing faces still warn', () => {
  const box = golf.Part.cuboid(10, 20, 30);
  const file = model(golf.export_transfer(new golf.Group('').with_part(box), 0.1, 15));
  const body = file.bodies[0];
  const complete = modelEvents('box', file).bodies[0];
  assert.equal(complete.closed, true);
  assert.deepEqual(complete.openings, new Float32Array());
  const z = complete.bounds.min[2];
  const bottom = body.faces?.find((face) =>
    face.mesh?.positions.every((value, i) => i % 3 !== 2 || value === z),
  );
  assert.ok(bottom?.mesh);
  for (const empty of [null, { ...bottom.mesh, triangles: new Uint32Array() }]) {
    bottom.mesh = empty;
    const opened = modelEvents('box', file).bodies[0];
    assert.equal(opened.closed, true, 'a meshing hole does not turn a solid into a sheet');
    assert.equal(opened.openings?.length, 12, 'the four open corners are reported once');
    assert.ok(opened.openings?.every((value, i) => i % 3 !== 2 || value === z));
    assert.match(opened.warnings[0], /1 faces .* have no mesh/);
  }
  body.closed = false;
  assert.equal(modelEvents('box', file).bodies[0].closed, false);
});

test('transfer history proves an unchanged face but not its removal and re-addition', () => {
  const plate = golf.Part.cuboid(1, 2, 3);
  const before = plate.fork();
  const source = model(golf.export_transfer(new golf.Group('').with_part(plate), 0.1, 15));
  const face = plate.faces().to_array()[0];
  const id = face.debug_record_key().text();
  const original = faceIdentity(source, '/0', id);
  assert.ok(original);
  plate.set_face_colour(face, Float64Array.of(1, 0, 0));
  const delta = readTransfer(golf.transfer_change(before, plate, 0.1, 15));
  assert.equal(delta.kind, 'change');
  const change = delta.change;
  const next = replayOwned(source, change);
  assert.deepEqual(faceSuccessors(source, next, change)(original), faceIdentity(next, '/0', id));
  const parsed = /^Face\((\d+)v(\d+)\)$/.exec(id);
  assert.ok(parsed);
  const versioned = { index: Number(parsed[1]), version: Number(parsed[2]) };
  const sameFace = next.bodies[0].faces?.find(
    (f) => f.id.index === versioned.index && f.id.version === versioned.version,
  );
  assert.ok(sameFace);
  const replacement = {
    ...change,
    bodies: change.bodies.map((row) => ({
      ...row,
      removed: { ...row.removed, faces: [...(row.removed.faces ?? []), versioned] },
      added: {
        ...row.added,
        faces: [...(row.added.faces ?? []), sameFace],
      },
    })),
  };
  const replaced = replayOwned(source, replacement);
  assert.ok(faceIdentity(replaced, '/0', id)); // The ID and path were reused.
  assert.equal(faceSuccessors(source, replaced, replacement)(original), null);
  const missing = {
    ...next,
    bodies: next.bodies.map((body) => ({
      ...body,
      faces: body.faces?.filter(
        (face) => face.id.index !== versioned.index || face.id.version !== versioned.version,
      ),
    })),
  };
  assert.equal(faceSuccessors(source, missing, change)(original), null);
  const newLeaf = '[999,1]';
  const occurrence = {
    ...next,
    root: {
      ...next.root,
      children: next.root.children?.map((node) => ({ ...node, leaf: newLeaf })),
    },
    source: {
      ...next.source,
      tree: {
        ...next.source.tree,
        leaves: next.source.tree.leaves.map((leaf) => ({ ...leaf, key: newLeaf })),
      },
    },
  };
  assert.equal(faceSuccessors(source, occurrence, change)(original), null);
  const otherRevision = golf.Part.cuboid(1, 1, 1).revision_id();
  const part = {
    ...next.source.parts[0],
    ownership: { ...next.source.parts[0].ownership, part: otherRevision },
  };
  const definition = {
    ...next,
    source: {
      ...next.source,
      parts: [part],
      tree: {
        ...next.source.tree,
        leaves: next.source.tree.leaves.map((leaf) => ({ ...leaf, part: otherRevision })),
      },
    },
  };
  assert.equal(faceSuccessors(source, definition, change)(original), null);
});

test('committed transfer recolour keeps proven attachments, while kernel rebuild removes them', async () => {
  const { viewer, session } = await transferViewer(false);
  try {
    const plate = golf.Part.cuboid(1, 2, 3);
    const loaded = await viewer.load(
      golf.export_transfer(new golf.Group('').with_part(plate), 0.1, 15),
    );
    const face = loaded.instance('/0').faceIds[0];
    const on = { path: '/0', id: face };
    const point = viewer.addReference({ kind: 'point', model: loaded, at: [0, 0, 0], on });
    const free = viewer.addReference({ kind: 'point', model: loaded, at: [1, 0, 0] });
    const line = viewer.addReference({
      kind: 'line',
      model: loaded,
      from: point.name,
      to: free.name,
    });
    const axis = viewer.addReference({
      kind: 'axis',
      model: loaded,
      anchor: [0, 0, 0],
      direction: [1, 0, 0],
      on,
    });
    const plane = viewer.addReference({
      kind: 'plane',
      model: loaded,
      origin: [0, 0, 0],
      normal: [0, 0, 1],
      on,
    });
    const before = plate.fork();
    const changed = plate
      .faces()
      .to_array()
      .find((f) => f.debug_record_key().text() === face);
    assert.ok(changed);
    plate.set_face_colour(changed, Float64Array.of(1, 0, 0));
    await loaded.applyChange(golf.transfer_change(before, plate, 0.1, 15));
    assert.deepEqual(
      viewer.references.map((ref) => ref.name),
      [point, axis, plane].map((ref) => ref.name),
    );
    assert.ok([free, line].every((ref) => ref.removed));
    // The kernel does not provide proof even if it returns the same face ID.
    const event = modelEvents(
      loaded.name,
      model(golf.export_transfer(new golf.Group('').with_part(plate), 0.1, 15)),
    );
    // A committed kernel geometry update has no transfer history.
    session.accept({ v: 1, kind: 'changes', payload: event.bodies[0] });
    assert.deepEqual(
      viewer.references.map((ref) => ref.name),
      [],
    );
    assert.ok([point, free, line, axis, plane].every((ref) => ref.removed));
  } finally {
    viewer.dispose();
  }
});

test('a transfer change that re-adds the same face ID removes its attached handles', async () => {
  const { viewer } = await transferViewer(false);
  try {
    const plate = golf.Part.cuboid(1, 2, 3);
    const bytes = golf.export_transfer(new golf.Group('').with_part(plate), 0.1, 15);
    const loaded = await viewer.load(bytes);
    const face = loaded.instance('/0').faceIds[0];
    const on = { path: '/0', id: face };
    const point = viewer.addReference({ kind: 'point', model: loaded, at: [0, 0, 0], on });
    const free = viewer.addReference({ kind: 'point', model: loaded, at: [1, 0, 0] });
    const line = viewer.addReference({
      kind: 'line',
      model: loaded,
      from: point.name,
      to: free.name,
    });
    const axis = viewer.addReference({
      kind: 'axis',
      model: loaded,
      anchor: [0, 0, 0],
      direction: [1, 0, 0],
      on,
    });
    const plane = viewer.addReference({
      kind: 'plane',
      model: loaded,
      origin: [0, 0, 0],
      normal: [0, 0, 1],
      on,
    });
    const before = plate.fork();
    const changed = plate
      .faces()
      .to_array()
      .find((row) => row.debug_record_key().text() === face);
    assert.ok(changed);
    plate.set_face_colour(changed, Float64Array.of(1, 0, 0));
    const [kind, record] = decodeFile(golf.transfer_change(before, plate, 0.1, 15));
    const edit = (record[0] as unknown[][])[0];
    const removed = edit[0] as unknown[][];
    const added = edit[1] as unknown[][];
    const original = (decodeFile(bytes)[1][0] as unknown[][])[0];
    const faceRows = original[4] as unknown[][];
    const row = faceRows.find((row) => idText('Face', asId(row[0])) === face);
    assert.ok(row);
    const faceRow = structuredClone(row);
    const edges = original[3] as unknown[][];
    for (const loop of faceRow[4] as unknown[][][])
      for (const coedge of loop) if (typeof coedge[0] === 'number') coedge[0] = edges[coedge[0]][0];
    removed[4] = [row[0]];
    added[4] = [faceRow];
    await loaded.applyChange(fileBytes([kind, record]));
    assert.ok(loaded.instance('/0').faceIds.includes(face));
    assert.deepEqual(
      viewer.references.map((ref) => ref.name),
      [],
    );
    assert.ok([point, free, line, axis, plane].every((ref) => ref.removed));
  } finally {
    viewer.dispose();
  }
});

test('accepted transfer rotations preserve length', () => {
  assert.deepEqual(
    asTransform([
      [0, 0, 0],
      [0, 0, 1.0000002, 0],
    ]).rotation,
    [0, 0, 1, 0],
  );
  assert.throws(() =>
    asTransform([
      [0, 0, 0],
      [0, 0, 2, 0],
    ]),
  );
  assert.throws(() =>
    asTransform([
      [Infinity, 0, 0],
      [0, 0, 1, 0],
    ]),
  );
});

test('a box has six faces with Face(…v…) ids, and twelve edge lines', () => {
  const block2 = golf.Part.cuboid(10, 8, 6);
  block2.set_name('block');
  const block = new golf.Group('').with_part(block2);
  const bytes = golf.export_transfer(block, 0.1, 15);
  assert.ok(isTransfer(bytes));
  const { nodes, bodies } = modelEvents('m', model(bytes));
  assert.equal(bodies.length, 1);
  assert.equal(bodies[0].faces.length, 6);
  // A flat face's one normal in the file is every point's in the scene.
  assert.ok(bodies[0].faces.every((f) => f.normals.length === f.positions.length));
  assert.ok(bodies[0].faces.every((f) => /^Face\(\d+v\d+\)$/.test(f.id)));
  assert.equal(bodies[0].edges.length, 12);
  assert.ok(bodies[0].edges.every((e) => e.vertices.length === 2));
  assert.deepEqual(bodies[0].bounds, { min: [0, 0, 0], max: [10, 8, 6] });
  const instance = nodes.find((n) => n.kind === 'instance');
  assert.deepEqual(instance?.location?.slice(12, 15), [-5, -4, -3]);
  assert.equal(bodies[0].closed, true);
  assert.equal(nodes.filter((n) => n.kind === 'instance').length, 1);
});

test('transfer faces list their edges', () => {
  const file = model(
    golf.export_transfer(new golf.Group('').with_part(golf.Part.cuboid(10, 8, 6)), 0.1, 15),
  );
  const body = file.bodies[0];
  const face = body.faces?.[0];
  assert.ok(face);
  const expected = (face.edges ?? []).map((reference) => {
    const edge = typeof reference === 'number' ? body.edges?.[reference] : reference;
    assert.ok(edge, `face edge ${JSON.stringify(reference)} is missing`);
    return idText('Edge', edge.id);
  });
  const drawn = modelEvents('m', file).bodies[0].faces.find(
    (mesh) => mesh.id === idText('Face', face.id),
  );
  assert.deepEqual(drawn?.edges, expected);
});

test('every part is an instance with its own body, where it was moved', () => {
  const { nodes, bodies } = modelEvents('m', model(golf.export_transfer(assembly(), 0.1, 15)));
  const instances = nodes.filter((n) => n.kind === 'instance');
  assert.equal(instances.length, 3);
  assert.equal(bodies.length, 3);
  assert.deepEqual(
    bodies.map(
      (b, i) => (b.bounds.min[0] + b.bounds.max[0]) / 2 + (instances[i].location?.[12] ?? 0),
    ),
    [0, 20, 30],
  );
});

test('a chosen product places its owners alone, and one the part lacks is refused', () => {
  const cubes = new golf.PartList();
  cubes.push(golf.Part.cuboid(2, 2, 2));
  cubes.push(golf.Part.cuboid(2, 2, 2, golf.Location.translation(5, 0, 0)));
  const pair = golf.Part.union(cubes);
  const chosen = new golf.BodyList();
  chosen.push(pair.bodies().to_array()[1]);
  pair.set_product(chosen, new golf.SheetList(), new golf.WireframeList());
  const bytes = golf.export_transfer(new golf.Group('').with_part(pair), 0.1, 15);
  const { nodes, bodies } = modelEvents('m', model(bytes));
  const instances = nodes.filter((n) => n.kind === 'instance');
  assert.equal(instances.length, 1);
  assert.deepEqual(
    bodies.map(
      (b, i) => (b.bounds.min[0] + b.bounds.max[0]) / 2 + (instances[i].location?.[12] ?? 0),
    ),
    [5],
  );
  const [kind, record] = decodeFile(bytes);
  const parts = record[0] as unknown[][];
  const withProduct = (product: unknown) =>
    fileBytes([
      kind,
      [
        parts.map((part) => {
          const [version, owned, others] = part[7] as unknown[];
          return [...part.slice(0, 7), [version, owned, others, product], ...part.slice(8)];
        }),
        ...record.slice(1),
      ],
    ]);
  const owned = (parts[0][7] as unknown[][])[1] as unknown[][];
  const [a, b] = owned.map((body) => body[0]);
  for (const product of [[[99, 1]], [a, a], [b, a]])
    assert.throws(
      () => readTransfer(withProduct(product)),
      /a product or use names an owner the part does not have/,
    );
});

test('face colour overrides the leaf, then the body and nearest node supply defaults', () => {
  const file = model(golf.export_transfer(assembly(), 0.1, 15));
  const red = { rgb: [1, 0, 0], alpha: 0.1 };
  const green = { rgb: [0, 1, 0] };
  const blue = { rgb: [0, 0, 1] };
  const yellow = { rgb: [1, 1, 0] };
  const children = file.root.children;
  const faces = file.bodies[0].faces;
  assert.ok(children);
  assert.ok(faces);
  file.parts[0].colour = yellow;
  children[0].colour = blue;
  file.bodies[0].colour = green;
  faces[0].colour = red;
  file.parts[1].colour = red;
  const placed = instances(file);
  const colours = instanceColours(file, placed);
  const first = faces[0].id;
  assert.equal(colours.get('block')?.base, '#ffff00');
  assert.equal(colours.get('block')?.faces.get(idText('Face', first)), '#ff0000');
  file.parts[0].colour = null;
  const inherited = instanceColours(file, instances(file)).get('block');
  assert.equal(inherited?.base, '#00ff00');
  assert.equal(inherited?.faces.get(idText('Face', first)), '#ff0000');
  file.bodies[0].colour = null;
  assert.equal(instanceColours(file, instances(file)).get('block')?.base, '#0000ff');
  assert.equal(colours.get('pin')?.base, '#ff0000');
  file.parts[1].colour = null;
  assert.equal(instanceColours(file, instances(file)).get('pin')?.base, '');
});

test('repeated part names agree between the transfer reader and kernel loader', async () => {
  const bytes = golf.export_transfer(assembly(), 0.1, 15);
  const names = instances(model(bytes)).map((instance) => instance.name);
  assert.deepEqual(names, ['block', 'pin', 'pin_2']);
  const host = new KernelHost(golf, 'page');
  registerLoad(host);
  const reply = await host.handle({
    v: 1,
    id: 1,
    kind: 'load',
    payload: { model: 'm', name: 'assembly.golf-transfer', bytes },
  });
  assert.equal(reply.kind, 'result');
  assert.deepEqual((reply.payload as { parts: string[] }).parts, names);
});

test('a transfer with fewer imported parts leaves the kernel model unchanged', async () => {
  const badGolf: typeof golf = {
    ...golf,
    import_transfer(bytes) {
      const imported = golf.import_transfer(bytes);
      const forkParts = imported.fork_parts.bind(imported);
      imported.fork_parts = () => {
        const parts = forkParts();
        parts.pop()?.free();
        return parts;
      };
      return imported;
    },
  };
  const host = new KernelHost(badGolf, 'page');
  registerLoad(host);
  host.showPart('m', 'existing', golf.Part.cuboid(1, 1, 1));
  const reply = await host.handle({
    v: 1,
    id: 1,
    kind: 'load',
    payload: {
      model: 'm',
      name: 'assembly.golf-transfer',
      bytes: golf.export_transfer(assembly(), 0.1, 15),
    },
  });
  assert.equal(reply.kind, 'error');
  assert.match((reply.payload as { message: string }).message, /transfer placement count differs/);
  assert.deepEqual(
    host.treeOf('m').nodes.map((node) => node.name),
    ['existing'],
  );
  host.close();
});

test('unnamed transfer parts and explicit fallback names stay addressable in the kernel', async () => {
  const group = ['', 'part-1', 'part-1_2', 'part-5', '', 'part-5_2'].reduce((group, name) => {
    const part = golf.Part.cuboid(1, 2, 3);
    part.set_name(name);
    return group.with_part(part);
  }, new golf.Group('root'));
  const bytes = golf.export_transfer(group, 0.1, 15);
  const names = instances(model(bytes)).map((instance) => instance.name);
  assert.deepEqual(names, ['part-1', 'part-1_2', 'part-1_2_2', 'part-5', 'part-5_2', 'part-5_2_2']);
  const host = new KernelHost(golf, 'page');
  registerLoad(host);
  const reply = await host.handle({
    v: 1,
    id: 1,
    kind: 'load',
    payload: { model: 'm', name: 'unnamed.golf-transfer', bytes },
  });
  assert.equal(reply.kind, 'result');
  assert.deepEqual((reply.payload as { parts: string[] }).parts, names);
  for (const name of names) {
    const removed = await host.handle({
      v: 1,
      id: 2,
      kind: 'remove',
      payload: { model: 'm', name },
    });
    assert.equal(removed.kind, 'result', JSON.stringify(removed.payload));
  }
  assert.deepEqual(host.model('m')?.nodes(), []);
});

test('an instance knows every group it is in, the outermost first', () => {
  const lead2 = golf.Part.cylinder(1, 4);
  lead2.set_name('lead');
  const loose2 = golf.Part.cuboid(1, 1, 1);
  loose2.set_name('loose');
  const nested = new golf.Group('assembly')
    .with_part(loose2)
    .with_group(new golf.Group('pencil').with_group(new golf.Group('tip').with_part(lead2)));
  const placed = instances(model(golf.export_transfer(nested, 0.1, 15)));
  assert.deepEqual(
    placed.map((i) => [i.name, i.group, i.groups]),
    [
      ['loose', undefined, []],
      ['lead', 'pencil', ['pencil', 'tip']],
    ],
  );
});

test('a node placement becomes its instance location', () => {
  const file = model(golf.export_transfer(assembly(), 0.1, 15));
  file.root.children = [
    {
      ...(file.root.children?.[0] ?? file.root),
      placement: { translation: [1, 2, 3], rotation: [0, 0, Math.SQRT1_2, Math.SQRT1_2] },
    },
  ];
  const instance = modelEvents('m', file).nodes.find((n) => n.kind === 'instance');
  const location = instance?.location ?? [];
  // The node also rotates the cuboid's body-local origin offset of (-5, -4, -3).
  assert.ok(location.slice(12, 15).every((v, i) => Math.abs(v - [5, -3, 0][i]) < 1e-12));
  // A quarter turn about z takes x to y.
  assert.ok(Math.abs(location[1] - 1) < 1e-12 && Math.abs(location[0]) < 1e-12);
});

test('the ids are the ones the kernel names after import', () => {
  const bytes = golf.export_transfer(assembly(), 0.1, 15);
  const read = golf.import_transfer(bytes);
  const { bodies } = modelEvents('m', model(bytes));
  const rows = read.entity_rows(0);
  try {
    const fileIds = rows
      .filter(({ entity }) => entity instanceof golf.Face)
      .map(({ file_id }) => file_id);
    assert.deepEqual(new Set(fileIds), new Set(bodies[0].faces.map((f) => f.id)));
  } finally {
    for (const { entity } of rows) entity.free();
    read.free();
  }
});

/** MessagePack for the values `decode` gives, so a test can write a file or change a written one. */
function encodeValue(value: unknown, out: number[] = []): number[] {
  const word = (n: number) => [n >>> 24, (n >>> 16) & 255, (n >>> 8) & 255, n & 255];
  if (value === null || value === undefined) out.push(0xc0);
  else if (typeof value === 'boolean') out.push(value ? 0xc3 : 0xc2);
  else if (typeof value === 'number' && Number.isInteger(value) && value >= 0 && value < 128)
    out.push(value);
  else if (typeof value === 'number' && Number.isInteger(value) && value >= 0 && value < 2 ** 32)
    out.push(0xce, ...word(value));
  else if (typeof value === 'number') {
    const bytes = new Uint8Array(8);
    new DataView(bytes.buffer).setFloat64(0, value);
    out.push(0xcb, ...bytes);
  } else if (value instanceof Uint8Array) {
    out.push(0xc6, ...word(value.length));
    for (const byte of value) out.push(byte);
  } else if (typeof value === 'string') {
    const text = new TextEncoder().encode(value);
    out.push(0xdb, ...word(text.length), ...text);
  } else if (Array.isArray(value)) {
    out.push(0xdd, ...word(value.length));
    for (const item of value) encodeValue(item, out);
  } else if (typeof value === 'object') {
    const entries = Object.entries(value);
    out.push(0xdf, ...word(entries.length));
    for (const [key, item] of entries) encodeValue(item, encodeValue(key, out));
  } else throw new Error('unsupported test value');
  return out;
}
const fileBytes = (value: unknown, version = 23) =>
  new Uint8Array([
    ...new TextEncoder().encode('GOLFTRNS'),
    version & 255,
    version >> 8,
    ...encodeValue(value),
  ]);
/** A file's kind and record, to change and write again with `fileBytes`. */
const decodeFile = (bytes: Uint8Array) => decode(bytes.subarray(10)) as [string, unknown[]];
const pose = [
  [0, 0, 0],
  [0, 0, 0, 1],
];
/** An assembly of one root node and no leaves. */
const occurrenceId = '1'.padStart(32, '0') + '0'.repeat(16) + '1'.padStart(16, '0');
const emptyAssembly = [[1, 1], [[[1, 1], '', pose, null, [], occurrenceId]], [], []];
/** A part revision as the file writes it: build 1, part 1, version 1. */
const revision = ['1'.padStart(48, '0'), '1'.padStart(16, '0'), '1'.padStart(16, '0')];
/** An ownership table of the part version `revision`. */
const ownershipRow = (bodies: unknown[] = [], others: unknown[] = []) => [
  revision,
  bodies,
  others,
  null,
];

test('display slots default and preserve styles, named and directional views', () => {
  for (const view of ['top', [1, 0, 0]]) {
    const display = [
      [['cube', true, false, ['Face(1v1)'], true]],
      view,
      [[0, 0, 1, 0]],
      true,
      true,
      ['cube'],
      [0, 0, 0, 1, 1, 1],
    ];
    assert.deepEqual(model(fileBytes(['model', [[], [], display, emptyAssembly]])).display, {
      parts: [{ name: 'cube', faint: true, hidden: false, highlight: ['Face(1v1)'], opaque: true }],
      view,
      section: [[0, 0, 1, 0]],
      section_ghost: true,
      show_hidden_edges: true,
      frame: ['cube'],
      frame_box: [0, 0, 0, 1, 1, 1],
    });
  }
  assert.equal(model(fileBytes(['model', [[], [], null, emptyAssembly]])).display, null);
  assert.deepEqual(
    model(fileBytes(['model', [[], [], [[['cube']], 'top'], emptyAssembly]])).display,
    {
      parts: [{ name: 'cube', faint: false, hidden: false, highlight: [], opaque: false }],
      view: 'top',
      section: [],
      section_ghost: false,
      show_hidden_edges: false,
      frame: [],
      frame_box: null,
    },
  );
});

test('a saved model draws the same occurrences as its ordinary export', () => {
  const group = assembly();
  const snapshot = golf.export_transfer(group, 0.1, 15, true);
  assert.equal(snapshot[8], 23);
  const regular = model(golf.export_transfer(group, 0.1, 15));
  const saved = model(snapshot);
  const geometry = (file: TransferModel) =>
    instances(file).map(({ occurrenceRef: _, ...instance }) => instance);
  assert.deepEqual(geometry(saved), geometry(regular));
  assert.deepEqual(saved.bodies, regular.bodies);
});

test('older versions ask for a rerun, and other versions and malformed files are refused', () => {
  const bytes = fileBytes(['model', [[], [], null, emptyAssembly]]);
  assert.equal(readTransfer(bytes).kind, 'model');
  for (const version of [2, 5, 6, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22]) {
    bytes[8] = version;
    assert.throws(
      () => readTransfer(bytes),
      new RegExp(`version ${version} came from an older golf-live; rerun the script`),
    );
  }
  for (const version of [0, 1, 24]) {
    bytes[8] = version;
    assert.throws(
      () => readTransfer(bytes),
      new RegExp(`version ${version}; this viewer reads version 23$`),
    );
  }
  const emptyIndex = readTransfer(fileBytes(['index', [[], [], null, emptyAssembly]]));
  assert.equal(emptyIndex.kind, 'index');
  if (emptyIndex.kind === 'index') assert.deepEqual(emptyIndex.index.parts, []);
  const fileLocalOwn = [['0'.repeat(48), '0000000000000001', '0000000000000001'], [], [], null];
  const emptyPart = readTransfer(
    fileBytes(['part', [[], [], [], [], [], null, null, fileLocalOwn, [], [], [], null], null]),
  );
  assert.equal(emptyPart.kind, 'part');
  assert.throws(
    () =>
      readTransfer(
        fileBytes([
          'part',
          [[], [], [], [], [], null, null, ownershipRow(), [], [], [], null],
          null,
        ]),
      ),
    /file-local row 1/,
  );
  assert.throws(() => readTransfer(new Uint8Array([1, 2, 3])), /not a transfer file/);
  // The layout field carries the shared assembly definitions and display roots.
  const record = [[], [], null, emptyAssembly, [], [], [[], [], occurrenceId, '']];
  assert.equal(readTransfer(fileBytes(['model', record])).kind, 'model');
  assert.throws(() => readTransfer(fileBytes(['model', [...record, null, null]])), /extra fields/);
  assert.throws(() => readTransfer(fileBytes(['model', record.slice(0, 3)])), /missing fields/);
});

test('a part reads its marks, and needs its ownership and marks', () => {
  const line = new Uint8Array(new Float32Array([0, 0, 0, 1, 2, 3]).buffer);
  const pcurve = [
    ['line', [0, 0], [1, 0]],
    [0, 0],
    [1, 0],
  ];
  const part = [
    [],
    [],
    [],
    [],
    [],
    null,
    'marked',
    ownershipRow(),
    [[0, [[[4, 1], pcurve, [0, 2], 1e-6, [line]]]]],
    [],
    [],
    null,
  ];
  assert.deepEqual(asBody(part).marks, [
    {
      face: 0,
      marks: [
        {
          id: { index: 4, version: 1 },
          range: [0, 2],
          tolerance: 1e-6,
          line: new Float32Array([0, 0, 0, 1, 2, 3]),
        },
      ],
    },
  ]);
  assert.deepEqual(asBody([...part.slice(0, 8), [], [], [], null]).marks, []);
  assert.throws(
    () => asBody([...part.slice(0, 8), null, [], [], null]),
    /a part's marks is not a record/,
  );
  assert.deepEqual(asBody([...part.slice(0, 8), [[0, []]], [], [], null]).marks, [
    { face: 0, marks: [] },
  ]);
  assert.throws(
    () => asBody([...part.slice(0, 8), [[0, null]], [], [], null]),
    /mark list is not a record/,
  );
  assert.throws(
    () => asBody([...part.slice(0, 8), [[0]], [], [], null]),
    /a face's marks is missing fields/,
  );
  assert.throws(() => asBody(part.slice(0, 9)), /a part is missing fields/);
  assert.throws(
    () => asBody([...part.slice(0, 7), null, [], [], [], null]),
    /body table is not a record/,
  );
  assert.throws(() => asBody([...part, null]), /extra fields/);
});

test("a part reads its threads' rows, and needs them", () => {
  const frame = [
    [1, 2, 3],
    [0, 0, 0, 1],
  ];
  const spec = ['listed', 'M6x1-6H', null];
  const thread = [
    [7, 1],
    [0, 2],
    spec,
    'M6x1-6H',
    'internal',
    'right',
    1,
    1,
    frame,
    2.5,
    [0, 10],
    [true, false],
    [null, 'run_out'],
    0.25,
    [-1, 10],
    6,
    4.917,
  ];
  const part = [[], [], [], [], [], null, 'tapped', ownershipRow(), [], [thread], [], null];
  assert.deepEqual(asBody(part).threads, [
    {
      id: { index: 7, version: 1 },
      faces: [0, 2],
      designation: 'M6x1-6H',
      side: 'internal',
      hand: 'right',
      starts: 1,
      pitch: 1,
      frame: { translation: [1, 2, 3], rotation: [0, 0, 0, 1] },
      radius: 2.5,
      phase: 0.25,
      extent: [-1, 10],
      major: 6,
      minor: 4.917,
    },
  ]);
  // Read from a file of this version, a part keeps its thread rows.
  const faceless = [...part.slice(0, 9), [thread.map((v, i) => (i === 1 ? [] : v))], [], null];
  const read = model(fileBytes(['model', [[faceless], [], null, emptyAssembly]]));
  assert.equal(read.source.parts[0].threads?.[0].designation, 'M6x1-6H');
  const withThread = (changed: unknown[]) => [...part.slice(0, 9), [changed], [], null];
  assert.throws(() => asBody(part.slice(0, 9)), /a part is missing fields/);
  assert.throws(
    () => asBody([...part.slice(0, 9), null, [], null]),
    /a part's threads is not a record/,
  );
  assert.throws(() => asBody(withThread(thread.slice(0, 16))), /a thread is missing fields/);
  assert.throws(() => asBody(withThread([...thread, null])), /a thread has extra fields/);
  const at = (index: number, value: unknown) => thread.map((v, i) => (i === index ? value : v));
  assert.throws(() => asBody(withThread(at(4, 'outside'))), /side is neither/);
  assert.throws(() => asBody(withThread(at(5, 'Left'))), /hand is neither/);
  assert.throws(() => asBody(withThread(at(14, [0]))), /extent is missing fields/);
  assert.throws(() => asBody(withThread(at(16, null))), /numbers are not finite/);
});

test('a thread is drawn as circles at the other diameter at its ends, and shades its faces', () => {
  // An M6 thread along x from 0 to 3.5 mm: the frame turns z onto x and starts at (1, 2, 3).
  const half = Math.SQRT1_2;
  const thread = (side: 'external' | 'internal'): TransferThread => ({
    id: { index: 7, version: 1 },
    faces: [1, { id: { index: 9, version: 1 } }],
    designation: 'M6',
    side,
    hand: 'left',
    starts: 2,
    pitch: 1,
    frame: { translation: [1, 2, 3], rotation: [0, half, 0, half] },
    radius: side === 'external' ? 3 : 2.5,
    phase: 0.25,
    extent: [0, 3.5],
    major: 6,
    minor: 5,
  });
  const faces = [
    { id: { index: 3, version: 1 } },
    { id: { index: 4, version: 2 } },
  ] as TransferFace[];
  // Each line as its radius about the axis and its distance along it, where all its points share
  // them, to a micrometre.
  const circle = (points: Float32Array) => {
    const at = (i: number) => {
      const [x, y, z] = [points[i] - 1, points[i + 1] - 2, points[i + 2] - 3];
      return [Math.hypot(y, z), x].map((v) => Math.round(v * 1000) / 1000);
    };
    const first = at(0);
    for (let i = 3; i < points.length; i += 3) assert.deepEqual(at(i), first);
    return first;
  };
  const shaft = threadLines([thread('external')], faces);
  assert.deepEqual(
    shaft.map((line) => [line.id, line.record, line.face, line.vertices, circle(line.points)]),
    [
      ['Thread(7v1)/0', 'Thread(7v1)', 'Face(4v2)', [], [2.5, 0]],
      ['Thread(7v1)/1', 'Thread(7v1)', 'Face(4v2)', [], [2.5, 3.5]],
    ],
  );
  // Each circle is closed.
  const { points } = shaft[0];
  assert.deepEqual([...points.subarray(0, 3)], [...points.subarray(points.length - 3)]);
  // In a hole, the end circles are at the major diameter.
  assert.deepEqual(
    threadLines([thread('internal')], faces).map((line) => circle(line.points)),
    [
      [3, 0],
      [3, 3.5],
    ],
  );
  const round = (v: number[]) => v.map((c) => Math.round(c * 1e9) / 1e9 + 0);
  const [shade] = threadShades([thread('internal')], faces);
  assert.deepEqual(
    { ...shade, axis: round(shade.axis), x: round(shade.x) },
    {
      id: 'Thread(7v1)',
      faces: ['Face(4v2)', 'Face(9v1)'],
      origin: [1, 2, 3],
      axis: [1, 0, 0],
      x: [0, 0, -1],
      pitch: 1,
      starts: 2,
      leftHand: true,
      phase: 0.25,
      extent: [0, 3.5],
      external: false,
    },
  );
  assert.throws(
    () => threadLines([{ ...thread('external'), faces: [5] }], faces),
    /a thread refers to a missing face/,
  );
});

test("a face's marks are lines named by the face, and a change replaces them", () => {
  const part = golf.Part.cuboid(10, 20, 30);
  const top = () => {
    const face = part.faces().highest(part, golf.Axis.Z).get(0);
    assert.ok(face);
    return face;
  };
  const mark = (xy: number[]) =>
    part.add_mark(
      top(),
      golf.Chain.polyline(part, Float64Array.from(xy)).move_by(
        part,
        golf.Location.translation(0, 0, 15),
      ),
    );
  const [made] = mark([-2, -3, 3, 4]);
  const once = new golf.Group('').with_part(part).fork_part(0);
  const marked = model(golf.export_transfer(new golf.Group('').with_part(once), 0.1, 15));
  const lines = (file: TransferModel) =>
    modelEvents('m', file).bodies[0].edges.filter((e) => e.face);
  const [first, ...others] = lines(marked);
  assert.deepEqual(others, []);
  assert.equal(first.face, top().debug_record_key().text());
  assert.equal(first.id, made.debug_record_key().text());
  assert.deepEqual(first.vertices, []);
  // A line is drawn with one segment, from end to end, in the body's frame.
  assert.equal(first.points.length, 6);

  // A second mark on the face: the change's row replaces the face's marks, and the first keeps its
  // id.
  const [second] = mark([-4, 5, -1, 8]);
  const changed = readTransfer(golf.transfer_change(once, part, 0.1, 15));
  assert.equal(changed.kind, 'change');
  if (changed.kind !== 'change') return;
  assert.deepEqual(
    lines(replayOwned(marked, changed.change)).map((e) => e.id),
    [made.debug_record_key().text(), second.debug_record_key().text()],
  );
});

test('malformed packed positions, normals and triangle widths are rejected', () => {
  for (const [positions, normals, triangles] of [
    [[0], [], [2]],
    [[], [0], [2]],
    [[], [], []],
    [[], [], [3]],
    [[], [], [2, 0]],
    [[], [], [4, 0]],
  ]) {
    const mesh = [new Uint8Array(positions), new Uint8Array(normals), new Uint8Array(triangles)];
    const face = [
      [1, 1],
      0,
      [
        [0, 0, 0],
        [0, 0, 0, 1],
      ],
      true,
      [],
      0,
      false,
      null,
      mesh,
    ];
    const part = [[], [], [], [], [face], null, null, ownershipRow(), [], [], [], null];
    assert.throws(
      () => readTransfer(fileBytes(['model', [[part], [], null, emptyAssembly]])),
      /whole points|whole triangles/,
    );
  }
});

test('same-named group occurrences have distinct references and preserve body copies', () => {
  const source = model(golf.export_transfer(assembly(), 0.1, 15));
  const part = (index: number) => ({
    name: 'copy',
    placement: { translation: [0, 0, 0], rotation: [0, 0, 0, 1] },
    part: index,
    children: [],
  });
  source.root.children = [0, 1].map(() => ({
    name: 'same',
    placement: source.root.placement,
    children: [part(0), part(0)],
  }));
  const nodes = modelEvents('m', source).nodes;
  assert.deepEqual(
    nodes.map((n) => [n.groups, n.groupRefs, n.body]),
    [
      [['same'], ['/0'], 0],
      [['same'], ['/0'], 0],
      [['same'], ['/1'], 0],
      [['same'], ['/1'], 0],
    ],
  );
});

test('the kernel reads a transfer without replacing its drawing, and inspects by its file ids', async () => {
  const host = new KernelHost(golf, 'page');
  registerLoad(host);
  registerInspect(host);
  const events: KernelEvent[] = [];
  host.emit = (event) => events.push(event);
  const bytes = golf.export_transfer(assembly(), 0.1, 15);
  assert.equal(fileKind('model.golf-transfer', bytes), 'transfer');
  const reply = await host.handle({
    v: 1,
    id: 1,
    kind: 'load',
    payload: { model: 'm', name: 'model.golf-transfer', bytes },
  });
  assert.equal(reply.kind, 'result');
  await new Promise((resolve) => setTimeout(resolve, 0));
  // The page drew the file itself: the kernel's tree and meshes would replace that drawing.
  assert.deepEqual(events, []);
  const drawn = modelEvents('m', model(bytes));
  assert.deepEqual(
    host
      .model('m')
      ?.nodes()
      .map((n) => n.path),
    drawn.nodes.map((n) => n.path),
  );
  const face = drawn.bodies[0].faces[0].id;
  const measured = await host.handle({
    v: 1,
    id: 2,
    kind: 'inspect',
    payload: { a: { model: 'm', path: '/0', ids: [face] } },
  });
  assert.equal(measured.kind, 'result', JSON.stringify(measured.payload));
});

test('the kernel applies change files to a transfer file before it reads it', async () => {
  const host = new KernelHost(golf, 'page');
  registerLoad(host);
  registerInspect(host);
  const before = golf.Part.cuboid(10, 8, 6);
  before.set_name('block');
  const after = before;
  const saved = new golf.Group('').with_part(before).fork_part(0);
  after.set_face_colour(before.faces().to_array()[0], Float64Array.of(1, 0, 0));
  const bytes = golf.export_transfer(new golf.Group('').with_part(saved), 0.1, 15);
  const change = golf.transfer_change(saved, after, 0.1, 15);
  await host.handle({
    v: 1,
    id: 1,
    kind: 'load',
    payload: { model: 'm', name: 'model.golf-transfer', bytes, changes: [change] },
  });
  const changed = readTransfer(change);
  assert.equal(changed.kind, 'change');
  const added =
    changed.kind === 'change' ? changed.change.bodies[0].faceColours[0]?.[0] : undefined;
  assert.ok(added, 'the change names the recoloured face');
  // The kernel knows the recoloured face by the change file's id.
  const measured = await host.handle({
    v: 1,
    id: 2,
    kind: 'inspect',
    payload: { a: { model: 'm', path: '/0', ids: [idText('Face', added)] } },
  });
  assert.equal(measured.kind, 'result', JSON.stringify(measured.payload));
});

test('an instance lists its drawn faces and finds their middle', async () => {
  const { createViewer } = await import('../../src/api/viewer.ts');
  const { FakeRenderer } = await import('../../src/api/fake-renderer.ts');
  const { Session } = await import('../../src/api/session.ts');
  const { createKernel } = await import('../../src/kernel/kernel.ts');
  const { directTransport } = await import('../../src/kernel/client.ts');
  const { dataModuleLoader } = await import('../../src/kernel/module-loader.ts');
  const session = new Session(async (s) => {
    s.host = createKernel(golf, 'page', dataModuleLoader);
    return directTransport(s.host);
  }, 'page');
  const viewer = createViewer(
    {} as HTMLElement,
    { kernel: 'page' },
    { session, port: () => new FakeRenderer() },
  );
  const bytes = golf.export_transfer(assembly(), 0.1, 15);
  const loaded = await viewer.load(bytes);
  const pin = loaded.children[1] as import('../../src/api/model.ts').Instance;
  assert.equal(pin.faceIds.length, 3);
  // A cylinder's edges include its two end circles.
  assert.ok(pin.edgeIds.length >= 2, `the pin's edges: ${pin.edgeIds}`);
  assert.ok(pin.edgeIds.every((id) => id.startsWith('Edge(')));
  const centre = pin.centre();
  assert.ok(centre);
  // The mean of the drawn points: inside the pin, which has radius 2 about x = 20, y = 0.
  assert.ok(Math.hypot(centre[0] - 20, centre[1]) < 2, `the middle is inside the pin: ${centre}`);
  assert.equal(pin.centre('Face(999v1)'), undefined);
});

test('a loaded transfer keeps its nested groups after the first kernel inspection', async () => {
  const { createViewer } = await import('../../src/api/viewer.ts');
  const { FakeRenderer } = await import('../../src/api/fake-renderer.ts');
  const { Session } = await import('../../src/api/session.ts');
  const { createKernel } = await import('../../src/kernel/kernel.ts');
  const { directTransport } = await import('../../src/kernel/client.ts');
  const { dataModuleLoader } = await import('../../src/kernel/module-loader.ts');
  const session = new Session(async (s) => {
    s.host = createKernel(golf, 'page', dataModuleLoader);
    return directTransport(s.host);
  }, 'page');
  const viewer = createViewer(
    {} as HTMLElement,
    { kernel: 'page' },
    {
      session,
      port: () => new FakeRenderer(),
    },
  );
  try {
    const lead2 = golf.Part.cuboid(1, 2, 3);
    lead2.set_name('lead');
    const assembly = new golf.Group('root').with_group(
      new golf.Group('outer').with_group(new golf.Group('inner').with_part(lead2)),
    );
    const model = await viewer.load(golf.export_transfer(assembly, 0.1, 15));
    const lead = model.find('lead') as import('../../src/api/model.ts').Instance;
    assert.deepEqual(
      [lead.group, lead.groups, lead.groupRefs],
      ['outer', ['outer', 'inner'], ['/0', '/0/0']],
    );
    await viewer.inspect(lead);
    assert.deepEqual(
      [lead.group, lead.groups, lead.groupRefs],
      ['outer', ['outer', 'inner'], ['/0', '/0/0']],
    );
  } finally {
    viewer.dispose();
  }
});

async function transferViewer(
  preloadKernel = true,
  modelColours = true,
  mode: 'page' | 'worker' = 'worker',
) {
  const { createViewer } = await import('../../src/api/viewer.ts');
  const { FakeRenderer } = await import('../../src/api/fake-renderer.ts');
  const { Session } = await import('../../src/api/session.ts');
  const { createKernel } = await import('../../src/kernel/kernel.ts');
  const { directTransport } = await import('../../src/kernel/client.ts');
  const { dataModuleLoader } = await import('../../src/kernel/module-loader.ts');
  const loads: number[] = [];
  let crash: (reason: string) => void = () => {};
  let refuse = false;
  const session = new Session(async (s) => {
    const host = createKernel(golf, 'page', dataModuleLoader);
    const handle = host.handle.bind(host);
    host.handle = async (request) => {
      if (request.kind === 'load') {
        loads.push((request.payload as { changes?: Uint8Array[] }).changes?.length ?? 0);
        if (refuse) {
          refuse = false;
          return {
            v: 1,
            id: request.id,
            kind: 'error',
            payload: { name: 'Error', message: 'read refused' },
          };
        }
      }
      return handle(request);
    };
    s.host = host;
    return {
      ...directTransport(host),
      onFailure: (handler) => {
        crash = handler;
      },
    };
  }, mode);
  const port = new FakeRenderer();
  const viewer = createViewer(
    {} as HTMLElement,
    { kernel: mode, preloadKernel, modelColours },
    { session, port: () => port },
  );
  return {
    viewer,
    port,
    session,
    loads,
    crash: () => crash('worker stopped'),
    refuse: () => {
      refuse = true;
    },
  };
}

async function untilTransfer(ready: () => boolean): Promise<void> {
  for (let i = 0; i < 200 && !ready(); i += 1)
    await new Promise((resolve) => setTimeout(resolve, 10));
  assert.ok(ready(), 'the transfer request settled');
}

for (const kernel of ['before', 'after'] as const)
  test(`a face-only recolour draws the new colour and sends no face mesh (${kernel} the kernel reads the file)`, async () => {
    const block = golf.Part.cuboid(10, 8, 6);
    block.set_name('block');
    const { viewer, port, loads } = await transferViewer(false);
    try {
      const loaded = await viewer.load(
        golf.export_transfer(new golf.Group('').with_part(block), 0.1, 15),
      );
      const instance = loaded.instance('/0');
      if (kernel === 'after') await instance.info();
      const face = block.faces().to_array()[0];
      const before = block.fork();
      block.set_face_colour(face, Float64Array.of(1, 0, 0));
      const bytes = golf.transfer_change(before, block, 0.1, 15);
      const change = readTransfer(bytes);
      assert.equal(change.kind, 'change');
      if (change.kind !== 'change') return;
      assert.deepEqual(
        change.change.bodies[0].faceColours.map(([id]) => idText('Face', id)),
        [face.debug_record_key().text()],
      );
      assert.deepEqual(
        change.change.record?.changed.map((id) => id.replace(/\(.*/, '')),
        ['Face'],
      );
      port.calls.length = 0;
      await loaded.applyChange(bytes);
      // A request waits for the kernel to read the change.
      if (kernel === 'after') await instance.info();
      await new Promise<void>(queueMicrotask);
      for (const [update] of port.of('applyChanges') as [BodyChanges][]) {
        assert.equal(update.whole, false);
        assert.deepEqual([update.faces, update.removedFaces], [[], []]);
      }
      assert.deepEqual(port.of('removeBody'), []);
      const rows = port.of('setStyles').at(-1)?.[2] as Array<{
        faces: Array<{ id: string; style: { color: string } }>;
      }>;
      assert.equal(
        rows[0].faces.find((f) => f.id === face.debug_record_key().text())?.style.color,
        '#ff0000',
      );
      assert.deepEqual(loads, kernel === 'after' ? [0, 1] : []);
    } finally {
      viewer.dispose();
    }
  });

test('a geometry edit keeps unchanged face selections and sends an incremental mesh', async () => {
  const part = golf.Part.cuboid(8, 8, 8);
  const before = part.fork();
  const bytes = golf.export_transfer(new golf.Group('').with_part(part), 0.1, 15);
  const original = model(bytes);
  const edge = part.edges().to_array()[0];
  const edges = new golf.EdgeList();
  edges.push(edge);
  part.fillet(edges, 0.5);
  edges.free();
  edge.free();
  const delta = golf.transfer_change(before, part, 0.1, 15);
  const file = readTransfer(delta);
  assert.equal(file.kind, 'change');
  const replayed = replayOwned(original, file.change);
  assert.notEqual(original.source.tree.leaves[0].body, replayed.source.tree.leaves[0].body);
  const after = new Set(replayed.bodies[0].faces?.map((face) => idText('Face', face.id)));
  const prior = original.bodies[0].faces?.map((face) => idText('Face', face.id)) ?? [];
  const kept = prior.find((id) => after.has(id));
  const removed = prior.find((id) => !after.has(id));
  assert.ok(kept && removed);
  const { viewer, port } = await transferViewer(false);
  try {
    const display = await viewer.load(bytes);
    const instance = display.instance('/0');
    const selected = instance.faces(kept);
    viewer.select(selected);
    const originalColour = instance.faces(removed).color;
    instance.faces(removed).color = 'red';
    port.calls.length = 0;
    await display.applyChange(delta);
    assert.equal(viewer.selectionGroupOf(selected), 'orange');
    assert.deepEqual(selected.ids, [kept]);
    assert.equal(display.instance('/0').faces(removed).color, originalColour);
    const updates = port.of('applyChanges') as [BodyChanges][];
    assert.ok(updates.some(([change]) => !change.whole && change.removedFaces.includes(removed)));
    assert.ok(updates.every(([change]) => !change.whole));
  } finally {
    viewer.dispose();
    part.free();
    before.free();
  }
});

test('default transfer preload fits the full model but does not refit a moved camera on recovery', async () => {
  const { viewer, loads, crash } = await transferViewer();
  try {
    const model = await viewer.load(golf.export_transfer(assembly(), 0.1, 15));
    const fitted = viewer.camera.fittedState();
    assert.ok(fitted);
    assert.deepEqual(viewer.camera.target.toArray(), fitted.target);
    assert.equal(viewer.camera.height, fitted.height);
    await untilTransfer(() => loads.length === 1);
    await viewer.inspect(asInstance(model.children[0]));
    assert.deepEqual(viewer.camera.target.toArray(), fitted.target);
    assert.equal(viewer.camera.height, fitted.height);

    viewer.camera.target.x += 12;
    const moved = viewer.camera.toJSON();
    crash();
    await viewer.inspect(asInstance(model.children[0]));
    assert.deepEqual(
      viewer.camera.toJSON(),
      moved,
      'kernel recovery must not refit a moved camera',
    );
  } finally {
    viewer.dispose();
  }
});

test('loaded colours, page styles, reset and modelColours option', async () => {
  const part = golf.Part.cuboid(2, 3, 4);
  part.set_name('coloured');
  part.set_colour(Float64Array.of(0, 1, 0));
  const painted = part;
  painted.set_face_colour(part.faces().to_array()[0], Float64Array.of(1, 0, 0));
  const bytes = golf.export_transfer(new golf.Group('root').with_part(painted), 0.1, 15);
  const file = model(bytes);
  const faces = file.bodies[0].faces;
  assert.ok(faces);
  const coloured = faces.find((f) => f.colour);
  assert.ok(coloured);
  const face = idText('Face', coloured.id);
  const { viewer, port } = await transferViewer(false);
  const grey = await transferViewer(false, false);
  try {
    const loaded = await viewer.load(bytes);
    const uncoloured = await grey.viewer.load(bytes);
    const instance = loaded.find('coloured') as import('../../src/api/model.ts').Instance;
    const other = uncoloured.find('coloured') as import('../../src/api/model.ts').Instance;
    const drawn = (renderer: typeof port) => {
      const rows = renderer.of('setStyles').at(-1)?.[2] as Array<{
        face: { color: string };
        faces: Array<{ id: string; style: { color: string } }>;
      }>;
      assert.ok(rows?.length);
      return rows[0];
    };
    await new Promise<void>(queueMicrotask);
    const base = instanceColours(file, instances(file)).get('coloured');
    assert.ok(base);
    assert.equal(drawn(port).face.color, base.base);
    assert.equal(drawn(port).faces.find((f) => f.id === face)?.style.color, '#ff0000');
    assert.equal(drawn(grey.port).face.color, '');
    assert.equal(
      drawn(grey.port).faces.find((f) => f.id === face),
      undefined,
    );
    instance.style({ color: '#0000ff' });
    await new Promise<void>(queueMicrotask);
    assert.equal(drawn(port).faces.find((f) => f.id === face)?.style.color, '#0000ff');
    instance.style(null);
    await new Promise<void>(queueMicrotask);
    assert.equal(drawn(port).face.color, base.base);
    assert.equal(drawn(port).faces.find((f) => f.id === face)?.style.color, '#ff0000');
    other.faces(face).style({ color: '#0000ff' });
    await new Promise<void>(queueMicrotask);
    assert.equal(drawn(grey.port).faces.find((f) => f.id === face)?.style.color, '#0000ff');
    other.faces(face).style(null);
    await new Promise<void>(queueMicrotask);
    assert.equal(
      drawn(grey.port).faces.find((f) => f.id === face),
      undefined,
    );
    grey.viewer.set({ modelColours: true });
    await new Promise<void>(queueMicrotask);
    assert.equal(drawn(grey.port).faces.find((f) => f.id === face)?.style.color, '#ff0000');

    // A face recoloured by a change keeps its new file colour after a page style is removed.
    const previous = painted.fork();
    const changed = painted;
    changed.set_face_colour(painted.faces().to_array()[1], Float64Array.of(0, 0, 1));
    const change = golf.transfer_change(previous, changed, 0.1, 15);
    await loaded.applyChange(change);
    const updated = readTransfer(change);
    assert.equal(updated.kind, 'change');
    if (updated.kind === 'change') {
      const blue = updated.change.bodies[0].faceColours.find(([, c]) => c?.rgb[2] === 1);
      assert.ok(blue);
      await new Promise<void>(queueMicrotask);
      assert.equal(
        drawn(port).faces.find((f) => f.id === idText('Face', blue[0]))?.style.color,
        '#0000ff',
      );
    }
    for (const target of [changed.faces().to_array()[1], changed.faces().to_array()[0]]) {
      const saved = changed.fork();
      changed.set_face_colour(target, undefined);
      await loaded.applyChange(golf.transfer_change(saved, changed, 0.1, 15));
      await new Promise<void>(queueMicrotask);
      assert.equal(
        drawn(port).faces.find((f) => f.id === target.debug_record_key().text()),
        undefined,
      );
      assert.equal(drawn(port).face.color, '#00ff00');
    }
    const saved = changed.fork();
    changed.set_colour(undefined);
    await loaded.applyChange(golf.transfer_change(saved, changed, 0.1, 15));
    await new Promise<void>(queueMicrotask);
    assert.equal(drawn(port).face.color, '');
  } finally {
    viewer.dispose();
    grey.viewer.dispose();
  }
});

test('default preload and body changes survive worker recovery with occurrence metadata', async () => {
  const { viewer, loads, crash } = await transferViewer();
  try {
    const before = golf.Part.cuboid(10, 8, 6);
    before.set_name('lead');
    const after = before;
    const saved = new golf.Group('').with_part(before).fork_part(0);
    after.set_face_colour(before.faces().to_array()[0], Float64Array.of(1, 0, 0));
    const source = new golf.Group('root').with_group(new golf.Group('same').with_part(saved));
    const model = await viewer.load(golf.export_transfer(source, 0.1, 15));
    const lead = model.children[0] as import('../../src/api/model.ts').Instance;
    await untilTransfer(() => loads.length === 1);
    await viewer.inspect(lead);
    await model.applyChange(golf.transfer_change(saved, after, 0.1, 15));
    await viewer.inspect(lead);
    assert.deepEqual(loads, [0, 1]);
    const metadata = [lead.groups, lead.groupRefs, lead.body];
    lead.hidden = true;
    crash();
    assert.deepEqual([lead.groups, lead.groupRefs, lead.body], metadata);
    assert.equal(lead.hidden, true);
    await viewer.inspect(lead);
    assert.deepEqual(loads, [0, 1, 1]);
    assert.deepEqual([lead.groups, lead.groupRefs, lead.body], metadata);
    assert.equal(lead.hidden, true);
    await model.remove();
    assert.deepEqual(viewer.models, []);
  } finally {
    viewer.dispose();
  }
});

test('a model the kernel never read is removed without the kernel', async () => {
  const lazy = await transferViewer(false);
  try {
    const kept = await lazy.viewer.load(golf.export_transfer(assembly(), 0.1, 15));
    const other = await lazy.viewer.load(golf.export_transfer(assembly(), 0.1, 15));
    await other.remove();
    assert.deepEqual(lazy.loads, []);
    assert.deepEqual(
      lazy.viewer.models.map((m) => m.name),
      [kept.name],
    );
  } finally {
    lazy.viewer.dispose();
  }
});

test('a hidden model draws no box, and a hidden node keeps its own', async () => {
  const lazy = await transferViewer(false);
  try {
    const kept = await lazy.viewer.load(golf.export_transfer(assembly(), 0.1, 15));
    const other = await lazy.viewer.load(golf.export_transfer(assembly(), 0.1, 15));
    other.hidden = true;
    assert.equal(other.hidden, true);
    assert.equal(other.bounds(), null);
    assert.notEqual(kept.bounds(), null);
    // A node keeps its box while hidden, for pages that frame a part before they show it.
    assert.notEqual(
      (other.children[0] as import('../../src/api/model.ts').Instance).bounds(),
      null,
    );
    other.hidden = false;
    assert.notEqual(other.bounds(), null);
  } finally {
    lazy.viewer.dispose();
  }
});

test('preload opt-out waits for inspection and a failed background read can be retried', async () => {
  const lazy = await transferViewer(false);
  try {
    const model = await lazy.viewer.load(golf.export_transfer(assembly(), 0.1, 15));
    await new Promise((resolve) => setTimeout(resolve, 0));
    assert.deepEqual(lazy.loads, []);
    await lazy.viewer.inspect(asInstance(model.children[0]));
    assert.deepEqual(lazy.loads, [0]);
  } finally {
    lazy.viewer.dispose();
  }
  const retry = await transferViewer();
  try {
    const warnings: string[] = [];
    retry.viewer.on('warning', (event) => warnings.push(event.message));
    retry.refuse();
    const model = await retry.viewer.load(golf.export_transfer(assembly(), 0.1, 15));
    await untilTransfer(() => warnings.some((message) => message.includes('read refused')));
    await retry.viewer.inspect(asInstance(model.children[0]));
    assert.deepEqual(retry.loads, [0, 0]);
  } finally {
    retry.viewer.dispose();
  }
});

test('a shared transfer can recover after the viewer that loaded it is disposed', async () => {
  const { viewer, session, loads, crash } = await transferViewer();
  const { createViewer } = await import('../../src/api/viewer.ts');
  const { FakeRenderer } = await import('../../src/api/fake-renderer.ts');
  const otherPort = new FakeRenderer();
  const other = createViewer(
    {} as HTMLElement,
    { kernel: 'worker' },
    { session, port: () => otherPort },
  );
  try {
    const coloured = golf.Part.cuboid(1, 2, 3);
    coloured.set_colour(Float64Array.of(0, 1, 0));
    const source = new golf.Group('root').with_group(new golf.Group('same').with_part(coloured));
    const model = await viewer.load(golf.export_transfer(source, 0.1, 15));
    await viewer.inspect(asInstance(model.children[0]));
    const shared = other.add(model);
    await new Promise<void>(queueMicrotask);
    const rows = otherPort.of('setStyles').at(-1)?.[2] as Array<{ face: { color: string } }>;
    assert.equal(rows[0].face.color, '#00ff00');
    const before = (shared.children[0] as import('../../src/api/model.ts').Instance).groupRefs;
    viewer.dispose();
    crash();
    await other.inspect(asInstance(shared.children[0]));
    assert.deepEqual(loads, [0, 0]);
    assert.deepEqual(
      (shared.children[0] as import('../../src/api/model.ts').Instance).groupRefs,
      before,
    );
  } finally {
    other.dispose();
    viewer.dispose();
  }
});

test('a kernel tree edit supersedes the saved transfer and its group references', async () => {
  const { viewer, crash } = await transferViewer();
  try {
    const before = golf.Part.cuboid(1, 2, 3);
    before.set_name('lead');
    const source = new golf.Group('root').with_group(new golf.Group('same').with_part(before));
    const model = await viewer.load(golf.export_transfer(source, 0.1, 15));
    const parts = new golf.PartList();
    parts.push(golf.Part.cuboid(2, 3, 4));
    await viewer.show(golf.export_step(parts), 'changed', { model: model.name });
    await untilTransfer(() => model.children.some((node) => node.name === 'changed'));
    assert.deepEqual(
      model.children.map((node) => (node as import('../../src/api/model.ts').Instance).groupRefs),
      [[], []],
    );
    const after = before;
    const saved = new golf.Group('').with_part(before).fork_part(0);
    after.move_by(golf.Location.translation(1, 0, 0));
    await assert.rejects(
      model.applyChange(golf.transfer_change(saved, after, 0.1, 15)),
      /not loaded from a transfer file/,
    );
    crash();
    assert.deepEqual(viewer.models, []);
  } finally {
    viewer.dispose();
  }
});

test('a viewer renames repeated named and anonymous script members', async () => {
  for (const [old, count, names] of [
    ['old', 1, ['new']],
    ['old', 2, ['new', 'new_2']],
    [undefined, 1, ['new']],
    [undefined, 2, ['new', 'new_2']],
  ] as const) {
    const block = golf.Part.cuboid(1, 2, 3);
    if (old) block.set_name(old);
    const before = block.fork();
    let group = new golf.Group('assembly');
    for (let i = 0; i < count; ++i) group = group.with_part(block);
    const { viewer } = await transferViewer(false);
    try {
      const loaded = await viewer.load(golf.export_transfer(group, 0.1, 15));
      block.set_name('new');
      const change = golf.transfer_change(before, block, 0.1, 15);
      await loaded.applyChange(change);
      assert.deepEqual(
        loaded.children.map((child) => child.name),
        names,
      );
      assert.ok(loaded.children.every((child) => 'faceIds' in child && child.faceIds.length === 6));
    } finally {
      viewer.dispose();
    }
  }
});

test('rejecting a change with a missing part version or colour face leaves both models queryable', async () => {
  const { viewer } = await transferViewer(false);
  try {
    const bytes = golf.export_transfer(assembly(), 0.1, 15);
    const first = await viewer.load(bytes);
    const other = await viewer.load(bytes);
    const expected = await Promise.all([first.instance('/0').info(), other.instance('/0').info()]);
    const source = model(bytes).source.parts[0].ownership.part.split('.');
    const hex = (field: string, add: number) =>
      (BigInt(`0x${field}`) + BigInt(add)).toString(16).padStart(16, '0');
    const successor = [source[0], source[1], hex(source[2], 1)];
    const absent = [source[0], hex(source[1], 99), source[2]];
    for (const [from, face, refused] of [
      [source, 99, /colour refers to a missing face/],
      [absent, 1, /this model does not have; load the full model/],
    ] as const) {
      const change = fileBytes([
        'change',
        [
          [
            [
              [[], [], [], [], [], [], []],
              [[], [], [], [], [], null, null, [successor, [], [], null], [], [], [], null],
              [[[face, 1], null]],
              null,
              [from, successor, null, []],
            ],
          ],
          null,
        ],
      ]);
      await assert.rejects(first.applyChange(change), refused);
      assert.deepEqual(
        await Promise.all([first.instance('/0').info(), other.instance('/0').info()]),
        expected,
      );
    }
  } finally {
    viewer.dispose();
  }
});

test('getter forks still find and replace their definition after a transfer recolour', async () => {
  const { viewer } = await transferViewer(false, true, 'page');
  try {
    const plate = golf.Part.cuboid(1, 2, 3);
    plate.set_name('plate');
    const before = plate.fork();
    const loaded = await viewer.load(
      golf.export_transfer(new golf.Group('').with_part(plate), 0.1, 15),
    );
    const instance = loaded.instance('/0');
    await instance.info();
    const held = instance.part;
    assert.ok('fork' in held);
    assert.deepEqual(
      loaded.instancesOf(held).map((i) => i.path),
      ['/0'],
    );
    plate.set_colour(Float64Array.of(1, 0, 0));
    await loaded.applyChange(golf.transfer_change(before, plate, 0.1, 15));
    await instance.info();
    assert.deepEqual(
      loaded.instancesOf(held).map((i) => i.path),
      ['/0'],
    );
    await loaded.replace(held, golf.Part.cylinder(1, 2));
    assert.equal(instance.faceIds.length, 3);
  } finally {
    viewer.dispose();
  }
});

test('loaded display references follow a rename, including repeated names', async () => {
  const block = golf.Part.cuboid(1, 2, 3);
  block.set_name('plate');
  const before = block.fork();
  const [kind, record] = decodeFile(
    golf.export_transfer(new golf.Group('').with_part(block).with_part(block), 0.1, 15),
  );
  record[2] = [
    [['plate_2', false, true, ['Face(1v1)']]],
    null,
    [],
    false,
    false,
    ['plate', 'plate_2'],
    null,
  ];
  const { viewer } = await transferViewer(false);
  try {
    const loaded = await viewer.load(fileBytes([kind, record]));
    block.set_name('cover');
    await loaded.applyChange(golf.transfer_change(before, block, 0.1, 15));
    assert.equal(loaded.display?.parts[0].name, 'cover_2');
    assert.equal(loaded.display?.parts[0].hidden, true);
    assert.deepEqual(loaded.display?.parts[0].highlight, ['Face(1v1)']);
    assert.deepEqual(loaded.display?.frame, ['cover', 'cover_2']);
  } finally {
    viewer.dispose();
  }
});

test('a colour change keeps an unmeshed face in the file and the mesh open', async () => {
  const plate = golf.Part.cuboid(1, 2, 3);
  plate.set_name('plate');
  const [kind, record] = decodeFile(
    golf.export_transfer(new golf.Group('').with_part(plate), 0.1, 15),
  );
  const faces = (record[0] as unknown[][])[0][4] as unknown[][];
  // The second face has no mesh, as a face that does not mesh has none.
  faces[1][8] = null;
  const [meshed, unmeshed] = faces.slice(0, 2).map((face) => idText('Face', asId(face[0])));
  const { viewer, session } = await transferViewer(false);
  try {
    const loaded = await viewer.load(fileBytes([kind, record]));
    const state = () => session.wholeChange(loaded.name, 'plate');
    assert.equal(state()?.closed, true);
    const openings = state()?.openings;
    assert.equal(openings?.length, 12);
    assert.equal(loaded.instance('/0').faceIds.length, 5);
    assert.ok(!loaded.instance('/0').faceIds.includes(unmeshed));
    for (const id of [meshed, unmeshed]) {
      const before = plate.fork();
      const face = plate
        .faces()
        .to_array()
        .find((f) => f.debug_record_key().text() === id);
      assert.ok(face, `the part has ${id}`);
      plate.set_face_colour(face, Float64Array.of(1, 0, 0));
      await loaded.applyChange(golf.transfer_change(before, plate, 0.1, 15));
      assert.equal(state()?.closed, true);
      assert.deepEqual(state()?.openings, openings);
      assert.ok(!loaded.instance('/0').faceIds.includes(unmeshed));
    }
  } finally {
    viewer.dispose();
  }
});

test('two uses of one committed body share one local mesh', () => {
  const box = golf.Part.cuboid(2, 4, 6);
  const group = new golf.Group('').with_part(box).with_part(box);
  const events = modelEvents('shared', model(golf.export_transfer(group, 0.1, 15)));
  assert.equal(events.bodies.length, 1);
  assert.equal(events.nodes.length, 2);
  assert.equal(events.nodes[0].part, events.nodes[1].part);
  assert.notEqual(events.instances[0].leaf, events.instances[1].leaf);
});

test('splitting a leaf preserves another leaf’s selection and visibility', async () => {
  const beam = golf.Part.cuboid(4, 4, 4);
  beam.set_name('beam');
  const other = golf.Part.cuboid(1, 2, 3);
  other.set_name('other');
  const group = new golf.Group('').with_part(beam).with_part(other);
  const before = group.fork_part(0);
  const { viewer } = await transferViewer(false);
  try {
    const model = await viewer.load(golf.export_transfer(group, 0.1, 15));
    const [old, kept] = model.children;
    kept.hidden = true;
    viewer.select([old, kept]);
    beam.cut(golf.Part.cuboid(1, 8, 8));
    await model.applyChange(golf.transfer_change(before, beam, 0.1, 15));
    assert.equal(model.children.length, 3);
    assert.deepEqual(
      model.children.filter((node) => node.hidden).map((node) => node.name),
      ['other'],
    );
    assert.deepEqual(
      viewer.selection.map((item) => 'name' in item && item.name),
      ['other'],
    );
  } finally {
    viewer.dispose();
  }
});

test('two cuts allocate the same real leaves in combined and sequential replay', () => {
  const beam = golf.Part.cuboid(8, 2, 2);
  const group = new golf.Group('').with_part(beam);
  const before = group.fork_part(0);
  const source = model(golf.export_transfer(group, 0.1, 15)).source;
  const tree = source.tree;
  const first = '[1,1]';
  const start = project(
    {
      parts: source.parts,
      tree: {
        ...tree,
        leaves: tree.leaves.map((leaf) => ({ ...leaf, key: first })),
        nodes: tree.nodes.map((node) => ({
          ...node,
          children: node.children.map((c) => ('leaf' in c ? { leaf: first } : c)),
        })),
      },
    },
    null,
    [],
  );
  const apply = (input: TransferModel, bytes: Uint8Array) => {
    const file = readTransfer(bytes);
    assert.equal(file.kind, 'change');
    return replayOwned(input, file.change);
  };
  beam.cut(golf.Part.cuboid(1, 6, 6));
  const once = apply(start, golf.transfer_change(before, beam, 0.1, 15));
  const middle = beam.fork();
  beam.cut(golf.Part.cuboid(0.5, 6, 6, golf.Location.translation(-2, 0, 0)));
  const staged = apply(once, golf.transfer_change(middle, beam, 0.1, 15));
  const combined = apply(start, golf.transfer_change(before, beam, 0.1, 15));
  assert.deepEqual(combined.source.tree, staged.source.tree);
  assert.equal(combined.source.tree.retired.size, 2);
});

test('a native placement keeps an empty scripted group unchanged', () => {
  const group = new golf.Group('empty');
  const bytes = golf.export_transfer(group, 0.1, 15);
  const scripted = model(bytes);
  assert.deepEqual(scripted.source.scriptUses, []);
  assert.equal(scripted.source.layout, undefined);
  const original = structuredClone(scripted.source);
  const [, empty] = decodeFile(bytes);
  const [, filled] = decodeFile(
    golf.export_transfer(group.with_part(golf.Part.cuboid(2, 2, 2)), 0.1, 15),
  );
  const [beforeRoot] = (empty[3] as [unknown, unknown[][]])[1];
  const [, , [scriptedLeaf]] = filled[3] as [unknown, unknown, unknown[][]];
  const leafId = [1, 1];
  const leaf = [leafId, ...scriptedLeaf.slice(1)];
  const afterRoot = [...beforeRoot.slice(0, 4), [{ leaf: leafId }], beforeRoot[5]];
  const delta = readTransfer(
    fileBytes([
      'change',
      [
        [],
        null,
        [
          beforeRoot[5],
          [],
          [leaf[1]],
          filled[0],
          [[null, leaf]],
          [[beforeRoot, afterRoot]],
          [[[leafId], []]],
        ],
      ],
    ]),
  );
  assert.equal(delta.kind, 'change');
  const native = model(fileBytes(['model', empty.slice(0, 4)]));
  assert.equal(instances(replayOwned(native, delta.change)).length, 1);
  assert.throws(() => replayOwned(scripted, delta.change), /missing assembly definitions/);
  assert.deepEqual(scripted.source, original);
  assert.equal(instances(scripted).length, 0);
});

test('a change from a version the model lacks, or that moves a placed product, needs the full model', () => {
  const fixture = (name: string) =>
    new Uint8Array(readFileSync(new URL(`../data/occurrences/${name}.golf`, import.meta.url)));
  const refresh = readTransfer(fixture('refresh'));
  assert.equal(refresh.kind, 'change');
  const { change } = refresh as Extract<typeof refresh, { kind: 'change' }>;
  // The beam's tree places its one body; the change adds a second to its automatic product.
  const beam = model(fixture('beam'));
  assert.throws(() => replayOwned(beam, change), { code: 'RefreshRequired' });
  assert.throws(() => replayOwned(model(golf.export_transfer(assembly(), 0.1, 15)), change), {
    code: 'WrongBase',
  });
});

test('a change that turns a placed body into a sheet empties its placement, as a full export does', () => {
  const fixture = (name: string) =>
    new Uint8Array(readFileSync(new URL(`../data/occurrences/${name}.golf`, import.meta.url)));
  const start = readTransfer(fixture('chosen-body'));
  assert.equal(start.kind, 'model');
  const edit = readTransfer(fixture('chosen-body-into-sheet'));
  assert.equal(edit.kind, 'change');
  assert.equal(instances(start.model).length, 1);
  // The body leads to no body; the sheet it became is of another kind and is not placed.
  const replayed = replayOwned(start.model, edit.change);
  assert.equal(instances(replayed).length, 0);
  assert.deepEqual(
    replayed.source.scriptUses?.map((use) => use.owners),
    [[]],
  );
});

test('standalone occurrence replay validates retirements before changing the viewer', async () => {
  const fixture = (name: string) =>
    new Uint8Array(readFileSync(new URL(`../data/occurrences/${name}.golf`, import.meta.url)));
  const { viewer } = await transferViewer(false);
  try {
    const model = await viewer.load(fixture('two'));
    for (const name of ['mixed-0', 'mixed-2', 'reuse', 'missing-retirement', 'adjacent']) {
      await assert.rejects(model.applyChange(fixture(name)));
      assert.equal(model.children.length, 2);
    }
    const replay = (source: TransferModel, name: string) => {
      const file = readTransfer(fixture(name));
      assert.equal(file.kind, 'change');
      return replayOwned(source, file.change);
    };
    const unchanged = readTransfer(fixture('two'));
    assert.equal(unchanged.kind, 'model');
    assert.deepEqual(
      replay(unchanged.model, 'place-remove').source,
      replay(replay(unchanged.model, 'place'), 'remove').source,
    );
    const four = replay(unchanged.model, 'four');
    assert.throws(() => replay(four, 'three'));
    assert.throws(() => replay(unchanged.model, 'four-three'));
    assert.throws(() => replay(replay(four, 'four-remove'), 'place'));
    assert.throws(() => replay(unchanged.model, 'four-remove-three'));
    assert.deepEqual(
      replay(unchanged.model, 'place-twice').source,
      replay(replay(unchanged.model, 'place'), 'place-four').source,
    );
    for (const name of ['last-generation', 'last-slot']) {
      const limit = readTransfer(fixture(name));
      assert.equal(limit.kind, 'model');
      const before = structuredClone(limit.model.source.tree);
      assert.throws(() => replay(limit.model, 'two-cuts'));
      assert.deepEqual(limit.model.source.tree, before);
      assert.equal(instances(limit.model).length, 1);
    }
    const start = readTransfer(fixture('start'));
    assert.equal(start.kind, 'model');
    for (const invalid of ['zero', 'even']) assert.throws(() => replay(start.model, invalid));
    const target = readTransfer(fixture('split-place-target'));
    assert.equal(target.kind, 'model');
    assert.deepEqual(replay(start.model, 'split-place').source.tree, target.model.source.tree);
    const mid = replay(start.model, 'retarget');
    const beam = readTransfer(fixture('beam'));
    assert.equal(beam.kind, 'model');
    assert.throws(() => replay(beam.model, 'bad-terminal'), /missing terminal body/);
    assert.equal(replay(beam.model, 'two-cuts').source.tree.leaves.length, 3);
    assert.deepEqual(
      replay(mid, 'cut').source.tree.retired,
      new Map([
        ['[1,1]', ['[1,3]', '[3,1]']],
        ['[1,3]', ['[1,5]', '[4,1]']],
        ['[2,1]', ['[2,3]', '[5,1]']],
      ]),
    );
    const split = await viewer.load(fixture('two'));
    await split.applyChange(fixture('place-and-split'));
    assert.equal(split.children.length, 4);
    await asInstance(model.children[0]).info();
    await model.applyChange(fixture('delete'));
    assert.equal(model.children.length, 1);
  } finally {
    viewer.dispose();
  }
});

test('a render request by occurrence draws every body of the placement it names, and no other', async () => {
  const { applyRender } = await import('../../src/api/render-request.ts');
  const bytes = new Uint8Array(
    readFileSync(new URL('../data/occurrences/two-bodies-twice.golf', import.meta.url)),
  );
  const { viewer } = await transferViewer(false);
  try {
    const model = await viewer.load(bytes);
    const instances = model.children.map(asInstance);
    // Two cubes in each whole use, one in the third: an instance for each.
    assert.equal(instances.length, 5);
    const placements: Array<{ root: string; path: readonly string[] }> = [];
    for (const { occurrenceRef } of instances) {
      assert.ok(occurrenceRef);
      if (!placements.some((p) => JSON.stringify(p) === JSON.stringify(occurrenceRef)))
        placements.push(occurrenceRef);
    }
    assert.equal(placements.length, 3);
    const [first, second, far] = placements;
    const occurrences = { pair: first, pair_2: second, far };
    // By its own names, `pair_2` is the second cube of the first use.
    const byName = applyRender(viewer, model, { parts: ['pair_2'] });
    assert.equal(byName.visible.length, 1);
    assert.deepEqual(byName.visible[0].occurrenceRef, first);
    byName.clear();
    const scene = applyRender(viewer, model, { parts: ['pair_2', 'far'], occurrences });
    assert.deepEqual(
      scene.owners.map((owner) => [owner.part, owner.occurrence]),
      [
        ['pair_2', second],
        ['pair_2', second],
        ['far', far],
      ],
    );
    const hidden = scene.visible.length;
    scene.clear();
    assert.equal(hidden, 3);
    // Faint and highlights follow the placement too.
    const faint = applyRender(viewer, model, {
      faint: ['pair'],
      hidden: ['far'],
      occurrences,
    });
    assert.deepEqual(
      faint.owners.map((owner) => owner.part),
      ['pair', 'pair', 'pair_2', 'pair_2'],
    );
    for (const instance of instances) {
      const opacity = (instance.style() as { opacity?: number }).opacity;
      const isFirst = JSON.stringify(instance.occurrenceRef) === JSON.stringify(first);
      assert.equal(opacity !== undefined && opacity < 1, isFirst, instance.name);
    }
    faint.clear();
    // An occurrence the model does not have draws nothing.
    const none = applyRender(viewer, model, {
      occurrences: { pair: { root: first.root, path: ['missing'] } },
    });
    assert.equal(none.visible.length, 0);
    none.clear();
    assert.throws(
      () => applyRender(viewer, model, { occurrences: { pair: { root: 1 } } as never }),
      /occurrences/,
    );
  } finally {
    viewer.dispose();
  }
});

test('two uses of one part show the cube each chose, after one choice changes and one empties', async () => {
  const fixture = (name: string) =>
    new Uint8Array(readFileSync(new URL(`../data/occurrences/${name}.golf`, import.meta.url)));
  const { viewer } = await transferViewer(false);
  try {
    const model = await viewer.load(fixture('subsets'));
    const twin = await viewer.load(fixture('subsets'));
    const near = asInstance(model.children[0]).occurrenceRef;
    const far = asInstance(model.children[1]).occurrenceRef;
    assert.ok(near && far);
    assert.notDeepEqual(near, far);
    assert.deepEqual(asInstance(twin.children[0]).occurrenceRef, near);
    assert.equal(model.resolveOccurrence(near)[0]?.name, 'near');
    assert.equal(twin.resolveOccurrence(near)[0]?.name, 'near');
    const { report } = await viewer.inspect(
      asInstance(model.children[0]),
      asInstance(model.children[1]),
    );
    const farWitnesses = report.pairs
      .flatMap((pair) => pair.measurements)
      .flatMap((measurement) => measurement.witnesses)
      .filter((w) => w.occurrence === 1);
    assert.ok(farWitnesses.length > 0);
    for (const witness of farWitnesses) {
      assert.deepEqual(witness.occurrenceRef, far);
      assert.ok(Math.abs(witness.point[1] - witness.local[1] - 8) < 1e-8);
    }
    const local = golf.import_assembly(fixture('subsets'));
    let placements: ReturnType<typeof local.iter_placed_parts> = [];
    try {
      placements = local.iter_placed_parts();
      assert.deepEqual(
        placements.map((placement) => placement.occurrence_ref()),
        [near, far],
      );
      assert.equal(placements[0].definition_index(), placements[1].definition_index());
      assert.ok(golf.same_occurrence(placements[1].occurrence_ref(), far));
    } finally {
      for (const placement of placements) placement.free();
      local.free();
    }
    /** Each use's name, with the middle of what it draws, rounded to the millimetre. */
    const shown = () => {
      const rows: [string, number[] | undefined][] = [];
      model.traverse((node) => {
        if ('faceIds' in node && node.faceIds.length > 0)
          rows.push([node.name, node.centre()?.map((c) => Math.round(c))]);
      });
      return rows;
    };
    assert.deepEqual(shown(), [
      ['near', [0, 0, 0]],
      ['far', [5, 8, 0]],
    ]);
    await model.applyChange(fixture('subsets-replaced'));
    assert.deepEqual(shown(), [
      ['near', [0, 0, 0]],
      ['far', [0, 8, 0]],
    ]);
    await model.applyChange(fixture('subsets-emptied'));
    assert.deepEqual(shown(), [['far', [0, 8, 0]]]);
    assert.equal(model.resolveOccurrence(near).length, 0);
    assert.equal(model.resolveOccurrence(far)[0]?.name, 'far');
    assert.equal(twin.resolveOccurrence(near)[0]?.name, 'near');
  } finally {
    viewer.dispose();
  }
});

const authoredFixture = (name: string) =>
  new Uint8Array(
    readFileSync(new URL(`../data/occurrences/authored-${name}.golf`, import.meta.url)),
  );

test('authored reorder and deletion follow occurrences for selection, style and tree state', async () => {
  const { viewer } = await transferViewer(false);
  try {
    const display = await viewer.load(authoredFixture('moved'));
    const left = display.instance('/0');
    const right = display.instance('/1');
    const a = left.occurrenceRef;
    const b = right.occurrenceRef;
    assert.ok(a && b);
    const face = left.faceIds[0];
    viewer.select(left.faces(face));
    left.color = 'red';
    right.color = 'blue';
    viewer.tree.select({ model: display.name, path: left.path });

    await display.applyChange(authoredFixture('reorder'));
    const [movedLeft] = display.resolveOccurrence(a);
    const [movedRight] = display.resolveOccurrence(b);
    assert.equal(movedLeft.path, '/1');
    assert.equal(movedRight.path, '/0');
    assert.equal(movedLeft.color, '#ff0000');
    assert.equal(movedRight.color, '#0000ff');
    assert.equal(viewer.selectionGroupOf(movedLeft.faces(face)), 'orange');
    assert.equal(viewer.selectionGroupOf(movedRight.faces(face)), undefined);
    assert.equal(viewer.tree.state.selected?.path, movedLeft.path);

    viewer.select(movedRight.faces(face), { add: true });
    await display.applyChange(authoredFixture('remove-left'));
    assert.equal(display.resolveOccurrence(a).length, 0);
    const [remaining] = display.resolveOccurrence(b);
    assert.equal(remaining.color, '#0000ff');
    assert.equal(viewer.selectionGroupOf(remaining.faces(face)), 'orange');
    assert.equal(viewer.selection.length, 1);
    assert.equal(viewer.tree.state.selected, null);
  } finally {
    viewer.dispose();
  }
});

test('an empty replay does not block inspection on another model', async () => {
  const { viewer, loads } = await transferViewer(false);
  try {
    const emptied = await viewer.load(authoredFixture('moved'));
    const other = await viewer.load(authoredFixture('moved'));
    await emptied.instance('/0').info();
    await emptied.applyChange(authoredFixture('empty'));
    assert.deepEqual(emptied.children, []);
    const { report } = await viewer.inspect(other.instance('/0'));
    assert.ok(report.items.length > 0);
    assert.ok(loads.includes(1));
  } finally {
    viewer.dispose();
  }
});

test('Golf JS distinguishes missing occurrences, incomplete paths and foreign roots', () => {
  const initial = authoredFixture('moved');
  const reordered = golf.apply_transfer_change(initial, authoredFixture('reorder'));
  const remaining = golf.apply_transfer_change(reordered, authoredFixture('remove-left'));
  const [left, right] = instances(model(initial));
  assert.ok(left.occurrenceRef && right.occurrenceRef);
  const selected = golf.import_assembly(remaining);
  const foreign = golf.import_assembly(golf.export_transfer(assembly(), 0.1, 15));
  const exact = (kind: string, detail: string) => ({
    kind,
    operation: 'resolve_occurrence',
    message: `resolve_occurrence: ${detail}`,
  });
  try {
    const leftRef = left.occurrenceRef;
    assert.throws(
      () => selected.resolve_occurrence(leftRef),
      exact('NotFound', 'missing occurrence placement'),
    );
    const rightRef = right.occurrenceRef;
    assert.throws(
      () =>
        selected.resolve_occurrence({ ...rightRef, path: [...rightRef.path, rightRef.path[0]] }),
      exact('NotFound', 'occurrence path continues past a part'),
    );
    assert.throws(
      () => foreign.resolve_occurrence(rightRef),
      exact('WrongPart', 'occurrence belongs to a different assembly root'),
    );
  } finally {
    selected.free();
    foreign.free();
  }
});

test('a transfer hit selects its occurrence, and a replay makes the live selection stale', async () => {
  const fixture = (name: string) =>
    new Uint8Array(readFileSync(new URL(`../data/occurrences/${name}.golf`, import.meta.url)));
  const { viewer, loads } = await transferViewer(false);
  try {
    const model = await viewer.load(fixture('authored-model'));
    await model.applyChange(fixture('authored-change'));
    const [hit] = viewer.pickRay([12, 0, 10], [0, 0, -1]);
    assert.ok(hit?.occurrenceRef);
    assert.equal(loads.length, 0);
    const [, expected] = instances(modelOfFixture('authored-moved'));
    assert.deepEqual(hit.occurrenceRef, expected.occurrenceRef);
    const selected = viewer.selectionFromHit(hit);
    const byId = selected.instance.faces(selected.ids);
    assert.equal(selected.instance.name, 'right');
    assert.deepEqual(selected.occurrenceRef, hit.occurrenceRef);
    assert.ok((await viewer.inspect(selected)).report.items.length > 0);
    const point = hit.point.toArray();
    const replayed = await viewer.load(authoredFixture('moved'));
    const replayHit = viewer
      .pickRay([12, 0, 10], [0, 0, -1])
      .find((h) => h.model === replayed.name);
    assert.ok(replayHit);
    const replaySelection = viewer.selectionFromHit(replayHit);
    await replayed.applyChange(authoredFixture('reorder'));
    assert.throws(() => replaySelection.ids, { code: 'NotFound' });
    assert.deepEqual(byId.ids, selected.ids);
    await model.remove();
    const fresh = await viewer.load(fixture('authored-model'));
    assert.ok(fresh.resolveOccurrence(hit.occurrenceRef).length > 0);
    assert.throws(() => viewer.selectionFromHit(hit), { code: 'NotFound' });
    assert.throws(() => selected.ids, { code: 'NotFound' });
    assert.deepEqual(hit.point.toArray(), point);
  } finally {
    viewer.dispose();
  }

  function modelOfFixture(name: string): TransferModel {
    return model(fixture(name));
  }
});

test('a body whose bounding shell is open, a wire or a point is refused', () => {
  const fixture = (name: string) =>
    new Uint8Array(readFileSync(new URL(`../data/occurrences/${name}.golf`, import.meta.url)));
  /** The part with each sheet and wireframe of its ownership table made a body. */
  const asBodies = (part: unknown[]) => {
    const [version, bodies, others, product] = part[7] as [
      unknown,
      unknown[],
      unknown[][],
      unknown,
    ];
    const made = others.map(([, id, first, placement, colour, shell]) => [
      id,
      first,
      placement,
      colour,
      shell,
      [],
    ]);
    return [...part.slice(0, 7), [version, [...bodies, ...made], [], product], ...part.slice(8)];
  };
  const refused = /a body whose bounding shell is open, a wire or a point/;
  const sheetAndPoint = fixture('sheet-and-point');
  const wire = golf.export_transfer(
    new golf.Group('').with_part(wireAndPoint(0, [1, 0, 0])),
    0.1,
    15,
  );
  for (const bytes of [sheetAndPoint, wire]) {
    assert.equal(readTransfer(bytes).kind, 'model');
    const [kind, record] = decodeFile(bytes);
    const parts = record[0] as unknown[][];
    assert.throws(
      () => readTransfer(fileBytes([kind, [parts.map(asBodies), ...record.slice(1)]])),
      refused,
    );
  }
  // A part-only change adds its part's records with the part's whole ownership table.
  const part = wireAndPoint(0, [1, 0, 0]);
  const before = part.fork();
  part.set_name('renamed');
  const renamed = golf.transfer_change(before, part, 0.1, 15);
  assert.equal(readTransfer(renamed).kind, 'change');
  const [kind, change] = decodeFile(renamed);
  const partChanges = change[0] as unknown[][];
  assert.equal(partChanges.length, 1);
  const [partChange] = partChanges;
  const open = [[partChange[0], asBodies(partChange[1] as unknown[]), ...partChange.slice(2)]];
  assert.throws(() => readTransfer(fileBytes([kind, [open, ...change.slice(1)]])), refused);
  // An assembly change adds the parts its leaves use.
  const placed = fixture('place');
  assert.equal(readTransfer(placed).kind, 'change');
  const [, occurrenceChange] = decodeFile(placed);
  const occurrences = occurrenceChange[2] as unknown[];
  const withAdded = (added: unknown[]) => [
    ...occurrences.slice(0, 3),
    added,
    ...occurrences.slice(4),
  ];
  const [sheet] = decodeFile(sheetAndPoint)[1][0] as unknown[][];
  assert.equal(readTransfer(fileBytes(['change', [[], null, withAdded([sheet])]])).kind, 'change');
  assert.throws(
    () => readTransfer(fileBytes(['change', [[], null, withAdded([asBodies(sheet)])]])),
    refused,
  );
  // A closed solid whose bounding shell's closed flag alone is false, in each of the three places.
  const unclosed = (part: unknown[]) => {
    const [version, bodies, others, product] = part[7] as [unknown, unknown[][], unknown, unknown];
    const opened = bodies.map((body) => {
      const [id, contents] = body[4] as unknown[];
      return [...body.slice(0, 4), [id, contents, false], ...body.slice(5)];
    });
    return [...part.slice(0, 7), [version, opened, others, product], ...part.slice(8)];
  };
  const solid = golf.Part.cuboid(1, 2, 3);
  const solidModel = golf.export_transfer(new golf.Group('').with_part(solid), 0.1, 15);
  const [modelKind, modelRecord] = decodeFile(solidModel);
  const solidParts = modelRecord[0] as unknown[][];
  assert.equal(readTransfer(solidModel).kind, 'model');
  assert.throws(
    () => readTransfer(fileBytes([modelKind, [solidParts.map(unclosed), ...modelRecord.slice(1)]])),
    refused,
  );
  const solidBefore = solid.fork();
  solid.set_name('renamed');
  const [, solidChange] = decodeFile(golf.transfer_change(solidBefore, solid, 0.1, 15));
  const [solidPartChange] = solidChange[0] as unknown[][];
  const solidAdded = solidPartChange[1] as unknown[];
  assert.equal(
    readTransfer(fileBytes(['change', [[solidPartChange], ...solidChange.slice(1)]])).kind,
    'change',
  );
  const unclosedChange = [solidPartChange[0], unclosed(solidAdded), ...solidPartChange.slice(2)];
  assert.throws(
    () => readTransfer(fileBytes(['change', [[unclosedChange], ...solidChange.slice(1)]])),
    refused,
  );
  assert.equal(
    readTransfer(fileBytes(['change', [[], null, withAdded([solidParts[0]])]])).kind,
    'change',
  );
  assert.throws(
    () => readTransfer(fileBytes(['change', [[], null, withAdded([unclosed(solidParts[0])])]])),
    refused,
  );
});

test('a sheet and point draw, and a change that moves them replays', async () => {
  const fixture = (name: string) =>
    new Uint8Array(readFileSync(new URL(`../data/occurrences/${name}.golf`, import.meta.url)));
  const file = readTransfer(fixture('sheet-and-point'));
  assert.equal(file.kind, 'model');
  const [sheet, point] = file.model.bodies;
  assert.equal(file.model.bodies.length, 2);
  assert.equal(sheet.faces?.length, 6);
  assert.equal(sheet.closed, false);
  assert.equal(point.faces?.length, 0);
  assert.equal(point.vertices?.length, 1);
  assert.deepEqual(
    file.model.source.tree.leaves.map((leaf) => leaf.body),
    ['["sheet",[1,1]]', '["wireframe",[1,1]]'],
  );
  const change = readTransfer(fixture('sheet-moved'));
  assert.equal(change.kind, 'change');
  const moved = replayOwned(file.model, change.change);
  assert.deepEqual(
    moved.bodies.map((body) => body.placement?.translation),
    [
      [0, 0, 7],
      [0, 0, 7],
    ],
  );
  const { viewer } = await transferViewer(false);
  try {
    const model = await viewer.load(fixture('sheet-and-point'));
    assert.equal(model.children.length, 2);
    await model.applyChange(fixture('sheet-moved'));
    assert.equal(model.children.length, 2);
  } finally {
    viewer.dispose();
  }
  const { localBodies, meshOf, releaseBodies } = await import('../../src/kernel/golf-types.ts');
  const [part] = golf.import_transfer(fixture('sheet-and-point')).fork_parts();
  const [row] = localBodies(part);
  assert.ok(row.owner instanceof golf.Sheet);
  assert.equal(row.key, 'sheet:1v1');
  assert.equal(meshOf(row.part, 0.1, 15, row.owner).triangles().length, 36);
  releaseBodies([row]);
  part.free();
});

test('a change reuses a target version already present in either member order', async () => {
  const part = golf.Part.cuboid(1, 2, 3);
  const held = new golf.Group('').with_part(part);
  const original = held.fork_part(0);
  part.set_name('new');
  const change = golf.transfer_change(original, part, 0.1, 15);
  for (const group of [
    new golf.Group('').with_part(original).with_part(part),
    new golf.Group('').with_part(part).with_part(original),
  ]) {
    const { viewer } = await transferViewer(false);
    try {
      const loaded = await viewer.load(golf.export_transfer(group, 0.1, 15));
      await loaded.applyChange(change);
      assert.deepEqual(
        loaded.children.map((child) => child.name),
        ['new', 'new_2'],
      );
      assert.ok(loaded.children.every((child) => 'faceIds' in child && child.faceIds.length === 6));
    } finally {
      viewer.dispose();
    }
  }
});

test('a split preserves the transform and colour of each authored body occurrence', () => {
  const beam = golf.Part.cuboid(4, 4, 4);
  const group = new golf.Group('').with_part(beam);
  const old = group.fork_part(0);
  const start = model(golf.export_transfer(group, 0.1, 15));
  const [use] = start.source.scriptUses ?? [];
  assert.ok(use);
  use.location = { ...use.location, translation: [7, 0, 0] };
  use.colour = { rgb: [1, 0, 0] };
  const leaf = start.source.tree.leaves[0];
  leaf.placement = use.location;
  leaf.colour = use.colour;
  start.source.layout = {
    assemblies: [],
    occurrenceId: start.source.tree.nodes[0].occurrenceId,
    name: start.source.tree.nodes[0].name,
    roots: [
      {
        kind: 'part',
        index: 0,
        name: use.name,
        location: use.location,
        colour: use.colour,
        occurrenceId: use.occurrenceId,
      },
    ],
  };
  beam.cut(golf.Part.cuboid(1, 8, 8));
  const delta = readTransfer(golf.transfer_change(old, beam, 0.1, 15));
  assert.equal(delta.kind, 'change');
  const split = replayOwned(start, delta.change);
  assert.equal(split.source.tree.leaves.length, 2);
  for (const child of split.source.tree.leaves) {
    assert.deepEqual(child.placement, use.location);
    assert.deepEqual(child.colour, use.colour);
  }
});

test('authored placement replay matches a full export and rejects a stale source', () => {
  const fixture = (name: string) =>
    new Uint8Array(readFileSync(new URL(`../data/occurrences/${name}.golf`, import.meta.url)));
  const start = model(fixture('authored-model'));
  const target = model(fixture('authored-moved'));
  const delta = readTransfer(fixture('authored-change'));
  assert.equal(delta.kind, 'change');
  if (delta.kind !== 'change') throw Error('expected change');
  const original = structuredClone(start.source);
  const native = structuredClone(delta.change);
  if (!native.occurrences) throw Error('expected occurrence edits');
  native.occurrences.authoring = null;
  assert.throws(() => replayOwned(start, native), /missing assembly definitions/);
  const staleTarget = structuredClone(delta.change);
  if (!staleTarget.occurrences) throw Error('expected occurrence edits');
  const tables = staleTarget.occurrences.authoring as [unknown, unknown];
  tables[1] = structuredClone(tables[0]);
  assert.throws(() => replayOwned(start, staleTarget), /differs from its occurrence tree/);
  assert.deepEqual(start.source, original);
  const [, badRows] = decodeFile(fixture('authored-model'));
  const partRows = badRows[0] as unknown[];
  partRows.push(structuredClone(partRows[0]));
  assert.throws(() => model(fileBytes(['model', badRows])), /duplicate authored part version/);
  const applied = replayOwned(start, delta.change);
  assert.deepEqual(applied.source.layout, target.source.layout);
  assert.deepEqual(instances(applied), instances(target));
  assert.throws(() => replayOwned(target, delta.change), /stale assembly/);
  assert.deepEqual(start.source.layout?.roots[1].location.translation, [0, 0, 0]);
  assert.deepEqual(applied.source.layout?.roots[1].location.translation, [12, 0, 0]);
});

test('restoreOwnStyles refuses a removed model, and leaves one loaded since under its name as it is', async () => {
  const { ownStyles, restoreOwnStyles } = await import('../../src/api/model.ts');
  const { viewer } = await transferViewer(false);
  try {
    const bytes = golf.export_transfer(assembly(), 0.1, 15);
    const model = await viewer.load(bytes);
    const block = model.find('block') as import('../../src/api/model.ts').Instance;
    const saved = ownStyles(block, ['color']);
    block.style({ color: '#ff0000' });
    await model.remove();
    const next = await viewer.load(bytes);
    assert.equal(next.name, model.name, 'the new model takes the free name');
    const again = next.find('block') as import('../../src/api/model.ts').Instance;
    again.style({ color: '#00ff00' });
    assert.throws(() => restoreOwnStyles(saved), { code: 'NotFound' });
    assert.equal(again.style()?.color, '#00ff00');
  } finally {
    viewer.dispose();
  }
});

test('restoreOwnStyles with the styles set puts back only what still has them', async () => {
  const { ownStyles, restoreOwnStyles } = await import('../../src/api/model.ts');
  const { viewer } = await transferViewer(false);
  try {
    const model = await viewer.load(golf.export_transfer(assembly(), 0.1, 15));
    const block = model.find('block') as import('../../src/api/model.ts').Instance;
    const face = block.faces([block.faceIds[0]]);
    face.style({ color: '#111111', opacity: 0.5 });
    let saved = ownStyles(face, ['color', 'opacity']);
    face.style({ color: '#2F74E0', opacity: 1 });
    restoreOwnStyles(saved, { color: '#2f74e0', opacity: 1 });
    assert.deepEqual([face.style()?.color, face.style()?.opacity], ['#111111', 0.5]);
    // Other code changes the colour after: it stays, and the opacity goes back.
    saved = ownStyles(face, ['color', 'opacity']);
    face.style({ color: '#2f74e0', opacity: 1 });
    face.style({ color: '#123456' });
    restoreOwnStyles(saved, { color: '#2f74e0', opacity: 1 });
    assert.deepEqual([face.style()?.color, face.style()?.opacity], ['#123456', 0.5]);
  } finally {
    viewer.dispose();
  }
});

function loadSplitFixture() {
  const raw = JSON.parse(
    readFileSync(new URL('../data/split-fixture.json', import.meta.url), 'utf8'),
  ) as { whole: string; index: string; parts: Record<string, string> };
  const fromB64 = (text: string) => new Uint8Array(Buffer.from(text, 'base64'));
  const parts = new Map<string, Uint8Array>(
    Object.entries(raw.parts).map(([sha, text]) => [sha, fromB64(text)]),
  );
  return { whole: fromB64(raw.whole), index: fromB64(raw.index), parts };
}

test('TypeScript joinTransfer matches whole readTransfer on Rust split fixture and validates errors', async () => {
  const { whole, index, parts } = loadSplitFixture();
  const wholeFile = readTransfer(whole);
  assert.equal(wholeFile.kind, 'model');
  const indexFile = readTransfer(index);
  assert.equal(indexFile.kind, 'index');
  // The fixture has 3 part rows (plate, pin_a, pin_b) where pin_a and pin_b share one SHA-256.
  assert.equal(indexFile.index.parts.length, 3);
  assert.equal(parts.size, 2);
  assert.equal(indexFile.index.parts[1].sha256, indexFile.index.parts[2].sha256);

  const joinedFromMap = await joinTransfer(indexFile.index, parts);
  assert.deepEqual(joinedFromMap, wholeFile.model);
  const joinedFromRecord = await joinTransfer(indexFile.index, Object.fromEntries(parts));
  assert.deepEqual(joinedFromRecord, wholeFile.model);
  assert.notEqual(joinedFromMap.source.parts[1], joinedFromMap.source.parts[2]);
  assert.equal(joinedFromMap.source.parts[0].ownership.part, fileLocalPartRevision(1));
  assert.equal(joinedFromMap.source.parts[1].ownership.part, fileLocalPartRevision(2));
  assert.equal(joinedFromMap.source.parts[2].ownership.part, fileLocalPartRevision(3));
  assert.equal(joinedFromMap.source.scriptSlots?.length, 3);

  const [firstSha] = [...parts.keys()];
  const firstPart = parts.get(firstSha);
  assert.ok(firstPart);
  const missing = new Map(parts);
  missing.delete(firstSha);
  await assert.rejects(() => joinTransfer(indexFile.index, missing), /missing part/);

  const wrongSize = new Map(parts);
  wrongSize.set(firstSha, firstPart.subarray(0, 10));
  await assert.rejects(() => joinTransfer(indexFile.index, wrongSize), /size does not match/);

  const corrupted = new Uint8Array(firstPart);
  corrupted[corrupted.length - 1] ^= 0xff;
  const wrongDigest = new Map(parts);
  wrongDigest.set(firstSha, corrupted);
  await assert.rejects(() => joinTransfer(indexFile.index, wrongDigest), /SHA-256 does not match/);

  // Non-part transfer bytes with matching SHA and size are refused.
  const wholeDigest = (await import('node:crypto'))
    .createHash('sha256')
    .update(whole)
    .digest('hex');
  const fakeIndex = {
    ...indexFile.index,
    parts: [{ sha256: wholeDigest, size: whole.byteLength }],
    tree: { ...indexFile.index.tree, leaves: [] },
    scriptUses: undefined,
    layout: undefined,
  };
  await assert.rejects(
    () => joinTransfer(fakeIndex, new Map([[wholeDigest, whole]])),
    /is not a part file/,
  );
});

test('Viewer.load fetches each distinct split part once, supports kernel inspect, retries and changes', async () => {
  const { whole, index, parts } = loadSplitFixture();
  const { viewer, loads, crash } = await transferViewer(false);
  try {
    // Loading an index without a part source or loading a bare part file is refused.
    await assert.rejects(() => viewer.load(index), /provide a parts loader/);
    const [samplePart] = parts.values();
    await assert.rejects(() => viewer.load(samplePart), /part file; load its model index/);

    const fetched: string[] = [];
    let progressCalls = 0;
    const loaded = await viewer.load(index, {
      parts: async (sha, { signal, progress }) => {
        assert.ok(signal instanceof AbortSignal);
        fetched.push(sha);
        progress?.();
        const bytes = parts.get(sha);
        assert.ok(bytes, `unexpected sha ${sha}`);
        return bytes;
      },
      progress: () => {
        progressCalls += 1;
      },
    });
    // 3 part rows, 2 distinct SHAs -> fetched once per distinct SHA.
    assert.equal(fetched.length, 2);
    assert.equal(new Set(fetched).size, 2);
    assert.equal(progressCalls, 2);

    const wholeLoaded = await viewer.load(whole);
    assert.deepEqual(loaded.bounds(), wholeLoaded.bounds());
    assert.equal(loaded.children.length, 4);
    await wholeLoaded.remove();

    // Kernel measurement joins the index + parts in the worker via golf_js join_transfer.
    const pinB = loaded.find('pin_b') as import('../../src/api/model.ts').Instance;
    assert.ok(pinB);
    const beforeInspect = await viewer.inspect(pinB.faces([pinB.faceIds[0]]));
    assert.ok(Object.keys(beforeInspect.values).length > 0);
    assert.deepEqual(loads, [0]);

    // Build an authored occurrence change moving pin_b from x=30 to x=45 and apply it to the split model.
    const [, wholeRecord] = decodeFile(whole);
    const wholeParts = wholeRecord[0] as unknown[][];
    const wholeAssembly = wholeRecord[3] as [unknown, unknown[][], unknown[][], unknown[]];
    const wholeUses = wholeRecord[4] as unknown[][];
    const wholeLayout = wholeRecord[6] as [unknown[], unknown[][], string, string];
    const partVersions = wholeParts.map((part) => (part[7] as unknown[])[0]);
    const rootNode = wholeAssembly[1][0];
    const rootOccId = rootNode[5] as string;
    const oldLeaf = wholeAssembly[2][3];
    const movedPlacement = [
      [45, 0, 0],
      [0, 0, 0, 1],
    ];
    const newLeaf = oldLeaf.map((v, i) => (i === 4 ? movedPlacement : v));
    const newUses = wholeUses.map((use, i) =>
      i === 3 ? use.map((v, j) => (j === 6 ? movedPlacement : v)) : use,
    );
    const newLayout = [
      wholeLayout[0],
      wholeLayout[1].map((row, i) =>
        i === 3 ? row.map((v, j) => (j === 1 ? movedPlacement : v)) : row,
      ),
      wholeLayout[2],
      wholeLayout[3],
    ];
    const occurrenceChange = fileBytes([
      'change',
      [
        [],
        null,
        [
          rootOccId,
          partVersions,
          partVersions,
          [],
          [[oldLeaf, newLeaf]],
          [],
          [],
          [
            [wholeLayout, wholeUses],
            [newLayout, newUses],
          ],
        ],
      ],
    ]);

    await loaded.applyChange(occurrenceChange);
    const movedPinB = loaded.find('pin_b') as import('../../src/api/model.ts').Instance;
    const movedBox = movedPinB.bounds();
    assert.ok(
      movedBox && Math.abs((movedBox.min[0] + movedBox.max[0]) / 2 - 45) < 0.2,
      `pin_b moved to x=45: ${JSON.stringify(movedBox)}`,
    );

    // Kernel replays join_transfer + apply_transfer_change, including after worker loss.
    const afterInspect = await viewer.inspect(movedPinB.faces([movedPinB.faceIds[0]]));
    assert.ok(Object.keys(afterInspect.values).length > 0);
    assert.deepEqual(loads, [0, 1]);

    crash();
    const recoveredInspect = await viewer.inspect(movedPinB.faces([movedPinB.faceIds[0]]));
    assert.ok(Object.keys(recoveredInspect.values).length > 0);
    assert.deepEqual(loads, [0, 1, 1]);
  } finally {
    viewer.dispose();
  }
});

test('saved selection distinguishes shared placements and independent definitions on whole and split loads', async () => {
  const { whole, index, parts } = loadSplitFixture();
  const { viewer } = await transferViewer(false);
  const saved = { model: 'rig', fingerprint: 'revision-a' };
  try {
    const first = await viewer.load(whole, { saved });
    const second = await viewer.load(index, {
      saved,
      parts: async (sha) => {
        const part = parts.get(sha);
        assert.ok(part);
        return part;
      },
    });
    const a = first.instance('/1');
    const b = first.instance('/2');
    const other = first.instance('/3');
    const id = a.faceIds[0];
    assert.match(id, /^Face#\d+@/);
    assert.equal(id, b.faceIds[0]);
    assert.notEqual(id, other.faceIds[0]);
    const lookup = viewer.transferSelections(first.name);
    assert.ok(lookup);
    const record = lookup.record('/2', id);
    assert.ok(record);
    const value = lookup.selection('/2', record);
    assert.ok(value);
    assert.deepEqual(value.occurrence, b.occurrenceRef);
    assert.equal(value.assembly_occurrence, null);
    const selected = second.resolveSelection(JSON.parse(JSON.stringify(value)));
    assert.deepEqual(selected.ids, [id]);
    assert.equal(selected.instance.path, '/2');
    assert.throws(() => second.resolveSelection({ ...value, occurrence: null }));
    assert.throws(() => second.resolveSelection({ ...value, fingerprint: 'old' }));
    assert.throws(() => second.resolveSelection({ ...value, model: 'another' }));
    assert.throws(() => second.resolveSelection({ ...value, id: other.faceIds[0] }));
    assert.throws(() => other.faces(id));
    assert.throws(() => a.faces('Face(1v1)'));
  } finally {
    viewer.dispose();
  }
});

test('tracking numbers survive the JavaScript safe integer boundary', async () => {
  const [kind, data] = decodeFile(loadSplitFixture().whole);
  const definitions = data.at(-1) as [unknown, string[][]][];
  const faces = definitions[1][1][3];
  faces[0] = '0020000000000000';
  faces[1] = '0020000000000001';
  const { viewer } = await transferViewer(false);
  try {
    const loaded = await viewer.load(fileBytes([kind, data]));
    const pin = loaded.instance('/1');
    for (const number of ['9007199254740992', '9007199254740993']) {
      const id = pin.faceIds.find((value) => value.startsWith(`Face#${number}@`));
      assert.ok(id);
      assert.deepEqual(pin.faces(id).ids, [id]);
    }
    faces[1] = faces[0];
    assert.throws(() => readTransfer(fileBytes([kind, data])), /duplicate tracking number/);
  } finally {
    viewer.dispose();
  }
});

test('a view without the identity table keeps row keys private', async () => {
  const [kind, data] = decodeFile(loadSplitFixture().whole);
  data.pop();
  const { viewer } = await transferViewer(false);
  try {
    const loaded = await viewer.load(fileBytes([kind, data]));
    const instance = loaded.instance('/1');
    assert.deepEqual(instance.faceIds, []);
    assert.deepEqual(instance.edgeIds, []);
    assert.throws(() => instance.faces('Face(1v1)'), { code: 'CapabilityMissing' });
  } finally {
    viewer.dispose();
  }
});

test('model.partUses returns placements in leaf order for index models and undefined for whole models', async () => {
  const { whole, index, parts } = loadSplitFixture();
  const { viewer } = await transferViewer(false);
  try {
    // Rust-written split fixture: row 0 = plate at x=0, row 1 = pin_a at x=10 and x=20,
    // row 2 = pin_b at x=30 (same SHA as row 1, separate index row).
    const splitModel = await viewer.load(index, {
      parts: async (sha) => {
        const bytes = parts.get(sha);
        assert.ok(bytes, `missing part ${sha}`);
        return bytes;
      },
    });
    const wholeModel = await viewer.load(whole);
    assert.equal(wholeModel.partUses(0), undefined, 'whole File::Model returns undefined');

    const row0 = splitModel.partUses(0);
    const row1 = splitModel.partUses(1);
    const row2 = splitModel.partUses(2);
    assert.ok(row0 && row1 && row2);
    assert.equal(row0.length, 1);
    assert.deepEqual(
      row0[0].instances.map((i) => i.name),
      ['plate'],
    );
    assert.deepEqual(row0[0].matrix.slice(12, 15), [0, 0, 0]);

    assert.equal(row1.length, 2, 'row 1 placed twice');
    assert.deepEqual(
      row1[0].instances.map((i) => i.name),
      ['pin_a_1'],
    );
    assert.deepEqual(row1[0].matrix.slice(12, 15), [10, 0, 0]);
    assert.deepEqual(
      row1[1].instances.map((i) => i.name),
      ['pin_a_2'],
    );
    assert.deepEqual(row1[1].matrix.slice(12, 15), [20, 0, 0]);

    assert.equal(row2.length, 1, 'row 2 shares SHA with row 1 but stays its own row');
    assert.deepEqual(
      row2[0].instances.map((i) => i.name),
      ['pin_b'],
    );
    assert.deepEqual(row2[0].matrix.slice(12, 15), [30, 0, 0]);
    assert.deepEqual(splitModel.partUses(3), [], 'out-of-range row on index model returns []');
    assert.deepEqual(splitModel.partUses(-1), [], 'negative row on index model returns []');
  } finally {
    viewer.dispose();
  }
});

test('model.partUses groups multi-body placements and returns partToWorld without bodyToPart', async () => {
  const { createHash } = await import('node:crypto');
  const { viewer } = await transferViewer(false);
  try {
    // Two-body part placed twice, with non-identity body placements inside the part frame.
    const a = golf.Part.cuboid(6, 6, 6);
    const b = golf.Part.cuboid(6, 6, 6);
    b.move_by(golf.Location.translation(20, 0, 0));
    a.fuse(b);
    a.set_name('twin');
    const group = new golf.Group('root').with_part(a, 'twin_a').with_part(a, 'twin_b');
    const whole = golf.export_transfer(group, 0.1, 15);
    const [, rawModel] = decodeFile(whole);
    const rawParts = rawModel[0] as unknown[][];
    const rawAssembly = rawModel[3] as [unknown, unknown[][], unknown[][], unknown[]];
    const rawUses = rawModel[4] as unknown[][] | null;
    const rawSlots = rawModel[5] as unknown[][] | null;
    const rawLayout = rawModel[6];

    // Give each body in the part a non-identity bodyToPart offset (+3 in Y and -3 in Y)
    // and place the second occurrence (twin_b, leaves 2 and 3) at translation (50, 0, 0).
    const bodies = (rawParts[0][7] as unknown[])[1] as unknown[][];
    assert.equal(bodies.length, 2, 'twin part has two bodies');
    bodies[0][2] = [
      [0, 3, 0],
      [0, 0, 0, 1],
    ];
    bodies[1][2] = [
      [0, -3, 0],
      [0, 0, 0, 1],
    ];
    assert.equal(rawAssembly[2].length, 4, 'two bodies placed twice -> four leaves');
    for (const idx of [2, 3]) {
      rawAssembly[2][idx][4] = [
        [50, 0, 0],
        [0, 0, 0, 1],
      ];
    }
    if (Array.isArray(rawUses) && rawUses.length >= 2) {
      rawUses[1][6] = [
        [50, 0, 0],
        [0, 0, 0, 1],
      ];
    }

    // Split into File::Index + File::Part matching golf_transfer::split.
    const fileLocal = (row1: number) => [
      '0'.repeat(48),
      row1.toString(16).padStart(16, '0'),
      '0000000000000001',
    ];
    const revMap = new Map<string, string[]>();
    rawParts.forEach((part, idx) => {
      revMap.set(JSON.stringify((part[7] as unknown[])[0]), fileLocal(idx + 1));
    });
    for (const leaf of rawAssembly[2]) {
      const mapped = revMap.get(JSON.stringify(leaf[1]));
      assert.ok(mapped);
      leaf[1] = mapped;
    }
    if (Array.isArray(rawUses)) {
      for (const use of rawUses) {
        const mapped = revMap.get(JSON.stringify(use[2]));
        assert.ok(mapped);
        use[2] = mapped;
      }
    }
    const partMap = new Map<string, Uint8Array>();
    const partRefs: [string, number][] = [];
    rawParts.forEach((part, idx) => {
      const copy = part.slice();
      const own = (copy[7] as unknown[]).slice();
      own[0] = fileLocal(1);
      copy[7] = own;
      const partBytes = fileBytes(['part', copy, Array.isArray(rawSlots) ? rawSlots[idx] : null]);
      const digest = createHash('sha256').update(partBytes).digest('hex');
      partRefs.push([digest, partBytes.byteLength]);
      partMap.set(digest, partBytes);
    });
    const indexBytes = fileBytes([
      'index',
      [partRefs, rawModel[1], rawModel[2], rawAssembly, rawUses ?? null, rawLayout ?? null],
    ]);

    const loaded = await viewer.load(indexBytes, {
      parts: async (sha) => {
        const bytes = partMap.get(sha);
        assert.ok(bytes, `missing part ${sha}`);
        return bytes;
      },
    });
    const uses = loaded.partUses(0);
    assert.ok(uses);
    assert.equal(uses.length, 2, 'two placements of the two-body part');
    assert.equal(uses[0].instances.length, 2, 'first placement groups both bodies');
    assert.equal(uses[1].instances.length, 2, 'second placement groups both bodies');
    assert.deepEqual(
      uses[0].matrix.slice(12, 15),
      [0, 0, 0],
      'first placement matrix is partToWorld (excludes bodyToPart +/-3 in Y)',
    );
    assert.deepEqual(
      uses[1].matrix.slice(12, 15),
      [50, 0, 0],
      'second placement matrix is partToWorld (excludes bodyToPart +/-3 in Y)',
    );
    // Confirm the body instances actually have distinct world bounds from bodyToPart.
    const y0 = uses[0].instances[0].bounds().min[1];
    const y1 = uses[0].instances[1].bounds().min[1];
    assert.ok(Math.abs(y0 - y1 - 6) < 0.2, `bodies offset in Y by 6mm (${y0} vs ${y1})`);
  } finally {
    viewer.dispose();
  }
});

test('model.partUses matches Rust part_diff_uses_fixture across multi-body, rotated sub-assembly, and shared-SHA rows', async () => {
  const { viewer } = await transferViewer(false);
  try {
    const fixture = JSON.parse(
      readFileSync(new URL('../data/part-diff-uses-fixture.json', import.meta.url), 'utf8'),
    ) as {
      index_base64: string;
      parts: Record<string, string>;
      row_shas: string[];
      uses: Array<{
        row: number;
        use: number;
        sha256: string;
        bodies: number;
        path: string[];
        matrix: number[];
      }>;
    };
    const indexBytes = Uint8Array.from(Buffer.from(fixture.index_base64, 'base64'));
    const splitModel = await viewer.load(indexBytes, {
      parts: async (sha) => {
        const b64 = fixture.parts[sha];
        assert.ok(b64, `missing part ${sha}`);
        return Uint8Array.from(Buffer.from(b64, 'base64'));
      },
    });
    const expectedByRow = new Map<number, typeof fixture.uses>();
    for (const entry of fixture.uses) {
      const list = expectedByRow.get(entry.row) ?? [];
      list.push(entry);
      expectedByRow.set(entry.row, list);
    }
    for (let row = 0; row < fixture.row_shas.length; row++) {
      const actual = splitModel.partUses(row);
      assert.ok(actual, `row ${row} should return an array`);
      const expected = expectedByRow.get(row) ?? [];
      assert.equal(actual.length, expected.length, `row ${row} use count`);
      for (let i = 0; i < expected.length; i++) {
        assert.equal(expected[i].use, i, `fixture use index matches array index`);
        assert.equal(
          actual[i].instances.length,
          expected[i].bodies,
          `row ${row} use ${i} body count`,
        );
        for (let k = 0; k < 16; k++) {
          assert.ok(
            Math.abs(actual[i].matrix[k] - expected[i].matrix[k]) < 1e-6,
            `row ${row} use ${i} matrix[${k}]: ${actual[i].matrix[k]} vs ${expected[i].matrix[k]}`,
          );
        }
      }
    }
    const row1 = splitModel.partUses(1);
    assert.ok(row1 && row1.length === 2);
    assert.equal(
      row1[0].instances[0].name,
      'pin_first',
      'row 1 use 0 follows assembly.leaves order',
    );
    assert.equal(
      row1[1].instances[0].name,
      'pin_in_sub',
      'row 1 use 1 follows assembly.leaves order',
    );
    assert.deepEqual(splitModel.partUses(fixture.row_shas.length), []);
  } finally {
    viewer.dispose();
  }
});
