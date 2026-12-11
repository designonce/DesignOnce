// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import type { Model } from '../../src/api/model.ts';
import type { ModelOwnerToken } from '../../src/api/model-owner.ts';
import { ReferenceStore } from '../../src/api/reference-store.ts';
import { Vec3 } from '../../src/core/vec3.ts';

const owner: ModelOwnerToken = Object.freeze({ session: Symbol(), incarnation: Symbol() });
const other: ModelOwnerToken = Object.freeze({ session: owner.session, incarnation: Symbol() });
const model = { name: 'part' } as Model;
function store() {
  return new ReferenceStore(
    () => {},
    () => model,
  );
}
const point = (at: unknown = [1, 2, 3]) => ({
  kind: 'point' as const,
  model: 'part',
  at: at as [number, number, number],
});

test('reference inputs accept all vector forms and snapshots cannot mutate stored geometry', () => {
  const refs = store();
  const input = [1, 2, 3] as [number, number, number];
  const p = refs.add(owner, point(input));
  input[0] = 9;
  const detached = p.options.at;
  detached.x = 8;
  assert.deepEqual(p.options.at.toArray(), [1, 2, 3]);
  assert.deepEqual(refs.snapshot()[0]?.options, p.options);
  const a = refs.add(owner, {
    kind: 'axis',
    model,
    anchor: { x: 1, y: 2, z: 3 },
    direction: new Vec3(0, 0, 2),
  });
  assert.deepEqual(a.options.direction.toArray(), [0, 0, 1]);
  const plane = refs.add(owner, {
    kind: 'plane',
    model,
    origin: new Vec3(1, 2, 3),
    normal: [0, 3, 0],
  });
  assert.deepEqual(plane.options.normal.toArray(), [0, 1, 0]);
  assert.equal(p.model, model);
  const face = refs.add(owner, {
    kind: 'point',
    model,
    at: [0, 0, 0],
    on: { path: '/0', id: 'Face(1v1)' },
  });
  const attached = face.options.on;
  if (!attached) throw new Error('expected face attachment');
  attached.id = 'Face(2v1)';
  assert.equal(face.options.on?.id, 'Face(1v1)');
});

test('reference set validates the whole patch and endpoint group edits reject without mutation', () => {
  const refs = store();
  const a = refs.add(owner, point());
  const b = refs.add(owner, point());
  const line = refs.add(owner, { kind: 'line', model, from: a.name, to: b.name });
  let changes = 0;
  refs.onChange(() => {
    changes++;
  });
  assert.throws(() => a.set({ at: [4, 5, 6], group: 'green', bogus: 1 } as never), {
    code: 'InvalidValue',
  });
  assert.throws(() => a.set({ group: 'green' }), { code: 'InvalidValue' });
  assert.throws(() => b.set({ group: 'blue' }), { code: 'InvalidValue' });
  assert.throws(() => line.set({ to: 'missing', group: 'green' }), { code: 'InvalidValue' });
  assert.throws(() => line.set({ from: b.name, group: 'green' }), { code: 'InvalidValue' });
  const axis = refs.add(owner, { kind: 'axis', model, anchor: [0, 0, 0], direction: [1, 0, 0] });
  assert.throws(() => axis.set({ anchor: [2, 2, 2], direction: [0, 0, 0] }), {
    code: 'InvalidValue',
  });
  assert.throws(() => axis.set({ direction: [NaN, 1, 0] }), { code: 'InvalidValue' });
  assert.deepEqual(axis.options.anchor.toArray(), [0, 0, 0]);
  assert.equal(a.options.group, 'orange');
  assert.equal(b.options.group, 'orange');
  assert.equal(line.options.to, b.name);
  assert.equal(changes, 1);
  line.set({ from: b.name, to: b.name });
  assert.equal(changes, 2);
});

test('large finite directions and normals stay normalized', () => {
  const refs = store();
  const axis = refs.add(owner, {
    kind: 'axis',
    model,
    anchor: [0, 0, 0],
    direction: [1.5e308, 1.5e308, 1.5e308],
  });
  assert.ok(Math.abs(Math.hypot(...axis.options.direction) - 1) < 1e-14);
  assert.ok(axis.options.direction.every((x) => x > 0));
  const plane = refs.add(owner, {
    kind: 'plane',
    model,
    origin: [0, 0, 0],
    normal: [0, 1, 0],
  });
  plane.set({ normal: [1.5e308, 1.5e308, 0] });
  assert.ok(Math.abs(Math.hypot(...plane.options.normal) - 1) < 1e-14);
});

