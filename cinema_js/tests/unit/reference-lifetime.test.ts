// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { FakeRenderer } from '../../src/api/fake-renderer.ts';
import { type Instance, ownStyles, restoreOwnStyles } from '../../src/api/model.ts';
import { Session } from '../../src/api/session.ts';
import { createViewer } from '../../src/api/viewer.ts';
import { Vec3 } from '../../src/core/vec3.ts';
import { directTransport } from '../../src/kernel/client.ts';
import { createKernel } from '../../src/kernel/kernel.ts';
import { dataModuleLoader } from '../../src/kernel/module-loader.ts';
import { golf } from './golf.ts';
import { asInstance } from './instances.ts';

function setup() {
  const session = new Session(async (s) => {
    s.host = createKernel(golf, 'page', dataModuleLoader);
    return directTransport(s.host);
  }, 'page');
  const make = (renderer = new FakeRenderer()) =>
    createViewer(
      {} as HTMLElement,
      { kernel: 'page', preloadKernel: false },
      { session, port: () => renderer },
    );
  return { session, make };
}

test('hidden attached occurrence refreshes drawing and emits visibility only when effective state changes', async () => {
  const { make } = setup();
  const renderer = new FakeRenderer();
  const viewer = make(renderer);
  try {
    const model = await viewer.show(golf.Part.cuboid(2, 2, 2), 'part', { model: 'owned' });
    const instance = model.children[0];
    const path = instance.path;
    viewer.addReference({
      kind: 'axis',
      model,
      anchor: [0, 0, 0],
      direction: [0, 0, 1],
      on: { path, id: (instance as Instance).faceIds[0] },
    });
    const drawn = () =>
      renderer
        .of('setOverlay')
        .filter(([key]) => key === 'references')
        .at(-1)?.[1] as unknown[] | null;
    const revisions: number[] = [];
    viewer.on('modelvisibilitychange', ({ model: changed, revision }) => {
      assert.equal(changed.name, model.name);
      revisions.push(revision);
    });
    assert.equal(drawn()?.length, 1);
    assert.equal((renderer.of('setReferenceGizmos').at(-1)?.[0] as unknown[]).length, 1);
    instance.hidden = true;
    assert.equal((renderer.of('setReferenceGizmos').at(-1)?.[0] as unknown[]).length, 0);
    assert.equal(viewer.references.length, 1);
    assert.equal(drawn(), null);
    instance.hidden = true;
    assert.equal(revisions.length, 1);
    instance.hidden = false;
    assert.equal(drawn()?.length, 1);
    assert.equal((renderer.of('setReferenceGizmos').at(-1)?.[0] as unknown[]).length, 1);
    model.hidden = true;
    assert.equal(drawn(), null);
    model.hidden = false;
    assert.equal(drawn()?.length, 1);
    model.style({ visible: false });
    assert.equal(drawn(), null);
    model.style({ visible: true });
    assert.equal(drawn()?.length, 1);
    assert.equal(revisions.length, 6);
    assert.ok(revisions.every((n, i) => i === 0 || n > revisions[i - 1]));
  } finally {
    viewer.dispose();
  }
});

