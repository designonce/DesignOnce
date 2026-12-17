// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The stage's marks of saved models the agent edits or that are out of date.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { moduleUrl } from './module-url.ts';

// model-state.js without its import of the viewer, which needs a browser.
const source = readFileSync(
  new URL('../../examples/model-state.js', import.meta.url),
  'utf8',
).replace(/^import \{[^}]*\} from '\.\/[a-z-]+\.js';\n/gm, '');
const states = await import(moduleUrl(source, 'model-state.js'));

// biome-ignore lint/suspicious/noExplicitAny: fakes of the viewer's models.
type Any = any;

test('the latest state of each model that is not current, for the model drawn', () => {
  const found = states.modelStates({
    model_states: [
      { model: 'plate', state: 'editing', fingerprint: 'b' },
      { model: 'frame', state: 'current' },
      { state: 'out_of_date' },
    ],
  });
  assert.deepEqual([...found.keys()], ['plate']);
  assert.equal(states.markFor(found.get('plate'), 'b'), 'editing');
  assert.equal(states.markFor(found.get('plate'), 'c'), null, 'a model saved since is not marked');
  assert.equal(states.markFor({ model: 'x', state: 'out_of_date' }, 'c'), 'out_of_date');
  assert.equal(states.markFor({ model: 'x', state: 'unknown' }, 'c'), null);
  assert.equal(states.markFor(undefined, 'c'), null);
  assert.deepEqual(
    states.stateMark({
      model: 'plate',
      state: 'out_of_date',
      reason: 'its input frame is out of date',
      files: ['src/frame.py'],
    }),
    {
      kind: 'out_of_date',
      text: 'Out of date',
      title: 'its input frame is out of date\nsrc/frame.py',
    },
  );
  assert.deepEqual(
    states.stateMark({
      model: 'plate',
      state: 'editing',
      reason: 'src/plate.py changed',
      files: ['src/plate.py'],
    }),
    { kind: 'editing', text: 'Editing', title: 'src/plate.py changed' },
  );
  assert.deepEqual(states.stateMark({ model: 'plate', state: 'maybe_out_of_date' }), {
    kind: 'maybe_out_of_date',
    text: 'May be out of date',
  });
});

/** The grey an out-of-date part with no colour of its own is drawn in. */
const GHOST = states.greyed(undefined);

test('a part that is out of date is drawn in its colour, greyed', () => {
  // Cinema JS's part colour, #a3b9c8, keeps a little of its blue.
  assert.equal(GHOST, '#b1b5b7');
  assert.equal(states.greyed('#a3b9c8'), GHOST);
  // A red part turns grey with a trace of red; a grey one stays as it is.
  assert.equal(states.greyed('#ff0000'), '#674141');
  assert.equal(states.greyed('#808080'), '#808080');
});

/** A model that records its styles, and `own`/`restore` that read and put back its opacity. */
function fakes() {
  const own = (model: Any, keys: string[]) => ({ model, keys, opacity: model.opacity });
  const restored: Any[] = [];
  const restore = (saved: Any, set: Any) => {
    restored.push([saved.model.name, set]);
    if (saved.model.opacity === set.opacity) saved.model.opacity = saved.opacity;
  };
  const model = (name: string, opacity?: number) => {
    const styles: Any[] = [];
    const item: Any = {
      name,
      opacity,
      styles,
      style(options: Any) {
        if (!options) return { opacity: item.opacity };
        styles.push(options);
        item.opacity = options.opacity;
      },
    };
    return item;
  };
  const timers: Array<() => void> = [];
  const clock = {
    setTimeout: (fn: () => void) => timers.push(fn),
    clearTimeout: () => {},
  };
  return { own, restore, restored, model, timers, clock };
}