test('malformed vectors give InvalidValue without changing references', () => {
  const refs = store();
  for (const at of [null, 7, 'wrong', {}, [1, 2], [1, 2, 3, 4]]) {
    assert.throws(() => refs.add(owner, point(at)), { code: 'InvalidValue' });
  }
  assert.equal(refs.snapshot().length, 0);
  const axis = refs.add(owner, { kind: 'axis', model, anchor: [0, 0, 0], direction: [1, 0, 0] });
  for (const direction of [null, 12, {}, [1, 2]]) {
    assert.throws(() => axis.set({ direction } as never), { code: 'InvalidValue' });
  }
  assert.deepEqual(axis.options.direction.toArray(), [1, 0, 0]);
});

test('attachments require own path and id and remain valid after copying', () => {
  const refs = store();
  const inherited = Object.create({ path: '/0', id: 'Face(1v1)' });
  assert.throws(() => refs.add(owner, { ...point(), on: inherited }), { code: 'InvalidValue' });
  assert.equal(refs.snapshot().length, 0);
  const attached = refs.add(owner, { ...point(), on: { path: '/0', id: 'Face(1v1)' } });
  assert.throws(() => attached.set({ on: inherited }), { code: 'InvalidValue' });
  assert.deepEqual(attached.options.on, { path: '/0', id: 'Face(1v1)' });
});

test('a throwing listener drains every committed notification, including reentrant changes', () => {
  const refs = store();
  const first = refs.add(owner, point());
  const second = refs.addChain(owner, point(), first.name);
  const seen: string[] = [];
  refs.onChange((handle, change) => {
    if (handle === first && change === 'remove') {
      refs.add(owner, point());
      throw new Error('first listener failed');
    }
  });
  refs.onChange((handle, change) => seen.push(`${change}:${handle.kind}`));
  assert.throws(() => first.remove(), /first listener failed/);
  assert.deepEqual(seen, ['remove:line', 'remove:point', 'add:point']);
  assert.equal(second.removed, false);
  assert.equal(refs.snapshot().length, 2);
});

test('a throwing add listener delivers both handles of a committed chain', () => {
  const refs = store();
  const first = refs.add(owner, point());
  const seen: string[] = [];
  refs.onChange((_handle, change) => {
    if (change === 'add') throw new Error('add failed');
  });
  refs.onChange((handle, change) => seen.push(`${change}:${handle.kind}`));
  assert.throws(() => refs.addChain(owner, point(), first.name), /add failed/);
  assert.deepEqual(seen, ['add:point', 'add:line']);
  assert.equal(refs.snapshot().length, 3);
});

test('point removal notifies lines before points with committed snapshots', () => {
  const refs = store();
  const a = refs.add(owner, point());
  const b = refs.add(owner, point());
  const line = refs.add(owner, { kind: 'line', model, from: a.name, to: b.name });
  const seen: string[] = [];
  refs.onChange((handle, change) => {
    assert.equal(change, 'remove');
    assert.deepEqual(
      refs.snapshot().map((r) => r.name),
      [b.name],
    );
    seen.push(handle.name);
  });
  a.remove();
  assert.deepEqual(seen, [line.name, a.name]);
  assert.equal(line.removed, true);
  assert.equal(a.removed, true);
});

test('reference no-op set emits nothing; removed handles retain data but reject mutation', () => {
  const refs = store();
  const p = refs.add(owner, point());
  let changes = 0;
  refs.onChange(() => {
    changes++;
  });
  p.set({ at: [1, 2, 3], group: 'orange' });
  assert.equal(changes, 0);
  const saved = p.options;
  refs.removeOwner(owner);
  assert.equal(changes, 1);
  p.remove();
  assert.equal(changes, 1);
  assert.deepEqual(p.options.at.toArray(), saved.at.toArray());
  assert.throws(() => p.set({ at: [4, 5, 6] }), { code: 'NotFound' });
  const q = refs.add(other, point());
  assert.equal(q.name, 'orange point 2');
  assert.throws(() => refs.add(other, { kind: 'line', model, from: q.name, to: p.name }), {
    code: 'InvalidValue',
  });
  assert.deepEqual(
    refs.snapshot().map((r) => r.name),
    [q.name],
  );
});

test('rebuild drops unattached references and lines with removed endpoints', () => {
  const refs = store();
  const attached = refs.add(owner, { ...point(), on: { path: '/0', id: 'Face(1v1)' } });
  const free = refs.add(owner, point());
  const line = refs.add(owner, { kind: 'line', model, from: attached.name, to: free.name });
  refs.reconcileOwner(owner);
  assert.deepEqual(refs.snapshot(), []);
  assert.ok([attached, free, line].every((handle) => handle.removed));
});

