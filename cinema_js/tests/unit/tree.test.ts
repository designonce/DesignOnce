// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { hasMesh, isolate, meshOf } from '../../src/kernel/golf-types.ts';
import { KernelHost } from '../../src/kernel/host.ts';
import { locationMatrix, ModelTree } from '../../src/kernel/tree.ts';
import { golf } from './golf.ts';

const box = () => golf.Part.cuboid(10, 10, 10);
const paths = (tree: ModelTree) => tree.nodes().map((n) => `${n.path} ${n.name}`);

test('the tree changes as golf assemblies do', () => {
  const tree = new ModelTree();
  tree.show(box(), 'plate', {});
  tree.show(box(), 'bolt', { group: 'bolts' });
  assert.deepEqual(paths(tree), ['/0 plate', '/1 bolts', '/1/0 bolt']);

  const replaced = tree.show(box(), 'plate', {});
  assert.deepEqual(replaced.replaced, ['/0']);
  assert.equal(tree.nodes()[0].name, 'plate');

  tree.show(box(), 'washer', { group: 'bolts' });
  assert.equal(tree.nodes().find((n) => n.name === 'washer')?.path, '/1/1');

  const removed = tree.remove('plate');
  assert.deepEqual(removed.removed, ['/0']);
  assert.deepEqual(removed.moved, [
    { from: '/1', to: '/0' },
    { from: '/1/0', to: '/0/0' },
    { from: '/1/1', to: '/0/1' },
  ]);
});

test('a part shown at several locations is one definition with several instances', () => {
  const tree = new ModelTree();
  const at = [golf.Location.translation(0, 0, 0), golf.Location.translation(20, 0, 0)];
  tree.show(box(), 'bolt', { at });
  assert.deepEqual(tree.instancesOf('bolt'), ['/0/0', '/0/1']);
  const [a, b] = tree.nodes().filter((n) => n.kind === 'instance');
  assert.equal(a.part, 'bolt');
  assert.equal(b.part, 'bolt');
  assert.equal(b.location?.[12], (a.location?.[12] ?? 0) + 20);
});

test('show requests sent together apply in order, and the last one wins', async () => {
  const host = new KernelHost(golf, 'page');
  const first = box();
  const second = golf.Part.cuboid(20, 20, 20);
  const replies = await Promise.all([
    host.handle({ v: 1, id: 1, kind: 'show', payload: { model: 'm', name: 'plate', part: first } }),
    host.handle({
      v: 1,
      id: 2,
      kind: 'show',
      payload: { model: 'm', name: 'plate', part: second },
    }),
  ]);
  assert.deepEqual(
    replies.map((r) => r.id),
    [1, 2],
  );
  assert.equal(host.model('m')?.definition('plate')?.part.revision_id(), second.revision_id());
});

test('failed shows identify the leaf and preserve the previous drawing', () => {
  const tree = new ModelTree();
  const p = box();
  tree.show(p, 'plate', {});
  const old = tree.nodes();
  const far = golf.Location.translation(1e308, 0, 0);
  p.move_by(far);
  assert.throws(() => tree.show(p, 'plate', { at: [far] }), /overflow at \/0\/0/);
  assert.throws(() => tree.show(p, 'new', { at: [far], group: 'g' }), /overflow at \/1\/0\/0/);
  assert.deepEqual(tree.nodes(), old);
  assert.equal(tree.definition('new'), undefined);
  tree.dispose();
});