test('public reference handles check ownership, emit changes and retain detached data', async () => {
  const { make } = setup();
  const viewer = make();
  const other = make();
  const foreign = setup().make();
  try {
    const model = await viewer.show(golf.Part.cuboid(2, 2, 2), 'part', { model: 'owned' });
    const remote = await foreign.show(golf.Part.cuboid(2, 2, 2), 'part', { model: 'owned' });
    assert.throws(() => viewer.addReference({ kind: 'point', model: remote, at: [0, 0, 0] }), {
      code: 'NotFound',
    });
    assert.throws(() => other.addReference({ kind: 'point', model, at: [0, 0, 0] }), {
      code: 'NotFound',
    });
    const shown = other.add(model);
    const events: string[] = [];
    viewer.on('referencechange', ({ type, target, reference, change }) => {
      assert.equal(type, 'referencechange');
      assert.equal(target, viewer);
      events.push(`${change}:${reference.kind}`);
    });
    const point = viewer.addReference({ kind: 'point', model: shown, at: [1, 2, 3] });
    const data = point.options;
    data.at[0] = 50;
    assert.equal(point.options.at[0], 1);
    assert.equal(Object.isFrozen(viewer.references), true);
    point.set({ at: [1, 2, 3] });
    point.set({ at: [2, 2, 3] });
    await model.remove();
    assert.deepEqual(events, ['add:point', 'update:point', 'remove:point']);
    assert.deepEqual(viewer.references, []);
    assert.equal(point.removed, true);
    assert.equal(point.options.at[0], 2);
    assert.throws(() => point.model.children, { code: 'NotFound' });
    assert.throws(() => point.set({ at: [3, 2, 3] }), { code: 'NotFound' });
    point.remove();
    assert.deepEqual(events, ['add:point', 'update:point', 'remove:point']);
  } finally {
    viewer.dispose();
    other.dispose();
    foreign.dispose();
  }
});

test('a wrapper made before the model exists cannot acquire its later incarnation', async () => {
  const { make } = setup();
  const viewer = make();
  try {
    const absent = viewer.shownModel;
    const model = await viewer.show(golf.Part.cuboid(1, 1, 1), 'part');
    assert.notEqual(absent.tokenValue, model.tokenValue);
    assert.throws(() => absent.style(), { code: 'NotFound' });
    assert.throws(() => viewer.select(absent), { code: 'NotFound' });
  } finally {
    viewer.dispose();
  }
});

test('add and select reject stale or foreign wrappers before mutation', async () => {
  const { make } = setup();
  const a = make();
  const b = make();
  const foreign = setup().make();
  try {
    const model = await a.show(golf.Part.cuboid(3, 4, 5), 'one', { model: 'owned' });
    const node = model.children[0];
    const instance = model.instancesOf('one')[0];
    assert.ok(instance);
    const face = instance.faces(instance.faceIds[0]);
    const savedStyles = ownStyles(face, ['color']);
    const foreignModel = await foreign.show(golf.Part.cuboid(1, 1, 1), 'part', { model: 'owned' });
    assert.throws(() => b.add(foreignModel), { code: 'NotFound' });
    assert.throws(() => b.add(foreign.shown), { code: 'NotFound' });
    assert.throws(() => b.select(model), { code: 'NotFound' });
    assert.deepEqual(b.models, []);
    assert.deepEqual(b.selection, []);
    assert.throws(() => a.select([model, foreignModel]), { code: 'NotFound' });
    assert.deepEqual(a.selection, []);
    const shared = b.add(model);
    assert.equal(b.resolveOwner(model), b.resolveOwner('owned'));
    assert.equal(b.resolveOwner(shared), b.resolveOwner('owned'));
    assert.throws(() => b.resolveOwner({ name: 'owned' } as typeof model), {
      code: 'InvalidValue',
    });
    assert.throws(() => b.resolveOwner(foreignModel), { code: 'NotFound' });
    b.select([model, node, instance, face]);
    assert.equal(b.selection.length, 3);
    await shared.remove();
    assert.throws(() => b.add(model), { code: 'NotFound' });
    assert.throws(() => b.resolveOwner(model), { code: 'NotFound' });
    assert.throws(() => a.select(face), { code: 'NotFound' });
    assert.deepEqual(a.selection, []);
    assert.deepEqual(b.selection, []);
    const replacement = await a.show(golf.Part.cuboid(1, 1, 1), 'two', { model: 'owned' });
    for (const target of [model, node, instance, face])
      assert.throws(() => a.select(target), { code: 'NotFound' });
    assert.throws(() => a.resolveOwner(model), { code: 'NotFound' });
    assert.notEqual(a.resolveOwner(replacement), model.tokenValue);
    assert.throws(() => model.hidden, { code: 'NotFound' });
    assert.throws(() => (model.hidden = true), { code: 'NotFound' });
    assert.throws(() => model.bounds(), { code: 'NotFound' });
    assert.throws(() => model.find('two'), { code: 'NotFound' });
    assert.throws(() => model.remove(), { code: 'NotFound' });
    assert.throws(() => node.name, { code: 'NotFound' });
    assert.throws(() => (node.hidden = true), { code: 'NotFound' });
    assert.throws(() => node.shown, { code: 'NotFound' });
    assert.throws(() => node.traverse(() => {}), { code: 'NotFound' });
    assert.throws(() => node.style(), { code: 'NotFound' });
    assert.throws(() => instance.faceIds, { code: 'NotFound' });
    assert.throws(() => instance.bounds(), { code: 'NotFound' });
    assert.throws(() => face.ids, { code: 'NotFound' });
    assert.throws(() => face.style({ color: 'red' }), { code: 'NotFound' });
    assert.throws(() => ownStyles(face, ['color']), { code: 'NotFound' });
    assert.throws(() => restoreOwnStyles(savedStyles), { code: 'NotFound' });
    assert.equal(replacement.name, model.name);
  } finally {
    a.dispose();
    b.dispose();
    foreign.dispose();
  }
});

