// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The stage's follower: the Follow agent toggle and how it draws a part's change.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { openFeed } from '../../examples/golf-feed.js';
import * as history from '../../examples/history.js';
import { FakeRenderer } from '../../src/api/fake-renderer.ts';
import { type Instance, ownStyles, restoreOwnStyles, type Selection } from '../../src/api/model.ts';
import type { InstanceStyle } from '../../src/api/port.ts';
import { Session } from '../../src/api/session.ts';
import { createViewer } from '../../src/api/viewer.ts';
import { directTransport } from '../../src/kernel/client.ts';
import { createKernel } from '../../src/kernel/kernel.ts';
import { dataModuleLoader } from '../../src/kernel/module-loader.ts';
import { decode } from '../../src/transfer/msgpack.ts';
import { TRANSFER_VERSION } from '../../src/transfer/read.ts';
import { golf } from './golf.ts';
import { moduleUrl } from './module-url.ts';

// Provide Cinema JS helpers so createFollow runs directly in Node unit tests.
(globalThis as Record<string, unknown>).__followTestDeps = {
  ownStyles,
  restoreOwnStyles,
  applyRender: () => ({ clear: () => {}, visible: [], camera: () => undefined }),
  endMove: () => {},
  moveCamera: async (_v: unknown, fn: () => void) => fn(),
  focusSteps: () => ({ shown: null, removed: new Map(), latest: undefined }),
  QUERY_TOOLS: ['features', 'validate', 'contacts'],
  RUN_TOOLS: ['build', 'analyse'],
  runTarget: (a: { result?: { artifact?: string }; arguments?: { entry?: string } }) =>
    a?.result?.artifact ?? a?.arguments?.entry,
  targetTrees: () => ({ connected: () => true }),
  captureScan: async () => {},
  inspectScan: async () => {},
  pulse: () => () => {},
  renderView: () => undefined,
  renderCamera: () => undefined,
};

// follow.js with its browser-only relative imports bound to test helpers.
const source =
  `const { ownStyles, restoreOwnStyles, applyRender, endMove, moveCamera, focusSteps, QUERY_TOOLS, RUN_TOOLS, runTarget, targetTrees, captureScan, inspectScan, pulse, renderView: firstView, renderCamera } = globalThis.__followTestDeps;\n` +
  readFileSync(new URL('../../examples/follow.js', import.meta.url), 'utf8').replace(
    /^import \{[^}]*\} from '\.\/[a-z-]+\.js';\n/gm,
    '',
  );
const follow = await import(moduleUrl(source, 'follow.js'));

test('following stays on until the user turns it off, and on again only by the toggle', () => {
  const changes: string[] = [];
  const attention = follow.createAttention({ onChange: (s: string) => changes.push(s) });
  assert.equal(attention.state, 'following', 'a page follows the agent from the start');
  assert.equal('input' in attention, false, 'no other input changes it');
  attention.hold();
  attention.release();
  assert.equal(attention.state, 'following', 'a drag or a click on the view does not stop it');
  attention.toggle();
  assert.equal(attention.state, 'off');
  attention.hold();
  attention.release();
  assert.equal(attention.state, 'off', 'it stays off with no time limit');
  attention.toggle();
  assert.equal(attention.state, 'following');
  assert.deepEqual(changes, ['off', 'following']);
  assert.equal('follow' in attention || 'stop' in attention, false, 'only the toggle changes it');
});

test('a part pulses as being built unless an unchanged input gave it', () => {
  assert.equal(follow.partBuilt({ activity: 4, part: 'cart.frame' }), true, 'the script made it');
  assert.equal(
    follow.partBuilt({ activity: 4, part: 'cart.wheel_1', input: 'wheel' }),
    false,
    'an input whose saved model the last build used gave it as it was',
  );
});

test('parts match by path, name or a unique last segment', () => {
  const items = [
    { name: 'web', groups: ['frame'] },
    { name: 'web', groups: ['gantry'] },
    { name: 'rail', groups: ['frame', 'left'] },
  ];
  assert.equal(follow.matchPart(items, 'gantry.web'), 1);
  assert.equal(follow.matchPart(items, 'web'), 0);
  assert.equal(follow.matchPart(items, 'left.rail'), 2);
  assert.equal(follow.matchPart(items, 'other.web'), -1, 'two parts share the name');
  assert.equal(follow.matchPart(items, 'bolt'), -1);
  // A path that ends with an item's path, as golf live names a part of a larger assembly.
  assert.equal(follow.matchPart(items, 'machine.left.rail'), 2);
  assert.equal(follow.matchPart([{ name: 'rail', groups: ['frame', 'left'] }], 'left.rail'), 0);
});

test('one matcher matches many parts as matchPart does, reading the items once', () => {
  const items = [
    { name: 'web', groups: ['frame'] },
    { name: 'web', groups: ['gantry'] },
    { name: 'rail', groups: ['frame', 'left'] },
  ];
  const match = follow.partMatcher(items);
  for (const part of ['gantry.web', 'web', 'left.rail', 'other.web', 'bolt', 'machine.left.rail'])
    assert.equal(match(part), follow.matchPart(items, part), part);
  // 400 parts, each matched by its path: one pass over the items, not one a part.
  const many = Array.from({ length: 400 }, (_, i) => ({ name: `p${i}`, groups: ['a', `g${i}`] }));
  let reads = 0;
  const counted = many.map((item) => ({
    get name() {
      reads += 1;
      return item.name;
    },
    groups: item.groups,
  }));
  const find = follow.partMatcher(counted);
  for (let i = 0; i < many.length; i++) assert.equal(find(`a.g${i}.p${i}`), i);
  assert.ok(reads <= 4 * many.length, `the items were read ${reads} times`);
});

test('a change draws added material green, removed red, kept faint, and hides before', async () => {
  const { ADDED_COLOR, REMOVED_COLOR } = await import('../../src/api/revisions.ts');
  assert.equal(follow.ADDED_COLOUR, ADDED_COLOR);
  assert.equal(follow.REMOVED_COLOUR, REMOVED_COLOR);
  assert.ok(follow.UNCHANGED_OPACITY <= 0.25, 'kept material is mostly see-through');
  assert.ok(follow.REMOVED_OPACITY > follow.UNCHANGED_OPACITY);
  assert.ok(follow.REMOVED_OPACITY < 1, 'what is behind removed material shows');
  assert.equal(follow.changeRole('before'), 'before');
  assert.equal(follow.changeRole('before_2'), 'before');
  assert.equal(follow.changeRole('kept[0]'), 'kept');
  assert.equal(follow.changeRole('kept[0]_2'), 'kept');
  assert.equal(follow.changeRole('added[12]'), 'added');
  assert.equal(follow.changeRole('added[12]_3'), 'added');
  assert.equal(follow.changeRole('removed[1]'), 'removed');
  assert.equal(follow.changeRole('removed[1]_2'), 'removed');
  assert.equal(follow.changeRole('plate'), undefined);
  assert.equal(follow.changeRole('added[x]'), undefined);
});

/** A viewer in the page's kernel that draws on the fake renderer. */
function fakeViewer() {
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
  /** The last styles drawn for an instance of `model`. */
  const last = (model: string, path: string) =>
    renderer
      .of('setStyles')
      .filter((c) => c[0] === model)
      .flatMap((c) => c[2] as InstanceStyle[])
      .filter((r) => r.path === path)
      .at(-1);
  return { viewer, renderer, last };
}

test('a hole in a plate draws the removed cylinder red, the plate faint and the shared faces not at all', async () => {
  const { viewer, last } = fakeViewer();
  try {
    // The change transfer golf live writes for a plate that gained a hole: the plate it kept, with
    // the hole, and the cylinder it removed.
    const plate = golf.Part.cuboid(40, 40, 5);
    const pin = golf.Part.cylinder(4, 5);
    const before = plate.fork();
    before.set_name('before');
    const kept = plate.fork();
    kept.cut(pin);
    kept.set_name('kept[0]');
    const removed = pin.fork();
    removed.set_name('removed[0]');
    // golf live hides the removed cylinder's side face, which lies on the wall of the hole.
    const wall = [removed.faces().to_array()[0].debug_record_key().text()];
    const change = await viewer.load(
      golf.export_transfer(
        new golf.Group('').with_part(before).with_part(kept).with_part(removed),
        0.1,
        15,
      ),
    );
    const [beforePath, keptPath, removedPath] = [
      change.find('before'),
      change.find('kept[0]'),
      change.find('removed[0]'),
    ].map((item) => (item as Instance).path);
    const record = { change: 'changed', hidden: { 'removed[0]': wall } };
    follow.drawChange(change, record);
    await Promise.resolve();
    const beforeStyle = last(change.name, beforePath);
    const keptStyle = last(change.name, keptPath);
    const removedStyle = last(change.name, removedPath);
    assert.ok(beforeStyle && keptStyle && removedStyle);
    assert.equal(beforeStyle.face.visible, false, 'before is hidden in the static change view');
    assert.equal(beforeStyle.pickable, false);
    assert.equal(keptStyle.face.opacity, follow.UNCHANGED_OPACITY);
    assert.equal(keptStyle.pickable, false, 'the change takes no clicks');
    assert.equal(removedStyle.face.color, follow.REMOVED_COLOUR);
    assert.equal(removedStyle.face.opacity, follow.REMOVED_OPACITY);
    assert.equal(removedStyle.pickable, false);
    const hidden = removedStyle.faces
      .filter((face) => face.style.visible === false)
      .map((face) => face.id);
    assert.deepEqual(hidden.sort(), [...wall].sort(), 'the faces on the plate are not drawn twice');
    // Faces the record names that the part does not have change nothing.
    follow.drawChange(change, { change: 'changed', hidden: { 'kept[0]': ['Face(999v9)'] } });
    await Promise.resolve();
    assert.ok(last(change.name, keptPath)?.faces.every((face) => face.style.visible !== false));
  } finally {
    viewer.dispose();
  }
});

test('a change drawn over a saved part leaves its clicks to the saved part', async () => {
  const { viewer, renderer, last } = fakeViewer();
  try {
    const plate = golf.Part.cuboid(10, 10, 10);
    await viewer.show(plate, 'plate');
    const saved = viewer.shown.find('plate') as Instance;
    const kept = plate.fork();
    kept.set_name('kept[0]');
    const change = await viewer.load(
      golf.export_transfer(new golf.Group('').with_part(kept), 0.1, 15),
    );
    follow.drawChange(change, { change: 'changed' });
    // What the follower does to the saved part the change covers.
    saved.style({ visible: false, pickable: 'hidden' });
    await Promise.resolve();
    assert.equal(last(saved.model.name, saved.path)?.pickable, 'hidden');
    renderer.send({ type: 'click', x: 200, y: 150, clientX: 200, clientY: 150 });
    const picked = viewer.selection[0] as Selection;
    assert.ok(picked, 'the click selected something');
    assert.equal(picked.instance.model.name, saved.model.name, 'the click reached the saved part');
    assert.equal(picked.instance.path, saved.path);
    // A hidden part that does not take clicks lets them through to nothing.
    viewer.select([]);
    saved.style({ pickable: false });
    await Promise.resolve();
    renderer.send({ type: 'click', x: 200, y: 150, clientX: 200, clientY: 150 });
    assert.deepEqual(viewer.selection, []);
    assert.throws(() => saved.style({ pickable: 'shown' as never }), /pickable/);
  } finally {
    viewer.dispose();
  }
});