test('face identity proof retains only unchanged attached faces and their lines', () => {
  const identity = (face: string) => ({
    path: '/0',
    face,
    leaf: '[1,1]',
    part: '[2,1]',
    body: '[3,1]',
  });
  let live = new Map([
    ['Face(1v1)', identity('Face(1v1)')],
    ['Face(2v1)', identity('Face(2v1)')],
  ]);
  const refs = new ReferenceStore(
    () => {},
    () => model,
    (_owner, _path, id) => live.get(id) ?? null,
  );
  const keep = refs.add(owner, { ...point(), on: { path: '/0', id: 'Face(1v1)' } });
  const lost = refs.add(owner, { ...point(), on: { path: '/0', id: 'Face(2v1)' } });
  const free = refs.add(owner, point());
  const otherFree = refs.add(owner, point());
  const freeLine = refs.add(owner, { kind: 'line', model, from: free.name, to: otherFree.name });
  const axis = refs.add(owner, {
    kind: 'axis',
    model,
    anchor: [0, 0, 0],
    direction: [1, 0, 0],
    on: { path: '/0', id: 'Face(2v1)' },
  });
  const plane = refs.add(owner, {
    kind: 'plane',
    model,
    origin: [0, 0, 0],
    normal: [0, 0, 1],
    on: { path: '/0', id: 'Face(2v1)' },
  });
  const line = refs.add(owner, { kind: 'line', model, from: keep.name, to: lost.name });
  live = new Map([['Face(1v1)', identity('Face(1v1)')]]);
  refs.reconcileOwner(owner, { successor: (old) => (old.face === 'Face(1v1)' ? old : null) });
  assert.deepEqual(refs.snapshot(), [keep]);
  assert.ok([lost, free, otherFree, freeLine, axis, plane, line].every((handle) => handle.removed));
  refs.reconcileOwner(owner); // A kernel rebuild has no proof, even with the same face ID.
  assert.deepEqual(refs.snapshot(), []);
});

test('a missed committed revision cannot borrow a later proof', () => {
  const identity = { path: '/0', face: 'Face(1v1)', leaf: '[1,1]', part: '[2,1]', body: '[3,1]' };
  const refs = new ReferenceStore(
    () => {},
    () => model,
    () => identity,
    () => 5,
  );
  const face = refs.add(owner, { ...point(), on: { path: '/0', id: identity.face } });
  refs.reconcileOwner(owner, { successor: () => identity }, 7);
  assert.equal(face.removed, true);
});

test('a proven occurrence move updates the attached path', () => {
  const initial = { path: '/0', face: 'Face(1v1)', leaf: '[1,1]', part: '[2,1]', body: '[3,1]' };
  let live = initial;
  const refs = new ReferenceStore(
    () => {},
    () => model,
    (_owner, path, face) => (path === live.path && face === live.face ? live : null),
  );
  const point = refs.add(owner, {
    kind: 'point',
    model,
    at: [0, 0, 0],
    on: { path: '/0', id: initial.face },
  });
  const changes: string[] = [];
  refs.onChange((_ref, change) => changes.push(change));
  live = { ...initial, path: '/1' };
  const proof = { successor: () => live };
  refs.reconcileOwner(owner, proof);
  assert.equal(point.options.on?.path, '/1');
  assert.deepEqual(changes, ['update']);
  refs.reconcileOwner(owner, proof);
  assert.deepEqual(changes, ['update']);
});

test('a replaced face with the same ID and path is not continuity proof', () => {
  const identity = { path: '/0', face: 'Face(1v1)', leaf: '[1,1]', part: '[2,1]', body: '[3,1]' };
  const refs = new ReferenceStore(
    () => {},
    () => model,
    () => identity,
  );
  const point = refs.add(owner, {
    kind: 'point',
    model,
    at: [0, 0, 0],
    on: { path: '/0', id: identity.face },
  });
  const plane = refs.add(owner, {
    kind: 'plane',
    model,
    origin: [0, 0, 0],
    normal: [0, 0, 1],
    on: { path: '/0', id: identity.face },
  });
  const axis = refs.add(owner, {
    kind: 'axis',
    model,
    anchor: [0, 0, 0],
    direction: [1, 0, 0],
    on: { path: '/0', id: identity.face },
  });
  const free = refs.add(owner, { kind: 'point', model, at: [1, 0, 0] });
  const line = refs.add(owner, { kind: 'line', model, from: point.name, to: free.name });
  refs.reconcileOwner(owner, { successor: () => null });
  assert.deepEqual(refs.snapshot(), []);
  assert.ok([point, plane, axis, free, line].every((handle) => handle.removed));
});