test('a throwing change listener cannot leave another viewer showing a removed owner', async () => {
  const { session, make } = setup();
  const a = make();
  const b = make();
  try {
    const model = await a.show(golf.Part.cuboid(1, 1, 1), 'part', { model: 'shared' });
    b.add(model);
    a.on('change', () => {
      throw new Error('listener failed');
    });
    let notified = 0;
    b.on('change', () => {
      notified += 1;
    });
    await assert.rejects(model.remove(), /listener failed/);
    assert.equal(notified, 1);
    assert.equal(session.models.has(model.name), false);
    assert.deepEqual(a.models, []);
    assert.deepEqual(b.models, []);
  } finally {
    a.dispose();
    b.dispose();
  }
});

test('inspect rejects stale and foreign instances and selections before dispatch', async () => {
  const { make } = setup();
  const viewer = make();
  const foreign = setup().make();
  try {
    const model = await viewer.show(golf.Part.cuboid(2, 2, 2), 'part', { model: 'owned' });
    const old = asInstance(model.children[0]);
    const selection = old.faces(old.faceIds[0]);
    const remote = await foreign.show(golf.Part.cuboid(2, 2, 2), 'part', { model: 'owned' });
    assert.throws(() => viewer.inspect(asInstance(remote.children[0])), { code: 'NotFound' });
    await model.remove();
    await viewer.show(golf.Part.cuboid(2, 2, 2), 'part', { model: 'owned' });
    assert.throws(() => viewer.inspect(old), { code: 'NotFound' });
    assert.throws(() => viewer.inspect(asInstance(viewer.models[0].children[0]), selection), {
      code: 'NotFound',
    });
  } finally {
    viewer.dispose();
    foreign.dispose();
  }
});

test('inspect rechecks ownership after waiting for transfer reads', async () => {
  const { session, make } = setup();
  const viewer = make();
  try {
    const bytes = golf.export_transfer(
      new golf.Group('root').with_part(golf.Part.cuboid(1, 1, 1)),
      0.1,
      15,
    );
    const model = await viewer.load(bytes);
    let release!: () => void;
    const wait = new Promise<void>((resolve) => {
      release = resolve;
    });
    const transfer = session.transfers.get(model.name);
    assert.ok(transfer);
    transfer.read = wait;
    const inspection = viewer.inspect(asInstance(model.children[0]));
    session.remove(model.name, model.tokenValue);
    release();
    await assert.rejects(inspection, { code: 'NotFound' });
  } finally {
    viewer.dispose();
  }
});