test('a moved part leaves a dashed outline that takes no clicks at its old place', async () => {
  const { viewer, last } = fakeViewer();
  try {
    const part = golf.Part.cuboid(4, 4, 4);
    part.set_name('kept[0]');
    const old = await viewer.load(
      golf.export_transfer(new golf.Group('').with_part(part), 0.1, 15),
    );
    follow.drawOldPlace(old);
    await Promise.resolve();
    const style = last(old.name, (old.find('kept[0]') as Instance).path);
    assert.equal(style?.face.surface, 'wireframe');
    assert.equal(style?.pickable, false);
  } finally {
    viewer.dispose();
  }
});

test('a query colours its faces in the blue of the inspect scan, whatever its tool', async () => {
  const scan = await import(new URL('../../src/render/scan.ts', import.meta.url).href);
  assert.equal(follow.QUERY_COLOUR, scan.INSPECT_COLOR);
});

test('recorded queries play one at a time, skip to the newest in a burst, and wait for captures', async () => {
  const played: number[] = [];
  const finish: Array<() => void> = [];
  let active = 0;
  let most = 0;
  let capture: Promise<void> | undefined;
  const queue = follow.createQueryQueue({
    play: (item: number) =>
      new Promise<void>((resolve) => {
        played.push(item);
        active += 1;
        most = Math.max(most, active);
        finish.push(() => {
          active -= 1;
          resolve();
        });
      }),
    ready: () => capture,
    stale: (item: number) => item === 99,
  });
  const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
  const next = async () => {
    await settle();
    finish.shift()?.();
    await settle();
  };

  void queue.push(1);
  await settle();
  assert.deepEqual(played, [1], 'the first query plays at once');
  void queue.push(2);
  void queue.push(3);
  assert.equal(queue.waiting, 2);
  await next();
  assert.deepEqual(played, [1, 2], 'the next waits for the one playing');
  for (const item of [4, 5, 6]) void queue.push(item);
  assert.equal(queue.waiting, 1, 'more than three waiting: only the newest is kept');
  await next();
  await next();
  assert.deepEqual(played, [1, 2, 6]);
  await next();
  assert.equal(queue.playing, false);

  let endCapture = () => {};
  capture = new Promise<void>((resolve) => {
    endCapture = resolve;
  });
  void queue.push(7);
  await settle();
  assert.deepEqual(played, [1, 2, 6], 'no query plays while a capture scan runs');
  endCapture();
  await settle();
  assert.deepEqual(played, [1, 2, 6, 7]);
  capture = undefined;
  void queue.push(99);
  await next();
  assert.deepEqual(played, [1, 2, 6, 7], 'a query of a run that finished long ago is skipped');
  assert.equal(most, 1);
  queue.dispose();
});

test('an agent move waits while a pointer is held on the view, until it is released', async () => {
  const attention = follow.createAttention();
  let moved = false;
  await attention.released();
  attention.hold();
  const waiting = attention.released().then(() => {
    moved = true;
  });
  await new Promise((resolve) => setTimeout(resolve, 10));
  assert.equal(moved, false, 'no move while the pointer is down');
  assert.equal(attention.held, true);
  attention.hold();
  attention.release();
  await waiting;
  assert.equal(moved, true, 'the move goes on once the pointer is up');
  assert.equal(attention.held, false);
  attention.release();
  assert.equal(attention.state, 'following', 'a release with nothing held changes nothing');
  attention.hold();
  const disposed = attention.released();
  attention.dispose();
  await disposed;
});

test('a held pointer delays only the camera move, and only the latest move plays', async () => {
  const attention = follow.createAttention();
  let allowed = true;
  const moves = follow.createAgentMoves({ attention, allowed: () => allowed });
  const moved: string[] = [];
  const move = (name: string) => () => {
    moved.push(name);
    return Promise.resolve(name);
  };
  const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

  assert.equal(await moves.start(move('free')), 'free', 'with nothing held the move plays at once');
  attention.hold();
  // The presentation goes on: `start` returns at once, with no promise to wait for.
  assert.equal(moves.start(move('first')), undefined);
  assert.equal(moves.start(move('second')), undefined);
  await settle();
  assert.deepEqual(moved, ['free'], 'no move while the pointer is down');
  attention.release();
  await settle();
  assert.deepEqual(moved, ['free', 'second'], 'once it is up, only the latest move plays');

  attention.hold();
  moves.start(move('kept'));
  moves.skip();
  attention.release();
  await settle();
  assert.deepEqual(moved, ['free', 'second'], 'a later view that keeps the camera drops the move');

  attention.hold();
  moves.start(move('off'));
  allowed = false;
  attention.release();
  await settle();
  assert.deepEqual(moved, ['free', 'second'], 'no move once following is off');
});

/** A rigid location by columns: XYZ turns in degrees (as Cinema JS takes them), then a move. */
function location(rotation: number[], position: number[]) {
  const [a, b, c] = rotation.map((d) => (d * Math.PI) / 180);
  const [ca, sa, cb, sb, cc, sc] = [a, a, b, b, c, c].map((v, i) =>
    i % 2 ? Math.sin(v) : Math.cos(v),
  );
  return [
    cb * cc,
    ca * sc + sa * sb * cc,
    sa * sc - ca * sb * cc,
    0,
    -cb * sc,
    ca * cc - sa * sb * sc,
    sa * cc + ca * sb * sc,
    0,
    sb,
    -sa * cb,
    ca * cb,
    0,
    ...position,
    1,
  ];
}
const close = (a: number[], b: number[]) =>
  assert.ok(
    a.every((v, i) => Math.abs(v - b[i]) < 1e-9),
    `${a} is not ${b}`,
  );

test('a part location becomes the position and rotation styles that place the part', () => {
  const identity = follow.placement(undefined);
  close(identity.position, [0, 0, 0]);
  close(identity.rotation, [0, 0, 0]);
  for (const bad of [[1, 2, 3], 'location', Array(16).fill(Number.NaN)])
    assert.deepEqual(follow.partLocation(bad), follow.partLocation(undefined));
  for (const [rotation, position] of [
    [
      [30, -20, 75],
      [10, 20, 30],
    ],
    [
      [0, 0, 90],
      [0, 60, 0],
    ],
    [
      [-120, 45, 170],
      [-5, 0, 2.5],
    ],
  ]) {
    const placed = follow.placement(location(rotation, position));
    close(placed.position, position);
    close(placed.rotation, rotation);
  }
  // A quarter turn about Y: only X and Z together are known; the styles give the same location.
  const turned = location([20, 90, 35], [1, 2, 3]);
  const placed = follow.placement(turned);
  close(location(placed.rotation, placed.position), turned);
  close(follow.placePoint(location([0, 0, 90], [0, 60, 0]), [1, 0, 0]), [0, 61, 0]);
});

test('a page shows the parts of a snapshot or replayed records once the feed is live', () => {
  const part = (index: number) => ({
    activity: 0,
    target: 'frame',
    part: `p${index}`,
    index,
  });
  const feed = { state: { parts_shown: [part(0)] }, status: { kind: 'catching-up' } };
  const replay = follow.createPartReplay();
  assert.deepEqual(replay.change({ type: 'snapshot', replay: true }, feed), []);
  assert.equal(replay.pending, true);
  assert.deepEqual(replay.change({ type: 'status' }, feed), [], 'the feed is not live yet');
  feed.status.kind = 'live';
  assert.deepEqual(replay.change({ type: 'activity_updated', replay: true }, feed), []);
  assert.deepEqual(replay.change({ type: 'status' }, feed), [part(0)]);
  assert.deepEqual(replay.change({ type: 'status' }, feed), [], 'the parts show once');
  // A snapshot that is not replayed shows its parts at once when the feed is live.
  feed.state.parts_shown = [part(1)];
  assert.deepEqual(replay.change({ type: 'snapshot' }, feed), [part(1)]);
  // Replayed records wait for the first change that is not replayed.
  feed.state.parts_shown = [part(1), part(2)];
  assert.deepEqual(replay.change({ type: 'part_shown', replay: true }, feed), []);
  assert.deepEqual(replay.change({ type: 'status' }, feed), [part(1), part(2)]);
  // A snapshot with no parts, or a new generation, has nothing to show.
  feed.state.parts_shown = [];
  assert.deepEqual(replay.change({ type: 'snapshot', replay: true }, feed), []);
  assert.equal(replay.pending, false);
  assert.equal(follow.createPartReplay(true).pending, true);
});

test('hiding the page ends the running move or scan, and the work goes on without it', async () => {
  const document = new EventTarget() as EventTarget & { hidden: boolean };
  document.hidden = false;
  let ended = 0;
  const never = new Promise(() => {});
  const waiting = follow.whileShown(never, { document, end: () => ended++ });
  document.dispatchEvent(new Event('visibilitychange'));
  assert.equal(ended, 0, 'a page shown again ends nothing');
  document.hidden = true;
  document.dispatchEvent(new Event('visibilitychange'));
  await waiting;
  assert.equal(ended, 1);
  document.dispatchEvent(new Event('visibilitychange'));
  assert.equal(ended, 1, 'it ends once');
  // Work that ends first gives its value and ends nothing on a later hide.
  document.hidden = false;
  assert.equal(await follow.whileShown(Promise.resolve(3), { document, end: () => ended++ }), 3);
  document.hidden = true;
  document.dispatchEvent(new Event('visibilitychange'));
  assert.equal(ended, 1);
  assert.equal(follow.whileShown(undefined, { document }), undefined);
});

test('work started while the page is hidden ends at once', async () => {
  const document = new EventTarget() as EventTarget & { hidden: boolean };
  document.hidden = true;
  let ended = 0;
  await follow.whileShown(new Promise(() => {}), { document, end: () => ended++ });
  assert.equal(ended, 1, 'the move or scan is ended, not left to run when the page shows');
  // Work that fails later does not leave a rejection nobody handles.
  await follow.whileShown(Promise.reject(new Error('stopped')), { document, end: () => ended++ });
  assert.equal(ended, 2);
  document.hidden = false;
  document.dispatchEvent(new Event('visibilitychange'));
  assert.equal(ended, 2, 'showing the page again ends nothing more');
});