test('every attachment must name a resolved face, including chains and patches', () => {
  const face = { path: '/0', face: 'Face(1v1)', leaf: 'leaf', part: 'part', body: 'body' };
  const refs = new ReferenceStore(
    () => {},
    () => model,
    (_owner, path, id) => (path === face.path && id === face.face ? face : null),
  );
  const first = refs.add(owner, { ...point(), on: { path: '/0', id: face.face } });
  const before = first.options;
  let events = 0;
  refs.onChange(() => events++);
  for (const id of ['Edge(1v1)', 'Vertex(1v1)', 'Face(2v1)', 'Face(nope)']) {
    const on = { path: '/0', id };
    assert.throws(() => refs.add(owner, { ...point(), on }), { code: 'InvalidValue' });
    assert.throws(() => refs.addChain(owner, { ...point(), on }, first.name), {
      code: 'InvalidValue',
    });
    assert.throws(() => first.set({ on }), { code: 'InvalidValue' });
  }
  assert.equal(refs.snapshot().length, 1);
  assert.equal(refs.snapshot()[0]?.name, first.name);
  assert.deepEqual(first.options, before);
  assert.equal(events, 0);
});

test('placement and updates reject a missing face before changing a reference', () => {
  const live = { path: '/0', face: 'Face(1v1)', leaf: '[1,1]', part: '[2,1]', body: '[3,1]' };
  const refs = new ReferenceStore(
    () => {},
    () => model,
    (_owner, path, id) => (path === '/0' && id === live.face ? live : null),
  );
  const plane = refs.add(owner, {
    kind: 'plane',
    model,
    origin: [0, 0, 0],
    normal: [0, 0, 1],
    on: { path: '/0', id: live.face },
  });
  assert.throws(() => refs.add(owner, { ...point(), on: { path: '/1', id: live.face } }), {
    code: 'InvalidValue',
  });
  assert.throws(() => plane.set({ on: { path: '/0', id: 'Face(2v1)' } }), { code: 'InvalidValue' });
  assert.deepEqual(refs.snapshot(), [plane]);
  assert.deepEqual(plane.options.on, { path: '/0', id: live.face });
});

test('a chain listener cannot publish an addition after removing its point', () => {
  const refs = store();
  const first = refs.add(owner, point());
  const seen: string[] = [];
  refs.onChange((ref, change) => {
    seen.push(`${change}:${ref.kind}:${ref.name}`);
    if (change === 'add' && ref.kind === 'point') ref.remove();
  });
  const next = refs.addChain(owner, point(), first.name);
  assert.equal(next.removed, true);
  assert.equal(refs.snapshot().length, 1);
  assert.deepEqual(
    seen.map((event) => event.split(':').slice(0, 2).join(':')),
    ['add:point', 'add:line', 'remove:line', 'remove:point'],
  );
});

test('a chain listener updating its point delivers both additions first', () => {
  const refs = store();
  const first = refs.add(owner, point());
  const seen: string[] = [];
  refs.onChange((ref, change) => {
    seen.push(`${change}:${ref.kind}`);
    if (change === 'add' && ref.kind === 'point') ref.set({ at: [4, 5, 6] });
  });
  refs.addChain(owner, point(), first.name);
  assert.deepEqual(seen, ['add:point', 'add:line', 'update:point']);
});

test('rejected chain adds neither point nor line', () => {
  const refs = store();
  const previous = refs.add(owner, point());
  let events = 0;
  refs.onChange(() => events++);
  assert.throws(() => refs.addChain(owner, point(), previous.name, 'missing'), {
    code: 'InvalidValue',
  });
  assert.deepEqual(refs.snapshot(), [previous]);
  assert.equal(events, 0);
});

test('owner removal notifies attached lines before points and preserves other owners', () => {
  const refs = store();
  const first = refs.add(owner, point());
  const second = refs.add(owner, point());
  const line = refs.add(owner, { kind: 'line', model, from: first.name, to: second.name });
  const kept = refs.add(other, point());
  const events: string[] = [];
  refs.onChange((reference, change) => {
    assert.equal(change, 'remove');
    events.push(reference.name);
    assert.deepEqual(
      refs.snapshot().map((item) => item.name),
      [kept.name],
    );
  });
  refs.removeOwner(owner);
  assert.deepEqual(events, [line.name, first.name, second.name]);
});