test('Booleans reject stale and foreign instances before dispatch and after transfer waits', async () => {
  const { session, make } = setup();
  const viewer = make();
  const foreign = setup().make();
  try {
    const model = await viewer.show(golf.Part.cuboid(2, 2, 2), 'part', { model: 'owned' });
    const old = asInstance(model.children[0]);
    const remote = await foreign.show(golf.Part.cuboid(2, 2, 2), 'part', { model: 'owned' });
    await assert.rejects(viewer.intersection(old, asInstance(remote.children[0])), {
      code: 'NotFound',
    });
    await model.remove();
    const replacement = await viewer.show(golf.Part.cuboid(2, 2, 2), 'part', { model: 'owned' });
    await assert.rejects(
      viewer.difference(old, asInstance(replacement.children[0]), { name: 'stale-cut' }),
      {
        code: 'NotFound',
      },
    );
    const bytes = golf.export_transfer(
      new golf.Group('root').with_part(golf.Part.cuboid(1, 1, 1)),
      0.1,
      15,
    );
    const transfer = await viewer.load(bytes);
    let release!: () => void;
    const wait = new Promise<void>((resolve) => {
      release = resolve;
    });
    const pendingTransfer = session.transfers.get(transfer.name);
    assert.ok(pendingTransfer);
    pendingTransfer.read = wait;
    const intersection = viewer.intersection(
      asInstance(replacement.children[0]),
      asInstance(transfer.children[0]),
    );
    session.remove(transfer.name, transfer.tokenValue);
    release();
    await assert.rejects(intersection, { code: 'NotFound' });
  } finally {
    viewer.dispose();
    foreign.dispose();
  }
});

test('throwing removal listeners cannot interrupt either viewer cleanup or change', async () => {
  for (const event of ['referencechange', 'selectionchange'] as const) {
    const { session, make } = setup();
    const a = make();
    const b = make();
    try {
      const model = await a.show(golf.Part.cuboid(1, 1, 1), 'part', { model: 'shared' });
      b.add(model);
      for (const viewer of [a, b]) {
        viewer.select(model);
        viewer.addReference({ kind: 'point', model, at: [0, 0, 0] });
      }
      let changes = 0;
      a.on('change', () => {
        changes += 1;
      });
      b.on('change', () => {
        changes += 1;
      });
      a.on(event, () => {
        throw new Error(`${event} failed`);
      });
      await assert.rejects(model.remove(), new RegExp(`${event} failed`));
      assert.equal(session.models.has(model.name), false);
      assert.equal(changes, 2);
      for (const viewer of [a, b]) {
        assert.equal(viewer.models.length, 0);
        assert.equal(viewer.references.length, 0);
        assert.equal(viewer.selection.length, 0);
      }
    } finally {
      a.dispose();
      b.dispose();
    }
  }
});

test('removal callbacks see no current owner or uncleaned peer and cannot add a reference', async () => {
  const { session, make } = setup();
  const a = make();
  const b = make();
  try {
    const model = await a.show(golf.Part.cuboid(1, 1, 1), 'part', { model: 'shared' });
    b.add(model);
    for (const viewer of [a, b]) viewer.addReference({ kind: 'point', model, at: [0, 0, 0] });
    let notifications = 0;
    const check = () => {
      notifications += 1;
      assert.equal(session.models.has(model.name), false);
      assert.equal(a.references.length, 0);
      assert.equal(b.references.length, 0);
      assert.equal(a.models.length, 0);
      assert.equal(b.models.length, 0);
      assert.throws(() => a.resolveOwner(model.name), { code: 'NotFound' });
      assert.throws(() => a.addReference({ kind: 'point', model: model.name, at: [0, 0, 0] }), {
        code: 'NotFound',
      });
      assert.throws(() => b.add(model), { code: 'NotFound' });
    };
    a.on('referencechange', ({ change }) => {
      if (change === 'remove') check();
    });
    a.on('change', check);
    await model.remove();
    assert.equal(notifications, 2);
    assert.equal(a.references.length, 0);
  } finally {
    a.dispose();
    b.dispose();
  }
});