/** Encodes a MessagePack value for building split index test fixtures. */
function encodeMsgpack(value: unknown, out: number[] = []): number[] {
  const word = (n: number) => [(n >>> 24) & 255, (n >>> 16) & 255, (n >>> 8) & 255, n & 255];
  if (value === null || value === undefined) out.push(0xc0);
  else if (typeof value === 'boolean') out.push(value ? 0xc3 : 0xc2);
  else if (typeof value === 'number' && Number.isInteger(value) && value >= 0 && value < 128)
    out.push(value);
  else if (typeof value === 'number' && Number.isInteger(value) && value >= 0 && value < 2 ** 32)
    out.push(0xce, ...word(value));
  else if (typeof value === 'number') {
    const b = new Uint8Array(8);
    new DataView(b.buffer).setFloat64(0, value);
    out.push(0xcb, ...b);
  } else if (value instanceof Uint8Array) {
    out.push(0xc6, ...word(value.length));
    for (let i = 0; i < value.length; i++) out.push(value[i]);
  } else if (typeof value === 'string') {
    const text = new TextEncoder().encode(value);
    out.push(0xdb, ...word(text.length), ...text);
  } else if (Array.isArray(value)) {
    out.push(0xdd, ...word(value.length));
    for (const item of value) encodeMsgpack(item, out);
  } else if (typeof value === 'object') {
    const entries = Object.entries(value);
    out.push(0xdf, ...word(entries.length));
    for (const [k, v] of entries) {
      encodeMsgpack(k, out);
      encodeMsgpack(v, out);
    }
  } else throw new Error(`unsupported test value ${typeof value}`);
  return out;
}

async function splitTransfer(
  whole: Uint8Array,
  patch?: (rawModel: unknown[]) => void,
): Promise<{ indexSha: string; files: Map<string, Uint8Array>; rowShas: string[] }> {
  const { createHash } = await import('node:crypto');
  const writeFile = (v: unknown) =>
    new Uint8Array([
      ...new TextEncoder().encode('GOLFTRNS'),
      TRANSFER_VERSION & 255,
      TRANSFER_VERSION >> 8,
      ...encodeMsgpack(v),
    ]);
  const [kind, rawModel] = decode(whole.subarray(10)) as [string, unknown[]];
  assert.equal(kind, 'model');
  patch?.(rawModel);
  const rawParts = rawModel[0] as unknown[][];
  const rawAssembly = rawModel[3] as [unknown, unknown[][], unknown[][], unknown[]];
  const rawUses = rawModel[4] as unknown[][] | null;
  const rawSlots = rawModel[5] as unknown[][] | null;
  const rawLayout = rawModel[6];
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
  const files = new Map<string, Uint8Array>();
  const refs: [string, number][] = [];
  rawParts.forEach((part, idx) => {
    const copy = part.slice();
    const own = (copy[7] as unknown[]).slice();
    own[0] = fileLocal(1);
    copy[7] = own;
    const partBytes = writeFile(['part', copy, Array.isArray(rawSlots) ? rawSlots[idx] : null]);
    const digest = createHash('sha256').update(partBytes).digest('hex');
    refs.push([digest, partBytes.byteLength]);
    files.set(digest, partBytes);
  });
  const indexBytes = writeFile([
    'index',
    [
      refs,
      rawModel[1],
      rawModel[2],
      rawAssembly,
      rawUses ?? null,
      rawLayout ?? null,
      rawModel[7] ?? null,
    ],
  ]);
  const indexSha = createHash('sha256').update(indexBytes).digest('hex');
  files.set(indexSha, indexBytes);
  return { indexSha, files, rowShas: refs.map((r) => r[0]) };
}

/** Minimal DOM stub for running createFollow inside Node unit tests. */
function fakeDom() {
  const makeEl = () => {
    const el: Record<string, unknown> = {
      dataset: {} as Record<string, string>,
      className: '',
      textContent: '',
      title: '',
      hidden: false,
      setAttribute: () => {},
      append: () => {},
      remove: () => {},
      contains: () => false,
      addEventListener: () => {},
      removeEventListener: () => {},
    };
    return el;
  };
  const prevDoc = (globalThis as Record<string, unknown>).document;
  (globalThis as Record<string, unknown>).document = {
    hidden: false,
    head: makeEl(),
    querySelector: () => null,
    createElement: () => makeEl(),
    addEventListener: () => {},
    removeEventListener: () => {},
  };
  return {
    element: makeEl(),
    restore: () => {
      if (prevDoc === undefined) delete (globalThis as Record<string, unknown>).document;
      else (globalThis as Record<string, unknown>).document = prevDoc;
    },
  };
}

test('follow waits for matching fingerprint, draws multi-body part at every placement, and hides unchanged only after part_diff_done', async () => {
  const dom = fakeDom();
  const { viewer } = fakeViewer();
  const files = new Map<string, Uint8Array>();
  const listeners = new Set<(source: unknown, change: unknown) => void>();
  const feed = {
    state: {
      activities: [] as unknown[],
      part_diffs: [] as unknown[],
      part_diffs_done: [] as unknown[],
    },
    status: { kind: 'live' },
    subscribe: (fn: (source: unknown, change: unknown) => void) => {
      listeners.add(fn);
      return () => listeners.delete(fn);
    },
    partBlob: async (sha: string) => {
      const b = files.get(sha);
      assert.ok(b, `missing blob ${sha}`);
      return b;
    },
  };
  const emit = (type: string, data: Record<string, unknown>) => {
    for (const fn of listeners) fn(feed, { type, data });
  };
  const flush = async () => {
    for (let i = 0; i < 6; i++) await new Promise((r) => setTimeout(r, 10));
  };

  const follower = follow.createFollow({ feed, element: dom.element });
  try {
    follower.connect(
      () => viewer,
      () => {},
    );
    follower.attach(viewer);

    // Build split models: fpOld (plain block + pin), fpNew (2-body twin placed twice at x=0 & x=50 + unchanged pin).
    const pin = golf.Part.cylinder(3, 15);
    pin.set_name('pin');
    pin.move_by(golf.Location.translation(0, 30, 0));

    const oldPart = golf.Part.cuboid(10, 10, 10);
    oldPart.set_name('old_block');
    const oldSplit = await splitTransfer(
      golf.export_transfer(new golf.Group('stand').with_part(oldPart).with_part(pin), 0.1, 15),
    );
    for (const [k, v] of oldSplit.files) files.set(k, v);

    const bodyA = golf.Part.cuboid(6, 6, 6);
    const bodyB = golf.Part.cuboid(6, 6, 6);
    bodyB.move_by(golf.Location.translation(15, 0, 0));
    bodyA.fuse(bodyB);
    bodyA.set_name('twin');
    const newSplit = await splitTransfer(
      golf.export_transfer(
        new golf.Group('stand')
          .with_part(bodyA, 'twin_a')
          .with_part(bodyA, 'twin_b')
          .with_part(pin, 'pin'),
        0.1,
        15,
      ),
      (rawModel) => {
        const rawParts = rawModel[0] as unknown[][];
        const rawAssembly = rawModel[3] as [unknown, unknown[][], unknown[][], unknown[]];
        const rawUses = rawModel[4] as unknown[][] | null;
        // Offset both bodies in Y inside the part frame so bodyToPart !== identity.
        const bodies = (rawParts[0][7] as unknown[])[1] as unknown[][];
        bodies[0][2] = [
          [0, 2, 0],
          [0, 0, 0, 1],
        ];
        bodies[1][2] = [
          [0, -2, 0],
          [0, 0, 0, 1],
        ];
        // Place twin_b (leaves 2 and 3) at x=50.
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
      },
    );
    for (const [k, v] of newSplit.files) files.set(k, v);

    // Split change index for twin: before + kept[0] + added[0].
    const beforePiece = golf.Part.cuboid(6, 6, 6);
    beforePiece.set_name('before');
    const keptPiece = golf.Part.cuboid(6, 6, 6);
    keptPiece.set_name('kept[0]');
    const addedPiece = golf.Part.cuboid(4, 4, 4);
    addedPiece.set_name('added[0]');
    const chgSplit = await splitTransfer(
      golf.export_transfer(
        new golf.Group('change').with_part(beforePiece).with_part(keptPiece).with_part(addedPiece),
        0.1,
        15,
      ),
    );
    for (const [k, v] of chgSplit.files) files.set(k, v);

    const fpOld = 'a'.repeat(64);
    const fpNew = 'b'.repeat(64);
    const oldBytes = files.get(oldSplit.indexSha);
    assert.ok(oldBytes);
    const oldModel = await viewer.load(oldBytes, {
      parts: (sha) => feed.partBlob(sha),
    });
    const modelsByFp = new Map<string, typeof oldModel>([[fpOld, oldModel]]);
    follower.presented(
      { models: { stand: { fingerprint: fpOld } }, reports: {} },
      { stand: fpOld },
      (_t: string, fp: string) => modelsByFp.get(fp),
    );
    await flush();

    // Send part_diff for fpNew BEFORE fpNew loads: must wait and NOT draw on fpOld!
    emit('part_diff', {
      activity: 1,
      target: 'stand',
      fingerprint: fpNew,
      change: 'changed',
      old: oldSplit.rowShas[0],
      new: newSplit.rowShas[0],
      uses: [
        [0, 0],
        [0, 1],
      ],
      blob: chgSplit.indexSha,
      files: [...chgSplit.files.entries()].map(([s, b]) => [s, b.byteLength]),
      method: 'exact',
      added_mm3: 64,
      removed_mm3: 0,
      name: 'stand.twin_a',
    });
    await flush();
    assert.equal(viewer.models.length, 1, 'record waits until matching fingerprint loads');

    // Now replace oldModel with newModel (fpNew): change models load at both placements [0,0,0] and [50,0,0]!
    await oldModel.remove();
    const newBytes = files.get(newSplit.indexSha);
    assert.ok(newBytes);
    const newModel = await viewer.load(newBytes, {
      parts: (sha) => feed.partBlob(sha),
    });
    modelsByFp.set(fpNew, newModel);
    follower.presented(
      { models: { stand: { fingerprint: fpNew } }, reports: {} },
      { stand: fpNew },
      (_t: string, fp: string) => modelsByFp.get(fp),
    );
    await flush();

    // Saved model + 2 change models (one per placement of row 0).
    assert.equal(viewer.models.length, 3, 'one change model drawn per placement');
    const changeModels = viewer.models.filter((m) => m.name !== newModel.name);
    const positions = changeModels
      .map((m) => m.style()?.position)
      .sort((a, b) => (a?.[0] ?? 0) - (b?.[0] ?? 0));
    assert.deepEqual(
      positions,
      [
        [0, 0, 0],
        [50, 0, 0],
      ],
      'change models placed at partToWorld (excluding bodyToPart +/-2 in Y)',
    );

    // Tree marks cover all 4 body instances of the 2 placements, and NOT the unchanged pin.
    const savedInstances: Instance[] = [];
    newModel.traverse((n) => {
      if ('faceIds' in n) savedInstances.push(n as Instance);
    });
    const marks = follower.partMarks('stand', savedInstances);
    assert.equal(marks.size, 4, 'all 4 body instances across both placements marked changed');
    const pinInst = savedInstances.find((i) => i.name === 'pin');
    assert.ok(pinInst);
    assert.equal(marks.has(pinInst), false, 'unchanged pin has no mark');

    // Before part_diff_done (and after a cut: true done event), unchanged pin is NOT hidden!
    assert.equal(pinInst.hidden, false, 'unchanged pin stays visible before part_diff_done');
    emit('part_diff_done', { activity: 1, target: 'stand', fingerprint: fpNew, cut: true });
    await flush();
    assert.equal(pinInst.hidden, false, 'cut done event does not hide unchanged parts');

    // Non-cut part_diff_done for fpNew hides the unchanged pin in the tree.
    emit('part_diff_done', { activity: 1, target: 'stand', fingerprint: fpNew, cut: false });
    await flush();
    assert.equal(pinInst.hidden, true, 'unchanged pin hidden after non-cut part_diff_done');

    // Target-level failed record (no uses) on a newer run outlines every instance and hides none!
    emit('part_diff', {
      activity: 2,
      target: 'stand',
      fingerprint: fpNew,
      change: 'failed',
      reason: 'load timed out',
    });
    emit('part_diff_done', { activity: 2, target: 'stand', fingerprint: fpNew, cut: false });
    await flush();
    assert.equal(pinInst.hidden, false, 'target-level failed keeps all instances visible');
    for (const inst of savedInstances) {
      assert.equal(
        inst.style()?.outline,
        follow.CHANGED_OUTLINE,
        `instance ${inst.name} outlined for target-level failed record`,
      );
    }
  } finally {
    follower.dispose();
    viewer.dispose();
    dom.restore();
  }
});