test('an out-of-date model goes see-through and is put back as it was when it is current', () => {
  const f = fakes();
  const marks = states.createModelMarks({ own: f.own, restore: f.restore, clock: f.clock });
  const plate = f.model('plate', 0.9);
  marks.update(new Map([['plate', { model: plate, mark: 'out_of_date' }]]));
  assert.equal(plate.opacity, states.OUT_OF_DATE_OPACITY);
  // Under every other model, so the parts a build sends draw over it, and its edges see-through
  // with its faces.
  assert.deepEqual(plate.styles, [
    { opacity: states.OUT_OF_DATE_OPACITY, depthMode: states.OUT_OF_DATE_DEPTH, color: GHOST },
  ]);
  assert.equal(states.OUT_OF_DATE_DEPTH, 'underlay');
  // The same mark again changes nothing.
  marks.update(new Map([['plate', { model: plate, mark: 'out_of_date' }]]));
  assert.equal(plate.styles.length, 1);
  marks.update(new Map());
  assert.equal(plate.opacity, 0.9, 'its own opacity comes back');
  assert.deepEqual(f.restored, [
    ['plate', { opacity: states.OUT_OF_DATE_OPACITY, depthMode: 'underlay', color: GHOST }],
  ]);
  // A model that may be out of date keeps its look.
  marks.update(new Map([['plate', { model: plate, mark: 'maybe_out_of_date' }]]));
  assert.equal(plate.styles.length, 1);
  assert.deepEqual([...marks.marks], [['plate', 'maybe_out_of_date']]);
});

test('a model being edited pulses until it is not, and holds still under reduced motion', () => {
  const f = fakes();
  const marks = states.createModelMarks({
    own: f.own,
    restore: f.restore,
    clock: f.clock,
    still: () => false,
  });
  const plate = f.model('plate');
  marks.update(new Map([['plate', { model: plate, mark: 'editing' }]]));
  f.timers.shift()?.();
  f.timers.shift()?.();
  assert.deepEqual(
    plate.styles.map((s: Any) => [s.opacity, s.duration]),
    [
      [states.PULSE_OPACITIES[0], states.PULSE_MS],
      [states.PULSE_OPACITIES[1], states.PULSE_MS],
      [states.PULSE_OPACITIES[0], states.PULSE_MS],
    ],
  );
  // Then out of date: the pulse ends and the model stays see-through.
  marks.update(new Map([['plate', { model: plate, mark: 'out_of_date' }]]));
  const count = plate.styles.length;
  for (const timer of f.timers.splice(0)) timer();
  assert.equal(plate.styles.length, count, 'no pulse after the mark changed');
  assert.equal(plate.opacity, states.OUT_OF_DATE_OPACITY);
  // A new saved model takes the mark; the old one loses it.
  const rebuilt = f.model('plate');
  marks.update(new Map([['plate', { model: rebuilt, mark: 'out_of_date' }]]));
  assert.equal(rebuilt.opacity, states.OUT_OF_DATE_OPACITY);
  marks.clear();
  assert.equal(rebuilt.opacity, undefined);

  const still = states.createModelMarks({
    own: f.own,
    restore: f.restore,
    clock: f.clock,
    still: () => true,
  });
  const frame = f.model('frame');
  still.update(new Map([['frame', { model: frame, mark: 'editing' }]]));
  assert.deepEqual(frame.styles, [{ opacity: states.STILL_PULSE_OPACITY }]);
  assert.equal(f.timers.length, 0);
});

test('a pulse goes from see-through to solid and back until it stops', () => {
  const f = fakes();
  const set: Any[] = [];
  const stop = states.pulse((opacity: number, duration?: number) => set.push([opacity, duration]), {
    clock: f.clock,
    still: () => false,
  });
  f.timers.shift()?.();
  stop();
  for (const timer of f.timers.splice(0)) timer();
  assert.deepEqual(set, [
    [0.25, states.PULSE_MS],
    [1, states.PULSE_MS],
  ]);
  assert.deepEqual(states.PULSE_OPACITIES, [0.25, 1]);
  const still: Any[] = [];
  states.pulse((opacity: number) => still.push(opacity), { clock: f.clock, still: () => true });
  assert.deepEqual(still, [states.STILL_PULSE_OPACITY]);
});