test('failed model edits preserve owner tokens and emit no removals', async () => {
  const { session, make } = setup();
  const a = make();
  const b = make();
  try {
    const model = await a.show(golf.Part.cuboid(2, 2, 2), 'part', { model: 'stable' });
    b.add(model);
    const owner = session.models.get(model.name)?.owner;
    let changes = 0;
    for (const viewer of [a, b])
      viewer.on('change', () => {
        changes += 1;
      });
    const client = session.client;
    const request = client.request.bind(client);
    client.request = async () => {
      throw new Error('drop failed');
    };
    try {
      await assert.rejects(model.remove(), /drop failed/);
    } finally {
      client.request = request;
    }
    assert.equal(changes, 0);
    assert.equal(session.models.get(model.name)?.owner, owner);
    assert.equal(a.models.length, 1);
    assert.equal(b.models.length, 1);
    assert.doesNotThrow(() => b.select(model));
  } finally {
    a.dispose();
    b.dispose();
  }
});

test('transfer-only removal notifies both without starting the kernel', async () => {
  const { session, make } = setup();
  const a = make();
  const b = make();
  try {
    const transfer = golf.export_transfer(
      new golf.Group('root').with_part(golf.Part.cuboid(2, 2, 2)),
      0.1,
      15,
    );
    const model = await a.load(transfer);
    b.add(model);
    a.select(model);
    b.select(b.models[0]);
    for (const viewer of [a, b])
      viewer.addReference({
        kind: 'point',
        model: model.name,
        group: 'orange',
        at: new Vec3(0, 0, 0),
      });
    const seen: string[] = [];
    for (const [viewer, label] of [
      [a, 'a'],
      [b, 'b'],
    ] as const)
      viewer.on('change', () => {
        assert.deepEqual(viewer.selection, []);
        assert.deepEqual(viewer.references, []);
        assert.deepEqual(viewer.models, []);
        seen.push(label);
      });
    await model.remove();
    assert.deepEqual(seen, ['a', 'b']);
    assert.equal(session.host, undefined);
    assert.throws(() => b.add(model), { code: 'NotFound' });
    const replacement = await b.load(transfer);
    assert.equal(replacement.name, model.name);
    assert.notEqual(replacement.tokenValue, model.tokenValue);
    assert.throws(() => b.select(model), { code: 'NotFound' });
  } finally {
    a.dispose();
    b.dispose();
  }
});

test('worker loss removes all models and reports lost after a listener fails', async () => {
  const { session, make } = setup();
  const a = make();
  const b = make();
  try {
    const first = await a.show(golf.Part.cuboid(1, 1, 1), 'one', { model: 'first' });
    const second = await a.show(golf.Part.cuboid(1, 1, 1), 'two', { model: 'second' });
    b.add(first);
    b.add(second);
    a.addReference({ kind: 'point', model: first, at: [0, 0, 0] });
    const seen: string[] = [];
    session.listen((event) => {
      if (event.kind === 'lost') {
        seen.push('lost');
        throw new Error('lost failed');
      }
    });
    session.listen((event) => {
      if (event.kind === 'lost') seen.push('second lost');
    });
    a.on('referencechange', ({ change }) => {
      if (change === 'remove') throw new Error('reference failed');
    });
    b.on('change', ({ model }) => seen.push(model.name));
    assert.throws(
      () => (session.client as unknown as { lose(reason: string): void }).lose('test'),
      /reference failed/,
    );
    assert.deepEqual(seen, ['first', 'second', 'lost', 'second lost']);
    assert.equal(session.host, undefined);
    assert.equal(session.models.size, 0);
    assert.equal(a.models.length, 0);
    assert.equal(b.models.length, 0);
    assert.equal(a.references.length, 0);
  } finally {
    a.dispose();
    b.dispose();
  }
});