/** Whether the viewer's revisions display layer currently holds any style overrides. */
function revisionsActive(renderer: FakeRenderer): boolean {
  const call = renderer
    .of('setDisplayLayer')
    .filter((c) => c[0] === 'revisions')
    .at(-1);
  return Array.isArray(call?.[1]) && call[1].length > 0;
}

/** Shared harness for testing createFollow with a fake feed and real viewer. */
function followHarness() {
  const dom = fakeDom();
  const { viewer, renderer, last } = fakeViewer();
  const files = new Map<string, Uint8Array>();
  const listeners = new Set<(source: unknown, change: unknown) => void>();
  const feed = {
    state: {
      activities: [] as unknown[],
      part_diffs: [] as unknown[],
      part_diffs_done: [] as unknown[],
    },
    status: { kind: 'live' },
    subscribe: (fn: (source: unknown, change: unknown) => void) => {
      listeners.add(fn);
      return () => listeners.delete(fn);
    },
    partBlob: async (sha: string) => {
      const b = files.get(sha);
      assert.ok(b, `missing blob ${sha}`);
      return b;
    },
  };
  const emit = (type: string, data: Record<string, unknown>) => {
    for (const fn of listeners) fn(feed, { type, data });
  };
  const flush = async () => {
    for (let i = 0; i < 6; i++) await new Promise((r) => setTimeout(r, 10));
  };
  const follower = follow.createFollow({ feed, element: dom.element });
  follower.connect(
    () => viewer,
    () => {},
  );
  follower.attach(viewer);
  const cleanup = () => {
    follower.dispose();
    viewer.dispose();
    dom.restore();
  };
  return { follower, viewer, renderer, last, files, feed, emit, flush, cleanup };
}

test('subscribed follower applies state_changed checkpoints, ignores duplicate progress, and clears on a second checkpoint', async () => {
  const dom = fakeDom();
  const { viewer, renderer } = fakeViewer();
  const oldFetch = globalThis.fetch;
  const oldClaude = (globalThis as Record<string, unknown>).claude;
  let notify: ((snapshot: { docs: unknown[] }) => void) | undefined;
  const blobs = new Map<string, Uint8Array>();

  const plate = golf.Part.cuboid(12, 12, 6);
  plate.set_name('plate');
  const pin = golf.Part.cylinder(3, 10);
  pin.set_name('pin');
  pin.move_by(golf.Location.translation(25, 0, 0));
  const modelSplit = await splitTransfer(
    golf.export_transfer(new golf.Group('stand').with_part(plate).with_part(pin), 0.1, 15),
  );
  const beforePiece = golf.Part.cuboid(10, 10, 6);
  beforePiece.set_name('before');
  const keptPiece = golf.Part.cuboid(10, 10, 6);
  keptPiece.set_name('kept[0]');
  const addedPiece = golf.Part.cuboid(2, 12, 6);
  addedPiece.set_name('added[0]');
  const chgSplit = await splitTransfer(
    golf.export_transfer(
      new golf.Group('change').with_part(beforePiece).with_part(keptPiece).with_part(addedPiece),
      0.1,
      15,
    ),
  );
  for (const [sha, bytes] of [...modelSplit.files, ...chgSplit.files]) blobs.set(sha, bytes);

  let feed: Awaited<ReturnType<typeof openFeed>> | undefined;
  let follower: ReturnType<typeof follow.createFollow> | undefined;
  try {
    globalThis.fetch = (async (input: string | URL | Request) => {
      const url = String(input);
      const id = decodeURIComponent(url.split('/_blob/')[1] ?? '');
      const bytes = blobs.get(id);
      if (!bytes) return new Response('missing', { status: 404 });
      return new Response(Buffer.from(bytes).toString('base64'));
    }) as typeof fetch;
    (globalThis as Record<string, unknown>).claude = {
      use: async () => ({
        collection: () => ({
          orderBy: () => ({
            onSnapshot: (cb: (snapshot: { docs: unknown[] }) => void) => {
              notify = cb;
              return () => {};
            },
          }),
        }),
      }),
    };
    feed = await openFeed({ host: 'artifact', base: 'https://example.test/' });
    follower = follow.createFollow({ feed, element: dom.element });
    follower.connect(
      () => viewer,
      () => {},
    );
    follower.attach(viewer);

    const fp = 'c'.repeat(64);
    const modelBytes = blobs.get(modelSplit.indexSha);
    assert.ok(modelBytes);
    const savedModel = await viewer.load(modelBytes, {
      parts: (sha) => {
        const b = blobs.get(sha);
        assert.ok(b);
        return Promise.resolve(b);
      },
    });
    follower.presented(
      { models: { stand: { fingerprint: fp } }, reports: {} },
      { stand: fp },
      (target: string, wantFp: string) =>
        target === 'stand' && wantFp === fp ? savedModel : undefined,
    );

    const diffRecord = {
      activity: 1,
      target: 'stand',
      fingerprint: fp,
      change: 'changed',
      old: '1'.repeat(64),
      new: modelSplit.rowShas[0],
      uses: [[0, 0]],
      blob: chgSplit.indexSha,
      files: [...chgSplit.files.entries()].map(([s, b]) => [s, b.byteLength]),
      method: 'exact',
      added_mm3: 10,
      removed_mm3: 0,
      name: 'stand.plate',
    };
    const doneRecord = { activity: 1, target: 'stand', fingerprint: fp, cut: false };
    const blobRecords = [...chgSplit.files.entries()].map(([sha, bytes], idx) => ({
      id: `g1:blob:${idx}`,
      schema: 1,
      type: 'blob_registered',
      data: { kind: 'file', sha256: sha, bytes: bytes.byteLength, asset: sha },
    }));
    const doc1 = {
      id: 'send-1',
      data: () => ({
        generation: 'g1',
        order: '001',
        records: [
          ...blobRecords,
          {
            id: 'g1:checkpoint:5:1',
            schema: 1,
            type: 'state_changed',
            data: {
              progress_id: 5,
              activities: [{ id: 1, tool: 'build', started: 1, finished: 2, error: false }],
              part_diffs: [diffRecord],
              part_diffs_done: [doneRecord],
            },
          },
          // Duplicate progress records at or below progress_id 5 are skipped by golf-feed.js.
          {
            id: 'g1:p:4',
            schema: 1,
            type: 'part_diff',
            data: { progress_id: 4, ...diffRecord },
          },
          {
            id: 'g1:p:5',
            schema: 1,
            type: 'part_diff_done',
            data: { progress_id: 5, ...doneRecord },
          },
        ],
      }),
    };
    assert.ok(notify);
    notify({ docs: [doc1] });
    for (let i = 0; i < 8; i++) await new Promise((r) => setTimeout(r, 10));

    assert.equal(viewer.models.length, 2, 'checkpoint change model drawn');
    const savedInstances: Instance[] = [];
    savedModel.traverse((n) => {
      if ('faceIds' in n) savedInstances.push(n as Instance);
    });
    const pinInst = savedInstances.find((i) => i.name === 'pin');
    assert.ok(pinInst);
    assert.equal(follower.partMarks('stand', savedInstances).size, 1, 'changed plate marked');
    assert.equal(pinInst.hidden, true, 'unchanged pin hidden from checkpoint done');
    assert.equal(revisionsActive(renderer), true, 'revision slider active from checkpoint');

    // Second checkpoint clears part_diffs and part_diffs_done.
    const doc2 = {
      id: 'send-2',
      data: () => ({
        generation: 'g1',
        order: '002',
        records: [
          {
            id: 'g1:checkpoint:8:2',
            schema: 1,
            type: 'state_changed',
            data: {
              progress_id: 8,
              activities: [{ id: 1, tool: 'build', started: 1, finished: 2, error: false }],
              part_diffs: [],
              part_diffs_done: [],
            },
          },
        ],
      }),
    };
    notify({ docs: [doc1, doc2] });
    for (let i = 0; i < 8; i++) await new Promise((r) => setTimeout(r, 10));

    assert.equal(viewer.models.length, 1, 'second checkpoint cleared change model');
    assert.equal(follower.partMarks('stand', savedInstances).size, 0, 'marks cleared');
    assert.equal(pinInst.hidden, false, 'unchanged pin restored');
    assert.equal(revisionsActive(renderer), false, 'revision slider closed');
  } finally {
    follower?.dispose();
    feed?.close();
    viewer.dispose();
    dom.restore();
    globalThis.fetch = oldFetch;
    (globalThis as Record<string, unknown>).claude = oldClaude;
  }
});