test('pulses on one clock step together, with one timer, and a new one takes their step', () => {
  const f = fakes();
  const a: Any[] = [];
  const b: Any[] = [];
  const stopA = states.pulse((opacity: number) => a.push(opacity), {
    clock: f.clock,
    still: () => false,
  });
  f.timers.shift()?.();
  const stopB = states.pulse((opacity: number) => b.push(opacity), {
    clock: f.clock,
    still: () => false,
  });
  assert.equal(f.timers.length, 1, 'one timer steps both');
  f.timers.shift()?.();
  assert.deepEqual(a, [0.25, 1, 0.25]);
  assert.deepEqual(b, [1, 0.25], 'the new pulse starts at the step the other is at');
  stopA();
  f.timers.shift()?.();
  assert.deepEqual(a, [0.25, 1, 0.25], 'a stopped pulse is not stepped');
  assert.deepEqual(b, [1, 0.25, 1]);
  stopB();
  for (const timer of f.timers.splice(0)) timer();
  assert.deepEqual(b, [1, 0.25, 1], 'with none left, the timer does nothing');
  // A pulse that throws does not stop the others.
  const c: Any[] = [];
  const stopThrow = states.pulse(
    () => {
      throw new Error('gone');
    },
    { clock: f.clock, still: () => false },
  );
  const stopC = states.pulse((opacity: number) => c.push(opacity), {
    clock: f.clock,
    still: () => false,
  });
  f.timers.shift()?.();
  assert.deepEqual(c, [0.25, 1]);
  stopThrow();
  stopC();
});

test('a mark put back keeps an opacity other code set since', () => {
  const f = fakes();
  const marks = states.createModelMarks({ own: f.own, restore: f.restore, clock: f.clock });
  const plate = f.model('plate', 1);
  marks.update(new Map([['plate', { model: plate, mark: 'out_of_date' }]]));
  plate.opacity = 0.2;
  marks.update(new Map());
  assert.equal(plate.opacity, 0.2);
});

test('the tree marks a shown model and the history the latest run that saved it', () => {
  const built = (id: number, target: string, error = false) => ({
    id,
    tool: 'build',
    started: 100 + id,
    finished: 101 + id,
    error,
    arguments: { entry: target },
    result: error ? { error: { message: 'boom' } } : { artifact: target },
  });
  const activities = [
    built(0, 'plate'),
    built(1, 'plate'),
    built(2, 'frame'),
    built(3, 'frame', true),
    { ...built(4, 'plate'), finished: null, result: null },
  ];
  assert.deepEqual(
    [...states.latestRuns(activities)],
    [
      ['plate', 1],
      ['frame', 2],
    ],
  );
  const feed = {
    state: {
      activities,
      model_states: [
        { model: 'plate', state: 'out_of_date', fingerprint: 'p', reason: 'src/plate.py changed' },
        { model: 'frame', state: 'editing', fingerprint: 'old' },
        { model: 'gone', state: 'out_of_date' },
      ],
    },
    subscribe: () => () => {},
  };
  let changes = 0;
  const f = fakes();
  const shown = states.createModelStates({
    feed,
    onChange: () => changes++,
    own: f.own,
    restore: f.restore,
    clock: f.clock,
  });
  shown.presented({}, { plate: 'p', frame: 'new' }, () => undefined);
  assert.ok(changes > 0, 'the tree and the history are told to draw again');
  assert.deepEqual(shown.treeMarks({ target: 'plate' }), [
    { kind: 'out_of_date', text: 'Out of date', title: 'src/plate.py changed' },
  ]);
  assert.deepEqual(shown.treeMarks({ target: 'frame' }), [], 'a model saved since is not marked');
  assert.deepEqual(shown.treeMarks({ name: 'part' }), [], 'a part row has no model state');
  const run = (id: number, target: string, more = {}) => ({
    kind: 'run',
    id,
    target,
    running: false,
    failed: false,
    ...more,
  });
  const marked = (row: Any) => shown.historyMarks(row).map((mark: Any) => mark.text);
  assert.deepEqual(marked(run(0, 'plate')), [], 'an older run of the model');
  assert.deepEqual(marked(run(1, 'plate')), ['Out of date']);
  assert.deepEqual(marked(run(2, 'frame')), ['Editing']);
  assert.deepEqual(marked(run(3, 'frame', { failed: true })), []);
  assert.deepEqual(marked({ kind: 'render', id: 5, target: 'plate' }), []);
  shown.dispose();
});