test('rebuild delivers tree and geometry to all viewers after reference listeners fail', async () => {
  for (const kind of ['tree', 'changes'] as const) {
    const { session, make } = setup();
    const a = make();
    const b = make();
    try {
      const model = await a.show(golf.Part.cuboid(2, 2, 2), 'part', { model: 'shared' });
      b.add(model);
      for (const viewer of [a, b]) viewer.addReference({ kind: 'point', model, at: [0, 0, 0] });
      const seen: string[] = [];
      a.on('referencechange', ({ change }) => {
        if (change === 'remove') throw new Error('rebuild failed');
      });
      a.on('referencechange', ({ change }) => {
        if (change === 'remove') seen.push('local reference');
      });
      b.on('referencechange', ({ change }) => {
        if (change === 'remove') seen.push('reference');
      });
      session.listen((event) => {
        if (event.kind === kind) seen.push(kind);
      });
      if (kind === 'tree') {
        const state = session.models.get(model.name);
        assert.ok(state);
        const nodes = state.nodes;
        assert.throws(
          () => session.accept({ v: 1, kind, payload: { model: model.name, nodes } }),
          /rebuild failed/,
        );
      } else {
        const state = session.models.get(model.name);
        assert.ok(state);
        const part = state.bodies.keys().next().value;
        assert.ok(part);
        const change = session.wholeChange(model.name, part);
        assert.ok(change);
        assert.throws(() => session.accept({ v: 1, kind, payload: change }), /rebuild failed/);
      }
      assert.deepEqual(seen, ['local reference', 'reference', kind]);
      assert.equal(a.references.length, 0);
      assert.equal(b.references.length, 0);
      assert.equal(b.models.length, 1);
    } finally {
      a.dispose();
      b.dispose();
    }
  }
});

test('worker loss invalidates both viewers but retains transfer-only models', async () => {
  const { session, make } = setup();
  const a = make();
  const b = make();
  try {
    const kernelModel = await a.show(golf.Part.cuboid(2, 2, 2), 'part', { model: 'kernel' });
    b.add(kernelModel);
    const transfer = await a.load(
      golf.export_transfer(new golf.Group('root').with_part(golf.Part.cuboid(1, 1, 1)), 0.1, 15),
    );
    b.add(transfer);
    await a.inspect(asInstance(transfer.children[0]));
    assert.equal(session.transfers.has(transfer.name), true);
    const seen: string[] = [];
    for (const [viewer, label] of [
      [a, 'a'],
      [b, 'b'],
    ] as const)
      viewer.on('change', () => {
        assert.deepEqual(
          viewer.models.map((m) => m.name),
          [transfer.name],
        );
        seen.push(label);
      });
    (session.client as unknown as { lose(reason: string): void }).lose('test failure');
    assert.deepEqual(seen, ['a', 'b']);
    assert.throws(() => kernelModel.bounds(), { code: 'NotFound' });
    assert.ok(transfer.children.length);
  } finally {
    a.dispose();
    b.dispose();
  }
});

test('removal through another viewer notifies both before change', async () => {
  const { make } = setup();
  const a = make();
  const b = make();
  try {
    const model = await a.show(golf.Part.cuboid(2, 2, 2), 'part', { model: 'shared' });
    b.add(model);
    a.select(model);
    b.select(b.models[0]);
    for (const viewer of [a, b])
      viewer.addReference({
        kind: 'point',
        model: model.name,
        group: 'orange',
        at: new Vec3(0, 0, 0),
      });
    let count = 0;
    for (const viewer of [a, b])
      viewer.on('change', () => {
        count += 1;
        assert.deepEqual(viewer.models, []);
        assert.deepEqual(viewer.selection, []);
        assert.deepEqual(viewer.references, []);
      });
    await b.models[0].remove();
    assert.equal(count, 2);
  } finally {
    a.dispose();
    b.dispose();
  }
});