test('a failed record of a removed pair neither outlines nor hides saved parts', async () => {
  const { follower, viewer, files, feed, emit, flush, cleanup } = followHarness();
  try {
    const plate = golf.Part.cuboid(10, 10, 5);
    plate.set_name('plate');
    const pin = golf.Part.cylinder(2, 8);
    pin.set_name('pin');
    const split = await splitTransfer(
      golf.export_transfer(new golf.Group('stand').with_part(plate).with_part(pin), 0.1, 15),
    );
    for (const [k, v] of split.files) files.set(k, v);

    const fp = 'e'.repeat(64);
    const modelBytes = files.get(split.indexSha);
    assert.ok(modelBytes);
    const saved = await viewer.load(modelBytes, { parts: (sha) => feed.partBlob(sha) });
    follower.presented(
      { models: { stand: { fingerprint: fp } }, reports: {} },
      { stand: fp },
      (_t: string, want: string) => (want === fp ? saved : undefined),
    );
    const plateInst = saved.find('plate') as Instance;
    const pinInst = saved.find('pin') as Instance;
    const savedInstances = [plateInst, pinInst];

    // Removed pair failure in the shape Rust writes (old + placements + reason, no blob, no uses).
    emit('part_diff', {
      activity: 1,
      target: 'stand',
      fingerprint: fp,
      change: 'failed',
      old: '9'.repeat(64),
      placements: [location([0, 0, 0], [30, 0, 0])],
      reason: 'timeout',
      name: 'stand.old_bolt',
    });
    emit('part_diff_done', { activity: 1, target: 'stand', fingerprint: fp, cut: false });
    await flush();
    assert.equal(viewer.models.length, 1, 'no extra model drawn for a failed removed pair');
    for (const inst of savedInstances) {
      assert.notEqual(
        inst.style()?.outline,
        follow.CHANGED_OUTLINE,
        `saved instance ${inst.name} must not be outlined for a removed pair failure`,
      );
      assert.equal(
        inst.hidden,
        false,
        `saved instance ${inst.name} must stay visible when only a removed pair failed`,
      );
    }

    // Alongside an actual visible change, unchanged parts still hide while no saved part is outlined.
    emit('part_diff', {
      activity: 2,
      target: 'stand',
      fingerprint: fp,
      change: 'failed',
      old: '8'.repeat(64),
      placements: [location([0, 0, 0], [40, 0, 0])],
      reason: 'timeout',
      name: 'stand.old_bolt',
    });
    emit('part_diff', {
      activity: 2,
      target: 'stand',
      fingerprint: fp,
      change: 'new',
      new: split.rowShas[1],
      uses: [[1, 0]],
      name: 'stand.pin',
    });
    emit('part_diff_done', { activity: 2, target: 'stand', fingerprint: fp, cut: false });
    await flush();
    assert.equal(pinInst.hidden, false, 'new pin stays visible');
    assert.equal(pinInst.style()?.color, follow.ADDED_COLOUR, 'new pin styled green');
    assert.equal(plateInst.hidden, true, 'unchanged plate hides once a visible change exists');
    for (const inst of savedInstances) {
      assert.notEqual(inst.style()?.outline, follow.CHANGED_OUTLINE);
    }
  } finally {
    cleanup();
  }
});

test('renderThumbnail suspends the active revisions controller during capture and restores it after', async () => {
  const { follower, viewer, renderer, last, files, feed, emit, flush, cleanup } = followHarness();
  try {
    const plate = golf.Part.cuboid(10, 10, 5);
    plate.set_name('plate');
    const split = await splitTransfer(
      golf.export_transfer(new golf.Group('stand').with_part(plate), 0.1, 15),
    );
    const beforePiece = golf.Part.cuboid(8, 8, 5);
    beforePiece.set_name('before');
    const keptPiece = golf.Part.cuboid(8, 8, 5);
    keptPiece.set_name('kept[0]');
    const addedPiece = golf.Part.cuboid(2, 10, 5);
    addedPiece.set_name('added[0]');
    const chgSplit = await splitTransfer(
      golf.export_transfer(
        new golf.Group('change').with_part(beforePiece).with_part(keptPiece).with_part(addedPiece),
        0.1,
        15,
      ),
    );
    for (const [k, v] of [...split.files, ...chgSplit.files]) files.set(k, v);

    const fp = 'd'.repeat(64);
    const saved = await viewer.load(await feed.partBlob(split.indexSha), {
      parts: (sha) => feed.partBlob(sha),
    });
    const savedPlate = saved.find('plate') as Instance;
    assert.ok(savedPlate);
    follower.presented(
      { models: { stand: { fingerprint: fp } }, reports: {} },
      { stand: fp },
      (_t: string, want: string) => (want === fp ? saved : undefined),
    );
    emit('part_diff', {
      activity: 1,
      target: 'stand',
      fingerprint: fp,
      change: 'changed',
      old: '1'.repeat(64),
      new: split.rowShas[0],
      uses: [[0, 0]],
      blob: chgSplit.indexSha,
      files: [...chgSplit.files.entries()].map(([s, b]) => [s, b.byteLength]),
      method: 'exact',
      added_mm3: 10,
      removed_mm3: 0,
    });
    emit('part_diff_done', { activity: 1, target: 'stand', fingerprint: fp, cut: false });
    await flush();
    assert.equal(revisionsActive(renderer), true, 'revisions layer active before capture');
    assert.equal(
      last(saved.name, savedPlate.path)?.face.visible,
      false,
      'saved changed part hidden by revisions slider before capture',
    );

    let layerDuringCapture: boolean | undefined;
    let visibleDuringCapture: boolean | undefined;
    const origCapture = renderer.capture.bind(renderer);
    renderer.capture = async (opts) => {
      layerDuringCapture = revisionsActive(renderer);
      visibleDuringCapture = last(saved.name, savedPlate.path)?.face.visible;
      return origCapture(opts);
    };
    const blob = await follower.renderThumbnail({
      id: 9,
      tool: 'render',
      arguments: { artifact: 'stand' },
    });
    assert.ok(blob instanceof Blob);
    assert.equal(layerDuringCapture, false, 'revisions layer suspended during thumbnail capture');
    assert.equal(visibleDuringCapture, true, 'saved changed part visible during thumbnail capture');
    assert.equal(revisionsActive(renderer), true, 'revisions layer restored after capture');
    assert.equal(
      last(saved.name, savedPlate.path)?.face.visible,
      false,
      'saved changed part hidden by revisions slider again after capture',
    );

    // If releasing holds throws right after taking the suspension, the slider is still restored.
    const pin = golf.Part.cylinder(2, 8);
    pin.set_name('pin');
    const twoPartSplit = await splitTransfer(
      golf.export_transfer(new golf.Group('stand').with_part(plate).with_part(pin), 0.1, 15),
    );
    for (const [k, v] of twoPartSplit.files) files.set(k, v);
    const fp2 = 'c'.repeat(64);
    const saved2 = await viewer.load(await feed.partBlob(twoPartSplit.indexSha), {
      parts: (sha) => feed.partBlob(sha),
    });
    const savedPin = saved2.find('pin') as Instance;
    assert.ok(savedPin);
    follower.presented(
      { models: { stand: { fingerprint: fp2 } }, reports: {} },
      { stand: fp2 },
      (_t: string, want: string) => (want === fp2 ? saved2 : undefined),
    );
    emit('part_diff', {
      activity: 2,
      target: 'stand',
      fingerprint: fp2,
      change: 'changed',
      old: '1'.repeat(64),
      new: twoPartSplit.rowShas[0],
      uses: [[0, 0]],
      blob: chgSplit.indexSha,
      files: [...chgSplit.files.entries()].map(([s, b]) => [s, b.byteLength]),
      method: 'exact',
      added_mm3: 10,
      removed_mm3: 0,
    });
    emit('part_diff', {
      activity: 2,
      target: 'stand',
      fingerprint: fp2,
      change: 'new',
      new: twoPartSplit.rowShas[1],
      uses: [[1, 0]],
    });
    emit('part_diff_done', { activity: 2, target: 'stand', fingerprint: fp2, cut: false });
    await flush();
    assert.equal(revisionsActive(renderer), true, 'revisions layer active before throw');
    let threwOnce = false;
    const proto = Object.getPrototypeOf(savedPin) as Instance;
    const origStyle = proto.style;
    proto.style = function (this: Instance, ...args: Parameters<Instance['style']>) {
      if (
        !threwOnce &&
        this.model?.name === saved2.name &&
        this.path === savedPin.path &&
        args.length > 0
      ) {
        threwOnce = true;
        throw new Error('release hold boom');
      }
      return origStyle.apply(this, args);
    } as Instance['style'];
    try {
      await assert.rejects(
        follower.renderThumbnail({ id: 10, tool: 'render', arguments: { artifact: 'stand' } }),
        /release hold boom/,
      );
    } finally {
      proto.style = origStyle;
    }
    assert.equal(threwOnce, true, 'releaseRecordHolds threw as expected');
    assert.equal(
      revisionsActive(renderer),
      true,
      'revisions layer restored even after early throw',
    );
  } finally {
    cleanup();
  }
});