test('a record that names its parts marks those parts, and a model row counts them', () => {
  const record = {
    model: 'stand',
    state: 'editing',
    fingerprint: 's',
    reason: 'src/stand.py changed',
    parts: [
      { state: 'out_of_date', reason: 'its input plate is out of date', nodes: [[0, 2]] },
      { state: 'editing', reason: 'src/stand.py changed', nodes: [[3, 1]] },
    ],
  };
  const parts = states.partStates(record);
  assert.deepEqual(
    [...parts].map(([path, part]: Any) => [path, part.state]),
    [
      ['/0', 'out_of_date'],
      ['/1', 'out_of_date'],
      ['/3', 'editing'],
    ],
  );
  assert.equal(states.partStates({ state: 'out_of_date' }), null, 'the whole model');
  assert.equal(
    states.partStates({ state: 'out_of_date', parts: [{ state: 'odd', nodes: [[0, 1]] }] }),
    null,
    'a record pages cannot read marks the whole model',
  );
  assert.equal(
    states.partStates({
      state: 'out_of_date',
      parts: [{ state: 'out_of_date', nodes: [[0, states.MAX_PART_NODES + 1]] }],
    }),
    null,
  );
  assert.deepEqual(states.partCountMarks(parts), [
    { kind: 'editing', text: '1 part being edited' },
    { kind: 'out_of_date', text: '2 parts out of date' },
  ]);

  const f = fakes();
  const stand = f.model('stand', 1);
  const nodes = new Map(['/0', '/1', '/2', '/3'].map((path) => [path, f.model(path, 1)]));
  stand.node = (path: string) => {
    const node = nodes.get(path);
    if (!node) throw new Error(`no node ${path}`);
    return node;
  };
  const marks = states.createModelMarks({
    own: f.own,
    restore: f.restore,
    clock: f.clock,
    still: () => false,
  });
  marks.update(new Map([['stand', { model: stand, mark: 'editing', parts }]]));
  assert.deepEqual(stand.styles, [], 'the model itself keeps its look');
  for (const path of ['/0', '/1'])
    assert.deepEqual(nodes.get(path).styles, [
      { opacity: states.OUT_OF_DATE_OPACITY, depthMode: states.OUT_OF_DATE_DEPTH, color: GHOST },
    ]);
  assert.deepEqual(nodes.get('/2').styles, [], 'a current part keeps its look');
  f.timers.shift()?.();
  assert.deepEqual(
    nodes.get('/3').styles.map((s: Any) => s.opacity),
    states.PULSE_OPACITIES,
    'the part being edited pulses',
  );
  // The same parts again change nothing; other parts move the marks.
  marks.update(new Map([['stand', { model: stand, mark: 'editing', parts }]]));
  assert.equal(nodes.get('/0').styles.length, 1);
  const next = states.partStates({
    state: 'out_of_date',
    parts: [{ state: 'out_of_date', nodes: [[2, 1]] }],
  });
  marks.update(new Map([['stand', { model: stand, mark: 'out_of_date', parts: next }]]));
  for (const path of ['/0', '/1']) assert.equal(nodes.get(path).opacity, 1, `${path} is put back`);
  assert.equal(nodes.get('/2').opacity, states.OUT_OF_DATE_OPACITY);
  const count = nodes.get('/3').styles.length;
  for (const timer of f.timers.splice(0)) timer();
  assert.equal(nodes.get('/3').styles.length, count, 'the pulse stopped');
  // A record of the whole model marks the model.
  marks.update(new Map([['stand', { model: stand, mark: 'out_of_date', parts: null }]]));
  assert.equal(nodes.get('/2').opacity, 1);
  assert.equal(stand.opacity, states.OUT_OF_DATE_OPACITY);
  marks.clear();
  assert.equal(stand.opacity, 1);

  const shown = states.createModelStates({
    feed: { state: { model_states: [record] }, subscribe: () => () => {} },
    own: f.own,
    restore: f.restore,
    clock: f.clock,
  });
  shown.presented({}, { stand: 's' }, () => undefined);
  assert.deepEqual(shown.treeMarks({ target: 'stand' }), [
    { kind: 'editing', text: '1 part being edited' },
    { kind: 'out_of_date', text: '2 parts out of date' },
  ]);
  assert.deepEqual(shown.treeMarks({ target: 'stand', path: '/1' }), [
    { kind: 'out_of_date', text: 'Out of date', title: 'its input plate is out of date' },
  ]);
  assert.deepEqual(shown.treeMarks({ target: 'stand', path: '/2' }), [], 'a current part');
  shown.dispose();
});
