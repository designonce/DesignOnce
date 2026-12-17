// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The stage's follower: the Follow agent toggle and how it draws a part's change.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { FakeRenderer } from '../../src/api/fake-renderer.ts';
import type { Instance, Selection } from '../../src/api/model.ts';
import type { InstanceStyle } from '../../src/api/port.ts';
import { Session } from '../../src/api/session.ts';
import { createViewer } from '../../src/api/viewer.ts';
import { directTransport } from '../../src/kernel/client.ts';
import { createKernel } from '../../src/kernel/kernel.ts';
import { dataModuleLoader } from '../../src/kernel/module-loader.ts';
import { golf } from './golf.ts';
import { moduleUrl } from './module-url.ts';

// follow.js without its imports, which need a browser.
const source = readFileSync(new URL('../../examples/follow.js', import.meta.url), 'utf8').replace(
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

test('a change record read again is the same change; another run or blob is not', () => {
  const record = {
    activity: 3,
    target: 'stand',
    part: 'stand.block',
    change: 'changed',
    blob: 'a'.repeat(64),
    location: [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1],
  };
  assert.ok(follow.sameChange(record, JSON.parse(JSON.stringify(record))));
  assert.ok(!follow.sameChange(record, { ...record, activity: 4 }));
  assert.ok(!follow.sameChange(record, { ...record, blob: 'b'.repeat(64) }));
  assert.ok(!follow.sameChange(record, { ...record, change: 'moved' }));
});

test('a change draws added material green and removed material red, as the revision slider does', async () => {
  const { ADDED_COLOR, REMOVED_COLOR } = await import('../../src/api/revisions.ts');
  assert.equal(follow.ADDED_COLOUR, ADDED_COLOR);
  assert.equal(follow.REMOVED_COLOUR, REMOVED_COLOR);
  assert.ok(follow.UNCHANGED_OPACITY <= 0.25, 'kept material is mostly see-through');
  assert.ok(follow.REMOVED_OPACITY > follow.UNCHANGED_OPACITY);
  assert.ok(follow.REMOVED_OPACITY < 1, 'what is behind removed material shows');
  assert.equal(follow.changeRole('kept[0]'), 'kept');
  assert.equal(follow.changeRole('added[12]'), 'added');
  assert.equal(follow.changeRole('removed[1]'), 'removed');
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
    const kept = plate.fork();
    kept.cut(pin);
    kept.set_name('kept[0]');
    const removed = pin.fork();
    removed.set_name('removed[0]');
    // golf live hides the removed cylinder's side face, which lies on the wall of the hole.
    const wall = [removed.faces().to_array()[0].debug_record_key().text()];
    const change = await viewer.load(
      golf.export_transfer(new golf.Group('').with_part(kept).with_part(removed), 0.1, 15),
    );
    const [keptPath, removedPath] = [change.find('kept[0]'), change.find('removed[0]')].map(
      (item) => (item as Instance).path,
    );
    const record = { change: 'changed', hidden: { 'removed[0]': wall } };
    follow.drawChange(change, record);
    await Promise.resolve();
    const keptStyle = last(change.name, keptPath);
    const removedStyle = last(change.name, removedPath);
    assert.ok(keptStyle && removedStyle);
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

test('a render that finishes after a newer one started gets no picture', () => {
  const renders = follow.createRenderOrder();
  assert.equal(renders.finished('1:0'), 0, 'a render from before the page opened');
  assert.equal(renders.latest, 0);
  assert.equal(renders.started('1:1'), 1);
  assert.equal(renders.started('1:2'), 2);
  assert.equal(renders.finished('1:1'), 1);
  assert.notEqual(renders.finished('1:1'), renders.latest, 'an older render is not the latest');
  assert.equal(renders.finished('1:2'), renders.latest);
  assert.equal(renders.finished('1:0'), 0, 'older than every render the page saw start');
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