test('multi-body old part keeps every body at both revision slider stops and on removal', async () => {
  const { follower, viewer, renderer, last, files, feed, emit, flush, cleanup } = followHarness();
  try {
    const newPlate = golf.Part.cuboid(12, 12, 5);
    newPlate.set_name('plate');
    const savedSplit = await splitTransfer(
      golf.export_transfer(new golf.Group('stand').with_part(newPlate), 0.1, 15),
    );
    // Multi-body old part: two bodies sharing the same leaf name ('before'), decoded as 'before' and 'before_2'.
    const oldA = golf.Part.cuboid(5, 5, 5);
    const oldB = golf.Part.cuboid(5, 5, 5);
    oldB.move_by(golf.Location.translation(15, 0, 0));
    oldA.fuse(oldB);
    oldA.set_name('before');
    const keptPiece = golf.Part.cuboid(5, 5, 5);
    keptPiece.set_name('kept[0]');
    const addedPiece = golf.Part.cuboid(3, 3, 5);
    addedPiece.set_name('added[0]');
    const chgSplit = await splitTransfer(
      golf.export_transfer(
        new golf.Group('change').with_part(oldA).with_part(keptPiece).with_part(addedPiece),
        0.1,
        15,
      ),
    );
    // Multi-body removed part: two bodies sharing leaf name 'removed[0]', decoded as 'removed[0]' and 'removed[0]_2'.
    const remA = golf.Part.cuboid(4, 4, 4);
    const remB = golf.Part.cuboid(4, 4, 4);
    remB.move_by(golf.Location.translation(12, 0, 0));
    remA.fuse(remB);
    remA.set_name('removed[0]');
    const remSplit = await splitTransfer(
      golf.export_transfer(new golf.Group('removed').with_part(remA), 0.1, 15),
    );
    for (const [k, v] of [...savedSplit.files, ...chgSplit.files, ...remSplit.files])
      files.set(k, v);

    const fp = '7'.repeat(64);
    const saved = await viewer.load(await feed.partBlob(savedSplit.indexSha), {
      parts: (sha) => feed.partBlob(sha),
    });
    follower.presented(
      { models: { stand: { fingerprint: fp } }, reports: {} },
      { stand: fp },
      (_t: string, want: string) => (want === fp ? saved : undefined),
    );

    // Spy on viewer.revisions to drive the active slider to Before (0) and After (1).
    let slider: ReturnType<typeof viewer.revisions> | undefined;
    const origRevisions = viewer.revisions.bind(viewer);
    viewer.revisions = ((opts: Parameters<typeof viewer.revisions>[0]) => {
      const ctrl = origRevisions(opts);
      slider = ctrl;
      return ctrl;
    }) as typeof viewer.revisions;

    emit('part_diff', {
      activity: 1,
      target: 'stand',
      fingerprint: fp,
      change: 'changed',
      old: '1'.repeat(64),
      new: savedSplit.rowShas[0],
      uses: [[0, 0]],
      blob: chgSplit.indexSha,
      files: [...chgSplit.files.entries()].map(([s, b]) => [s, b.byteLength]),
      method: 'exact',
      added_mm3: 45,
      removed_mm3: 0,
    });
    emit('part_diff_done', { activity: 1, target: 'stand', fingerprint: fp, cut: false });
    await flush();

    const changeModel = viewer.models.find((m) => m.name !== saved.name);
    assert.ok(changeModel);
    const before1 = changeModel.find('before') as Instance;
    const before2 = changeModel.find('before_2') as Instance;
    const savedPlate = saved.find('plate') as Instance;
    assert.ok(before1 && before2 && savedPlate, 'multi-body before decoded as before and before_2');
    assert.ok(slider, 'revision slider active');

    // Before stop (position 0): BOTH before bodies visible, saved After hidden.
    slider.setPosition(0, { commit: true });
    renderer.tick(0);
    await Promise.resolve();
    assert.equal(
      last(changeModel.name, before1.path)?.face.visible,
      true,
      'before visible at Before',
    );
    assert.equal(
      last(changeModel.name, before2.path)?.face.visible,
      true,
      'before_2 visible at Before',
    );
    assert.equal(last(saved.name, savedPlate.path)?.face.visible, false, 'after hidden at Before');

    // After stop (position 1): BOTH before bodies hidden, saved After visible.
    slider.setPosition(1, { commit: true });
    renderer.tick(0);
    await Promise.resolve();
    assert.equal(
      last(changeModel.name, before1.path)?.face.visible,
      false,
      'before hidden at After',
    );
    assert.equal(
      last(changeModel.name, before2.path)?.face.visible,
      false,
      'before_2 hidden at After',
    );
    assert.equal(last(saved.name, savedPlate.path)?.face.visible, true, 'after visible at After');

    // Static drawChange (when slider is closed via off/on or direct call) hides both before bodies.
    follow.drawChange(changeModel, { change: 'changed' });
    await Promise.resolve();
    assert.equal(before1.style()?.visible, false);
    assert.equal(before2.style()?.visible, false);

    // Multi-body removal: BOTH removed[0] and removed[0]_2 styled red and see-through.
    emit('part_diff', {
      activity: 2,
      target: 'stand',
      fingerprint: fp,
      change: 'removed',
      old: '2'.repeat(64),
      placements: [location([0, 0, 0], [0, 0, 0])],
      blob: remSplit.indexSha,
      files: [...remSplit.files.entries()].map(([s, b]) => [s, b.byteLength]),
      name: 'stand.old_twin',
    });
    emit('part_diff_done', { activity: 2, target: 'stand', fingerprint: fp, cut: false });
    await flush();
    const remModel = viewer.models.find((m) => m.name !== saved.name);
    assert.ok(remModel);
    const rem1 = remModel.find('removed[0]') as Instance;
    const rem2 = remModel.find('removed[0]_2') as Instance;
    assert.ok(rem1 && rem2, 'multi-body removed decoded as removed[0] and removed[0]_2');
    assert.equal(rem1.style()?.color, follow.REMOVED_COLOUR);
    assert.equal(rem1.style()?.opacity, follow.REMOVED_OPACITY);
    assert.equal(rem2.style()?.color, follow.REMOVED_COLOUR);
    assert.equal(rem2.style()?.opacity, follow.REMOVED_OPACITY);
  } finally {
    cleanup();
  }
});

test('older run finishing late or streaming a late part does not erase a newer display', async () => {
  const { follower, viewer, renderer, files, feed, emit, flush, cleanup } = followHarness();
  try {
    const plate = golf.Part.cuboid(10, 10, 5);
    plate.set_name('plate');
    const savedSplit = await splitTransfer(
      golf.export_transfer(new golf.Group('stand').with_part(plate), 0.1, 15),
    );
    const beforePiece = golf.Part.cuboid(8, 8, 5);
    beforePiece.set_name('before');
    const keptPiece = golf.Part.cuboid(8, 8, 5);
    keptPiece.set_name('kept[0]');
    const addedPiece = golf.Part.cuboid(2, 10, 5);
    addedPiece.set_name('added[0]');
    const chgSplit = await splitTransfer(
      golf.export_transfer(
        new golf.Group('change').with_part(beforePiece).with_part(keptPiece).with_part(addedPiece),
        0.1,
        15,
      ),
    );
    for (const [k, v] of [...savedSplit.files, ...chgSplit.files]) files.set(k, v);

    const fpNew = '6'.repeat(64);
    const fpOld = '5'.repeat(64);
    const saved = await viewer.load(await feed.partBlob(savedSplit.indexSha), {
      parts: (sha) => feed.partBlob(sha),
    });
    follower.presented(
      { models: { stand: { fingerprint: fpNew } }, reports: {} },
      { stand: fpNew },
      (_t: string, want: string) => (want === fpNew ? saved : undefined),
    );

    // Run 2 draws its changes and finishes first.
    emit('part_diff', {
      activity: 2,
      target: 'stand',
      fingerprint: fpNew,
      change: 'changed',
      old: '1'.repeat(64),
      new: savedSplit.rowShas[0],
      uses: [[0, 0]],
      blob: chgSplit.indexSha,
      files: [...chgSplit.files.entries()].map(([s, b]) => [s, b.byteLength]),
      method: 'exact',
      added_mm3: 10,
      removed_mm3: 0,
    });
    emit('part_diff_done', { activity: 2, target: 'stand', fingerprint: fpNew, cut: false });
    emit('activity_finished', {
      activity: {
        id: 2,
        tool: 'build',
        started: 2,
        finished: 3,
        error: false,
        arguments: { entry: 'stand' },
        result: { artifact: 'stand', fingerprint: fpNew },
      },
    });
    await flush();
    assert.equal(viewer.models.length, 2, 'run 2 change model active');
    assert.equal(revisionsActive(renderer), true, 'run 2 slider active');

    // Run 1 (older) streams a late part and finishes late: must not clear run 2!
    emit('part_shown', {
      activity: 1,
      target: 'stand',
      part: 'stand.plate',
      blob: savedSplit.indexSha,
    });
    emit('activity_finished', {
      activity: {
        id: 1,
        tool: 'build',
        started: 1,
        finished: 4,
        error: false,
        arguments: { entry: 'stand' },
        result: { artifact: 'stand', fingerprint: fpOld },
      },
    });
    await flush();
    assert.equal(viewer.models.length, 2, 'run 2 change model preserved after run 1 late finish');
    assert.equal(revisionsActive(renderer), true, 'run 2 slider preserved');
    assert.deepEqual(follower.runChanges(2), { target: 'stand', parts: 1, on: true });
  } finally {
    cleanup();
  }
});