test('a retained row has its own owner, so released and failed shows leave every row drawable', () => {
  const p = box();
  p.set_product(p.bodies(), new golf.SheetList(), new golf.WireframeList());
  assert.equal(p.product_is_automatic(), false);
  const tree = new ModelTree();
  tree.show(p, 'plate', {});
  const first = tree.definition('plate')?.bodies?.[0];
  assert.ok(first);
  const isolatedFirst = isolate(first);
  assert.equal(isolate(first), isolatedFirst);
  // A move of the whole part keeps the row's revision, so the next show keeps the row.
  p.move_by(golf.Location.translation(4, 0, 0));
  tree.show(p, 'plate', {});
  const second = tree.definition('plate')?.bodies?.[0];
  assert.ok(second);
  assert.equal(second.scope, first.scope);
  assert.notEqual(second.owner, first.owner);
  assert.throws(() => first.owner.debug_record_key().text());
  assert.ok(second.isolated);
  assert.notEqual(second.isolated, isolatedFirst);
  assert.ok(hasMesh(second.owner));
  const owner = second.owner;
  const triangles = () => meshOf(second.part, 0.12, 15, owner).triangles().length;
  assert.equal(triangles(), 36);
  const isolated = isolate(second);
  assert.equal(isolate(second), isolated);
  assert.equal(isolated.product_is_automatic(), false);
  assert.deepEqual(
    isolated
      .product_bodies()
      .to_array()
      .map((body) => body.debug_record_key().text()),
    [owner.debug_record_key().text()],
  );

  const far = golf.Location.translation(1e308, 0, 0);
  p.move_by(far);
  assert.throws(() => tree.show(p, 'plate', { at: [far] }), /overflow at \/0\/0/);
  assert.equal(tree.definition('plate')?.bodies?.[0], second);
  assert.equal(triangles(), 36);
  assert.equal(isolate(second), isolated);
  assert.equal(isolate(second).num_solids(), 1);
  tree.dispose();
});

test('matrix placements accept rounded rotations and reject scale, reflection and perspective', () => {
  const host = new KernelHost(golf, 'page');
  const c = Math.fround(Math.cos(0.7));
  const s = Math.fround(Math.sin(0.7));
  const m = [c, s, 0, 0, -s, c, 0, 0, 0, 0, 1, 0, 1, 2, 3, 1];
  const location = host.locationOf(m);
  assert.deepEqual(Array.from(location.position()), [1, 2, 3]);
  for (const invalid of [
    [10, -1],
    [10, 2],
    [3, 1],
  ]) {
    const changed = [...m];
    changed[invalid[0]] = invalid[1];
    assert.throws(() => host.locationOf(changed), /rigid/);
  }
});

test('showing a matrix preserves the complete displayed basis at either rotation pole', async () => {
  const host = new KernelHost(golf, 'page');
  try {
    for (const y of [-90, 90]) {
      const expected = locationMatrix(golf.Location.rotation(-165, y, -8));
      const reply = await host.handle({
        v: 1,
        kind: 'show',
        id: 1,
        payload: {
          model: 'poles',
          name: 'box',
          part: golf.Part.cuboid(2, 4, 8),
          options: { at: [expected] },
        },
      });
      assert.equal(reply.kind, 'result');
      const actual = host.treeOf('poles').nodes.at(-1)?.partToWorld;
      assert.ok(actual);
      assert.ok(expected.every((value, i) => Math.abs(actual[i] - value) < 1e-12));
    }
  } finally {
    host.close();
  }
});

test('a body keeps its visible instance as its definition gains and loses a sibling', () => {
  const p = box();
  const tree = new ModelTree();
  tree.show(p, 'pair', {});
  const other = golf.Part.cuboid(2, 2, 2, golf.Location.translation(25, 0, 0));
  p.fuse(other);
  const gained = tree.show(p, 'pair', {});
  assert.deepEqual(gained.added, ['/0', '/0/1']);
  assert.deepEqual(gained.moved, [{ from: '/0', to: '/0/0' }]);
  assert.equal(tree.instance('/0'), undefined);
  p.cut(other);
  const lost = tree.show(p, 'pair', {});
  assert.deepEqual(lost.removed, ['/0', '/0/1']);
  assert.deepEqual(lost.moved, [{ from: '/0/0', to: '/0' }]);
  assert.ok(tree.instance('/0'));
  tree.dispose();
});