test('syncCompare chooses a target with eligible changed entries, hands off streamed input parts, and updates totals', async () => {
  const { follower, viewer, renderer, files, feed, emit, flush, cleanup } = followHarness();
  try {
    const plate = golf.Part.cuboid(10, 10, 5);
    plate.set_name('plate');
    const pin = golf.Part.cylinder(2, 8);
    pin.set_name('pin');
    const plateSplit = await splitTransfer(
      golf.export_transfer(new golf.Group('plate').with_part(plate).with_part(pin), 0.1, 15),
    );
    const standSplit = await splitTransfer(
      golf.export_transfer(new golf.Group('stand').with_part(plate), 0.1, 15),
    );
    const beforePiece = golf.Part.cuboid(8, 8, 5);
    beforePiece.set_name('before');
    const keptPiece = golf.Part.cuboid(8, 8, 5);
    keptPiece.set_name('kept[0]');
    const addedPiece = golf.Part.cuboid(2, 10, 5);
    addedPiece.set_name('added[0]');
    const chgSplit = await splitTransfer(
      golf.export_transfer(
        new golf.Group('change').with_part(beforePiece).with_part(keptPiece).with_part(addedPiece),
        0.1,
        15,
      ),
    );
    for (const [k, v] of [...plateSplit.files, ...standSplit.files, ...chgSplit.files])
      files.set(k, v);

    const fpPlateOld = 'a'.repeat(64);
    const fpStandOld = 'b'.repeat(64);
    const fpPlate = '1'.repeat(64);
    const fpStand = '2'.repeat(64);
    const oldPlateModel = await viewer.load(await feed.partBlob(plateSplit.indexSha), {
      parts: (sha) => feed.partBlob(sha),
    });
    const oldStandModel = await viewer.load(await feed.partBlob(standSplit.indexSha), {
      parts: (sha) => feed.partBlob(sha),
    });
    const byTarget = new Map([
      [`plate:${fpPlateOld}`, oldPlateModel],
      [`stand:${fpStandOld}`, oldStandModel],
    ]);
    follower.presented(
      {
        models: { plate: { fingerprint: fpPlateOld }, stand: { fingerprint: fpStandOld } },
        reports: {},
      },
      { plate: fpPlateOld, stand: fpStandOld },
      (t: string, fp: string) => byTarget.get(`${t}:${fp}`),
    );

    // Run 1 starts and streams a part for the rebuilt input target `plate`.
    const run1 = {
      id: 1,
      tool: 'build',
      started: 1,
      finished: null,
      arguments: { entry: 'stand' },
    };
    feed.state.activities.push(run1);
    emit('activity_started', { activity: run1 });
    emit('part_shown', {
      activity: 1,
      target: 'plate',
      part: 'plate.plate',
      blob: plateSplit.indexSha,
    });
    await flush();
    const streamedPlate = viewer.models.find(
      (m) => m.name !== oldPlateModel.name && m.name !== oldStandModel.name,
    );
    assert.ok(streamedPlate, 'input target streamed part loaded during build');
    assert.deepEqual(follower.partOf(streamedPlate), { target: 'plate', path: 'plate.plate' });

    const revisionCalls: Array<Parameters<typeof viewer.revisions>[0]> = [];
    const origRevisions = viewer.revisions.bind(viewer);
    viewer.revisions = ((opts: Parameters<typeof viewer.revisions>[0]) => {
      if (opts) revisionCalls.push(opts);
      return origRevisions(opts);
    }) as typeof viewer.revisions;

    // Target 'plate' arrives first in run 1 with only a 'new' record (no 'changed' entries).
    emit('part_diff', {
      activity: 1,
      target: 'plate',
      fingerprint: fpPlate,
      change: 'new',
      new: plateSplit.rowShas[0],
      uses: [[0, 0]],
    });
    emit('part_diff_done', { activity: 1, target: 'plate', fingerprint: fpPlate, cut: false });

    // Target 'stand' shares run 1 and has a 'changed' entry: syncCompare must pick 'stand'.
    const changedRecord = {
      activity: 1,
      target: 'stand',
      fingerprint: fpStand,
      change: 'changed',
      old: '3'.repeat(64),
      new: standSplit.rowShas[0],
      uses: [[0, 0]],
      blob: chgSplit.indexSha,
      files: [...chgSplit.files.entries()].map(([s, b]) => [s, b.byteLength]),
      method: 'mesh',
      added_mm3: 10,
      removed_mm3: 4,
    };
    emit('part_diff', changedRecord);
    emit('part_diff_done', { activity: 1, target: 'stand', fingerprint: fpStand, cut: false });

    // Build finishes, then both new saved models are presented.
    const finishedRun1 = {
      ...run1,
      finished: 2,
      error: false,
      result: {
        artifact: 'stand',
        fingerprint: fpStand,
        targets: {
          plate: { status: 'built', fingerprint: fpPlate },
          stand: { status: 'built', fingerprint: fpStand },
        },
      },
    };
    feed.state.activities[0] = finishedRun1;
    emit('activity_finished', { activity: finishedRun1 });
    await flush();

    const plateModel = await viewer.load(await feed.partBlob(plateSplit.indexSha), {
      parts: (sha) => feed.partBlob(sha),
    });
    const standModel = await viewer.load(await feed.partBlob(standSplit.indexSha), {
      parts: (sha) => feed.partBlob(sha),
    });
    follower.retire('plate', oldPlateModel);
    await oldPlateModel.remove();
    follower.retire('stand', oldStandModel);
    await oldStandModel.remove();
    byTarget.set(`plate:${fpPlate}`, plateModel);
    byTarget.set(`stand:${fpStand}`, standModel);
    follower.presented(
      {
        models: { plate: { fingerprint: fpPlate }, stand: { fingerprint: fpStand } },
        reports: {},
      },
      { plate: fpPlate, stand: fpStand },
      (t: string, fp: string) => byTarget.get(`${t}:${fp}`),
    );
    await flush();

    // The input's streamed model was handed off and removed; unchanged pin on plate is hidden.
    assert.equal(
      viewer.models.some((m) => m.name === streamedPlate.name),
      false,
      'streamed model of rebuilt input removed on handoff',
    );
    const pinInst = plateModel.find('pin') as Instance;
    assert.ok(pinInst);
    assert.equal(pinInst.hidden, true, 'unchanged pin on plate hidden once streamed model gone');

    assert.equal(
      revisionsActive(renderer),
      true,
      'slider shown for stand despite plate in same run',
    );
    assert.equal(revisionCalls.at(-1)?.pairs?.[0]?.method, 'mesh');
    assert.deepEqual(revisionCalls.at(-1)?.pairs?.[0]?.totals, {
      common: 0,
      added: 10,
      removed: 4,
      net: 6,
    });

    // Replacement diff record differing only in method and volumes rebuilds the slider with new totals.
    emit('part_diff', {
      ...changedRecord,
      method: 'exact',
      added_mm3: 25,
      removed_mm3: 2,
    });
    await flush();
    assert.equal(revisionCalls.at(-1)?.pairs?.[0]?.method, 'exact');
    assert.deepEqual(revisionCalls.at(-1)?.pairs?.[0]?.totals, {
      common: 0,
      added: 25,
      removed: 2,
      net: 23,
    });

    const plateInst = plateModel.find('plate') as Instance;
    assert.ok(plateInst);
    assert.deepEqual(follower.runChanges(1), { target: 'stand', parts: 2, on: true });
    assert.equal(plateInst.style()?.color, follow.ADDED_COLOUR, 'plate new part styled green');
    assert.equal(revisionsActive(renderer), true, 'stand revision slider active before toggle off');

    const countBeforeOff = revisionCalls.length;
    await follower.setRunChanges(1, false);
    await flush();
    assert.deepEqual(follower.runChanges(1), { target: 'stand', parts: 2, on: false });
    assert.notEqual(
      plateInst.style()?.color,
      follow.ADDED_COLOUR,
      'toggling off restores plate saved style',
    );
    assert.notEqual(
      plateInst.style()?.visible,
      false,
      'toggling off leaves plate saved instance visible (not hidden by a streamed model)',
    );
    assert.equal(pinInst.hidden, false, 'toggling off shows unchanged pin on plate again');
    assert.deepEqual(
      viewer.models.filter((m) => !m.hidden).map((m) => m.name),
      [plateModel.name, standModel.name],
      'Changes off leaves only the saved models visible',
    );
    assert.equal(revisionsActive(renderer), false, 'toggling off closes stand revision slider too');
    assert.equal(revisionCalls.length, countBeforeOff, 'toggling off creates no new slider');

    await follower.setRunChanges(1, true);
    await flush();
    assert.deepEqual(follower.runChanges(1), { target: 'stand', parts: 2, on: true });
    assert.equal(
      plateInst.style()?.color,
      follow.ADDED_COLOUR,
      'toggling back on restores plate green style',
    );
    assert.equal(
      revisionsActive(renderer),
      true,
      'toggling back on restores stand revision slider',
    );
    assert.equal(
      revisionCalls.length,
      countBeforeOff + 1,
      'toggling back on rebuilds the slider once',
    );
  } finally {
    cleanup();
  }
});

test('a streamed unretained input drops its temporary model when the main target presents', async () => {
  const { follower, viewer, files, feed, emit, flush, cleanup } = followHarness();
  try {
    const part = golf.Part.cuboid(10, 10, 5);
    part.set_name('body');
    const split = await splitTransfer(
      golf.export_transfer(new golf.Group('stand').with_part(part), 0.1, 15),
    );
    for (const [k, v] of split.files) files.set(k, v);
    const fpStand = '9'.repeat(64);

    const run1 = {
      id: 1,
      tool: 'build',
      started: 1,
      finished: null,
      arguments: { entry: 'stand' },
    };
    feed.state.activities.push(run1);
    emit('activity_started', { activity: run1 });
    emit('part_shown', {
      activity: 1,
      target: 'helper',
      part: 'helper.body',
      blob: split.indexSha,
    });
    await flush();
    assert.equal(viewer.models.length, 1, 'unretained input streamed part loaded');

    const finished = {
      ...run1,
      finished: 2,
      error: false,
      result: { artifact: 'stand', fingerprint: fpStand },
    };
    feed.state.activities[0] = finished;
    emit('activity_finished', { activity: finished });
    await flush();

    const standModel = await viewer.load(await feed.partBlob(split.indexSha), {
      parts: (sha) => feed.partBlob(sha),
    });
    follower.presented(
      { models: { stand: { fingerprint: fpStand } }, reports: {} },
      { stand: fpStand },
      (t: string, fp: string) => (t === 'stand' && fp === fpStand ? standModel : undefined),
    );
    await flush();

    assert.deepEqual(
      viewer.models.map((m) => m.name),
      [standModel.name],
      'unretained input streamed model dropped once main model presented',
    );
  } finally {
    cleanup();
  }
});

test('a late comparison target keeps Changes off after the user turned it off', async () => {
  const { follower, viewer, renderer, files, feed, emit, flush, cleanup } = followHarness();
  try {
    const plate = golf.Part.cuboid(10, 10, 5);
    plate.set_name('plate');
    const plateSplit = await splitTransfer(
      golf.export_transfer(new golf.Group('plate').with_part(plate), 0.1, 15),
    );
    const bracketSplit = await splitTransfer(
      golf.export_transfer(new golf.Group('bracket').with_part(plate), 0.1, 15),
    );
    const beforePiece = golf.Part.cuboid(8, 8, 5);
    beforePiece.set_name('before');
    const keptPiece = golf.Part.cuboid(8, 8, 5);
    keptPiece.set_name('kept[0]');
    const addedPiece = golf.Part.cuboid(2, 10, 5);
    addedPiece.set_name('added[0]');
    const chgSplit = await splitTransfer(
      golf.export_transfer(
        new golf.Group('change').with_part(beforePiece).with_part(keptPiece).with_part(addedPiece),
        0.1,
        15,
      ),
    );
    for (const [k, v] of [...plateSplit.files, ...bracketSplit.files, ...chgSplit.files])
      files.set(k, v);

    const fpPlate = '1'.repeat(64);
    const fpBracket = '2'.repeat(64);
    const fpStand = '3'.repeat(64);
    const plateModel = await viewer.load(await feed.partBlob(plateSplit.indexSha), {
      parts: (sha) => feed.partBlob(sha),
    });
    const bracketModel = await viewer.load(await feed.partBlob(bracketSplit.indexSha), {
      parts: (sha) => feed.partBlob(sha),
    });
    const byTarget = new Map([
      [`plate:${fpPlate}`, plateModel],
      [`bracket:${fpBracket}`, bracketModel],
    ]);
    follower.presented(
      {
        models: {
          plate: { fingerprint: fpPlate },
          bracket: { fingerprint: fpBracket },
          stand: { fingerprint: fpStand },
        },
        reports: {},
      },
      { plate: fpPlate, bracket: fpBracket, stand: fpStand },
      (t: string, fp: string) => byTarget.get(`${t}:${fp}`),
    );

    // First input finishes comparing as the build finishes; second input is still comparing.
    emit('part_diff', {
      activity: 1,
      target: 'plate',
      fingerprint: fpPlate,
      change: 'new',
      new: plateSplit.rowShas[0],
      uses: [[0, 0]],
    });
    emit('part_diff_done', { activity: 1, target: 'plate', fingerprint: fpPlate, cut: false });
    const finished = {
      id: 1,
      tool: 'build',
      started: 1,
      finished: 2,
      error: false,
      arguments: { entry: 'stand' },
      result: { artifact: 'stand', fingerprint: fpStand },
    };
    feed.state.activities.push(finished);
    emit('activity_finished', { activity: finished });
    await flush();
    assert.deepEqual(follower.runChanges(1), { target: 'plate', parts: 1, on: true });

    // User turns Changes off.
    await follower.setRunChanges(1, false);
    await flush();
    assert.deepEqual(follower.runChanges(1), { target: 'plate', parts: 1, on: false });
    assert.equal(revisionsActive(renderer), false);

    // Second input's changed record and done event arrive later, plus an empty done for a third.
    emit('part_diff', {
      activity: 1,
      target: 'bracket',
      fingerprint: fpBracket,
      change: 'changed',
      old: '4'.repeat(64),
      new: bracketSplit.rowShas[0],
      uses: [[0, 0]],
      blob: chgSplit.indexSha,
      files: [...chgSplit.files.entries()].map(([s, b]) => [s, b.byteLength]),
      method: 'exact',
      added_mm3: 10,
      removed_mm3: 0,
    });
    emit('part_diff_done', { activity: 1, target: 'bracket', fingerprint: fpBracket, cut: false });
    emit('part_diff_done', {
      activity: 1,
      target: 'spacer',
      fingerprint: '5'.repeat(64),
      cut: false,
    });
    await flush();

    assert.equal(follower.runChanges(1)?.parts, 2, 'late target counted in run changes');
    assert.equal(follower.runChanges(1)?.on, false, 'Changes stays off after late records');
    assert.equal(revisionsActive(renderer), false, 'revision slider stays closed while off');

    // Turning Changes back on activates the late target's slider and styles.
    await follower.setRunChanges(1, true);
    await flush();
    assert.equal(follower.runChanges(1)?.on, true, 'Changes turns back on');
    assert.equal(
      revisionsActive(renderer),
      true,
      'revision slider opens when user enables Changes',
    );
  } finally {
    cleanup();
  }
});

test('runChanges waits for every compared target to finish before reporting no geometry changed', async () => {
  const { follower, feed, emit, flush, cleanup } = followHarness();
  try {
    const fpPlate = '1'.repeat(64);
    const fpStand = '2'.repeat(64);
    const build1 = {
      id: 1,
      tool: 'build',
      started: 1,
      finished: 2,
      error: false,
      arguments: { entry: 'stand' },
      result: {
        artifact: 'stand',
        fingerprint: fpStand,
        targets: {
          plate: { status: 'built', fingerprint: fpPlate, snapshot: 'a'.repeat(32) },
          stand: { status: 'built', fingerprint: fpStand, snapshot: 'b'.repeat(32) },
        },
      },
    };
    feed.state.activities.push(build1);
    emit('activity_finished', { activity: build1 });
    emit('part_diff_done', { activity: 1, target: 'plate', fingerprint: fpPlate, cut: false });
    await flush();

    assert.equal(
      follower.runChanges(1),
      undefined,
      'no zero-change result while stand comparison is still pending',
    );
    const entry1 = history.runEntries(history.historyRows([build1], { now: 3 }))[0];
    const pendingCard = history.runCard(entry1, { now: 3, changes: follower.runChanges(1) });
    assert.equal(
      pendingCard.line.includes('No geometry changed'),
      false,
      'card does not say No geometry changed while stand is pending',
    );

    // Once stand also finishes with no changes, zero-change message appears.
    emit('part_diff_done', { activity: 1, target: 'stand', fingerprint: fpStand, cut: false });
    await flush();
    assert.equal(follower.runChanges(1)?.parts, 0);
    const doneCard = history.runCard(entry1, { now: 3, changes: follower.runChanges(1) });
    assert.equal(
      doneCard.line.endsWith(' · No geometry changed'),
      true,
      'card says No geometry changed once every compared target is done',
    );

    // Without result.targets, an input finishing with 0 changes also waits for the main target.
    const build2 = {
      id: 2,
      tool: 'build',
      started: 4,
      finished: 5,
      error: false,
      arguments: { entry: 'stand' },
      result: { artifact: 'stand', fingerprint: fpStand },
    };
    feed.state.activities.push(build2);
    emit('activity_finished', { activity: build2 });
    emit('part_diff_done', { activity: 2, target: 'plate', fingerprint: fpPlate, cut: false });
    await flush();
    assert.equal(
      follower.runChanges(2),
      undefined,
      'without result.targets, waits for main target done event too',
    );
    emit('part_diff_done', { activity: 2, target: 'stand', fingerprint: fpStand, cut: false });
    await flush();
    assert.equal(follower.runChanges(2)?.parts, 0);
  } finally {
    cleanup();
  }
});

test('failed removed part exposes its name and reason in runChanges and the run card', async () => {
  const { follower, viewer, files, feed, emit, flush, cleanup } = followHarness();
  try {
    const plate = golf.Part.cuboid(10, 10, 5);
    plate.set_name('plate');
    const split = await splitTransfer(
      golf.export_transfer(new golf.Group('stand').with_part(plate), 0.1, 15),
    );
    for (const [k, v] of split.files) files.set(k, v);
    const fp = '7'.repeat(64);
    const saved = await viewer.load(await feed.partBlob(split.indexSha), {
      parts: (sha) => feed.partBlob(sha),
    });
    follower.presented(
      { models: { stand: { fingerprint: fp } }, reports: {} },
      { stand: fp },
      (_t: string, want: string) => (want === fp ? saved : undefined),
    );

    const build1 = {
      id: 1,
      tool: 'build',
      started: 1,
      finished: 2,
      error: false,
      arguments: { entry: 'stand' },
      result: { artifact: 'stand', fingerprint: fp },
    };
    feed.state.activities.push(build1);
    emit('activity_finished', { activity: build1 });
    emit('part_diff', {
      activity: 1,
      target: 'stand',
      fingerprint: fp,
      change: 'failed',
      old: '8'.repeat(64),
      placements: [[1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1]],
      name: 'stand.bolt',
      reason: 'could not load old part',
    });
    emit('part_diff_done', { activity: 1, target: 'stand', fingerprint: fp, cut: false });
    await flush();

    const changes = follower.runChanges(1);
    assert.deepEqual(changes, {
      target: 'stand',
      parts: 1,
      on: true,
      failures: [{ name: 'stand.bolt', reason: 'could not load old part' }],
    });
    const entry = history.runEntries(history.historyRows([build1], { now: 3 }))[0];
    const card = history.runCard(entry, { now: 3, changes });
    assert.deepEqual(card.failures, ['stand.bolt: could not load old part']);
  } finally {
    cleanup();
  }
});

test('activity_started, activity_updated and activity_finished clear older target diffs listed in activity.targets', async () => {
  const { follower, viewer, files, feed, emit, flush, cleanup } = followHarness();
  try {
    const plate = golf.Part.cuboid(10, 10, 5);
    plate.set_name('plate');
    const pin = golf.Part.cylinder(2, 8);
    pin.set_name('pin');
    const split = await splitTransfer(
      golf.export_transfer(new golf.Group('plate').with_part(plate).with_part(pin), 0.1, 15),
    );
    for (const [k, v] of split.files) files.set(k, v);
    const fp = '4'.repeat(64);
    const saved = await viewer.load(await feed.partBlob(split.indexSha), {
      parts: (sha) => feed.partBlob(sha),
    });
    follower.presented(
      { models: { plate: { fingerprint: fp } }, reports: {} },
      { plate: fp },
      (_t: string, want: string) => (want === fp ? saved : undefined),
    );
    const savedInstances: Instance[] = [];
    saved.traverse((n) => {
      if ('faceIds' in n) savedInstances.push(n as Instance);
    });
    const pinInst = savedInstances.find((i) => i.name === 'pin');
    assert.ok(pinInst);

    const installDiff = async (activity: number) => {
      emit('part_diff', {
        activity,
        target: 'plate',
        fingerprint: fp,
        change: 'new',
        new: split.rowShas[0],
        uses: [[0, 0]],
      });
      emit('part_diff_done', { activity, target: 'plate', fingerprint: fp, cut: false });
      await flush();
      assert.equal(follower.partMarks('plate', savedInstances).size, 1);
      assert.equal(pinInst.hidden, true);
    };

    // Cleared by activity_updated with plate in activity.targets.
    await installDiff(1);
    emit('activity_updated', {
      activity: {
        id: 2,
        tool: 'analyse',
        started: 2,
        finished: null,
        targets: [{ target: 'plate', state: 'built' }],
      },
    });
    await flush();
    assert.equal(
      follower.partMarks('plate', savedInstances).size,
      0,
      'cleared on activity_updated',
    );
    assert.equal(pinInst.hidden, false);

    // Cleared by activity_finished with plate in activity.targets (e.g. headless/artifact replay).
    await installDiff(2);
    emit('activity_finished', {
      activity: {
        id: 3,
        tool: 'build',
        started: 3,
        finished: 4,
        error: false,
        arguments: { entry: 'assembly' },
        targets: [
          { target: 'plate', state: 'built' },
          { target: 'assembly', state: 'built' },
        ],
        result: { artifact: 'assembly' },
      },
    });
    await flush();
    assert.equal(
      follower.partMarks('plate', savedInstances).size,
      0,
      'cleared on activity_finished',
    );
    assert.equal(pinInst.hidden, false);

    // Cleared by activity_started with plate in activity.targets.
    await installDiff(3);
    emit('activity_started', {
      activity: {
        id: 4,
        tool: 'build',
        started: 5,
        finished: null,
        arguments: { entry: 'assembly' },
        targets: [{ target: 'plate', state: 'building' }],
      },
    });
    await flush();
    assert.equal(
      follower.partMarks('plate', savedInstances).size,
      0,
      'cleared on activity_started',
    );
    assert.equal(pinInst.hidden, false);
  } finally {
    cleanup();
  }
});

test('a checkpoint with an older run does not erase a newer run still streaming', async () => {
  const { follower, viewer, renderer, files, feed, emit, flush, cleanup } = followHarness();
  try {
    const plate = golf.Part.cuboid(10, 10, 5);
    plate.set_name('plate');
    const savedSplit = await splitTransfer(
      golf.export_transfer(new golf.Group('stand').with_part(plate), 0.1, 15),
    );
    const beforePiece = golf.Part.cuboid(8, 8, 5);
    beforePiece.set_name('before');
    const keptPiece = golf.Part.cuboid(8, 8, 5);
    keptPiece.set_name('kept[0]');
    const addedPiece = golf.Part.cuboid(2, 10, 5);
    addedPiece.set_name('added[0]');
    const chgSplit = await splitTransfer(
      golf.export_transfer(
        new golf.Group('change').with_part(beforePiece).with_part(keptPiece).with_part(addedPiece),
        0.1,
        15,
      ),
    );
    for (const [k, v] of [...savedSplit.files, ...chgSplit.files]) files.set(k, v);

    const fp6 = '6'.repeat(64);
    const saved = await viewer.load(await feed.partBlob(savedSplit.indexSha), {
      parts: (sha) => feed.partBlob(sha),
    });
    follower.presented(
      { models: { stand: { fingerprint: fp6 } }, reports: {} },
      { stand: fp6 },
      (_t: string, want: string) => (want === fp6 ? saved : undefined),
    );

    // Run 7 starts and streams a part while still in progress.
    const run7 = {
      id: 7,
      tool: 'build',
      started: 7,
      finished: null,
      arguments: { entry: 'stand' },
    };
    feed.state.activities.push(run7);
    emit('activity_started', { activity: run7 });
    emit('part_shown', {
      activity: 7,
      target: 'stand',
      part: 'stand.plate',
      blob: savedSplit.indexSha,
    });
    await flush();
    const streamedBefore = viewer.models.find((m) => m.name !== saved.name);
    assert.ok(streamedBefore, 'run 7 streamed part loaded');
    assert.deepEqual(follower.partOf(streamedBefore), { target: 'stand', path: 'stand.plate' });

    // A state_changed checkpoint still carries run 6's settled part_diffs for stand.
    feed.state.part_diffs = [
      {
        activity: 6,
        target: 'stand',
        fingerprint: fp6,
        change: 'changed',
        old: '1'.repeat(64),
        new: savedSplit.rowShas[0],
        uses: [[0, 0]],
        blob: chgSplit.indexSha,
        files: [...chgSplit.files.entries()].map(([s, b]) => [s, b.byteLength]),
        method: 'exact',
        added_mm3: 10,
        removed_mm3: 0,
      },
    ];
    feed.state.part_diffs_done = [{ activity: 6, target: 'stand', fingerprint: fp6, cut: false }];
    emit('state_changed', {});
    await flush();

    assert.equal(viewer.models.length, 2, 'only saved model and run 7 streamed part shown');
    assert.ok(
      viewer.models.some((m) => m.name === streamedBefore.name),
      'run 7 streamed part kept across older checkpoint',
    );
    assert.equal(revisionsActive(renderer), false, 'run 6 slider not activated over run 7');
  } finally {
    cleanup();
  }
});
