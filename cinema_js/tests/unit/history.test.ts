// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The rows of the stage's history, built from golf-live's records alone.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import * as history from '../../examples/history.js';

// biome-ignore lint/suspicious/noExplicitAny: rows are plain objects of the page's module.
type Row = any;
const lines = (rows: Row[]) => rows.map((row) => history.rowLine(row));

test('runs read as their target, time, phase and outcome', () => {
  const activities = [
    { id: 0, tool: 'build', started: 100, arguments: { entry: 'frame' }, phase: 'script' },
    { id: 1, tool: 'analyse', started: 105, arguments: {} },
    { id: 2, tool: 'build', started: 90, finished: 93, error: true, arguments: {} },
    {
      id: 3,
      tool: 'build',
      started: 80,
      finished: 92,
      error: false,
      arguments: { entry: 'stand.py:build' },
      result: { artifact: 'stand' },
    },
    {
      id: 4,
      tool: 'analyse',
      started: 94,
      finished: 96,
      error: false,
      arguments: { entry: 'size' },
      result: { passed: false, checks: [{ name: 'fits', passed: false }] },
    },
  ];
  const rows = history.historyRows(activities, {
    now: 175,
    live: new Map([['1', { target: 'loads', parts: new Set(), queries: [] }]]),
  });
  assert.deepEqual(
    rows.map((row: Row) => row.key),
    ['3', '2', '4', '0', '1'],
    'oldest first, by when they started',
  );
  assert.deepEqual(lines(rows), [
    'Built stand · 12 s',
    'Build failed · 3 s',
    'Analysed size · 2 s · Checks failed',
    'Building frame · 1 min 15 s · script',
    'Analysing loads · 1 min 10 s',
  ]);
  assert.equal(rows[3].running, true);
  assert.equal(rows[1].failed, true);
  assert.deepEqual(rows[2].details, [{ text: 'Failed: fits', error: true }]);
  assert.equal(
    history.rowLine(history.historyRow(activities[0], 110)),
    'Building frame · 10 s · script',
  );
});

test('a run whose docstring ends with a question mark asks the user', () => {
  // golf-live sets `asks` from the whole docstring, which `about` may cut short.
  const asking: Row = history.historyRow(
    {
      id: 0,
      tool: 'build',
      started: 1,
      finished: 2,
      arguments: { entry: 'options' },
      about: '  Which of the two brackets should I keep?\n',
      asks: true,
    },
    3,
  );
  assert.equal(asking.question, true);
  assert.equal(asking.about, 'Which of the two brackets should I keep?');
  const telling: Row = history.historyRow(
    { id: 1, tool: 'build', started: 1, arguments: {}, about: 'Is it? Builds the bracket.' },
    3,
  );
  assert.equal(telling.question, false);
});

test('a run counts the parts and queries it sent, or saved for after a reload', () => {
  const build = { id: 0, tool: 'build', started: 0, finished: 4, arguments: { entry: 'm' } };
  const seen = {
    parts: new Set(['m.base', 'm.frame']),
    queries: [{ call: 'FaceList.highest', line: 'model.py:6', faces: [] }],
  };
  const row: Row = history.historyRow(build, 10, seen);
  assert.equal(history.rowLine(row), 'Built m · 4 s · 2 parts · 1 query');
  assert.equal(row.queries.length, 1, 'the queries the page saw can be shown again');
  // A reloaded page saw nothing: the run's saved counts say what it sent.
  const saved = { ...build, result: { streamed: { parts: 3, queries: 7 } } };
  assert.equal(
    history.rowLine(history.historyRow(saved, 10)),
    'Built m · 4 s · 3 parts · 7 queries',
  );
  assert.equal(history.rowLine(history.historyRow(build, 10)), 'Built m · 4 s');
});

test('renders, queries, exports and comparisons have their own rows; notes have none', () => {
  const activity = [
    { id: 0, tool: 'note', started: 1, finished: 1, arguments: { message: 'hi' } },
    {
      id: 1,
      tool: 'render',
      started: 2,
      finished: 3,
      arguments: {},
      result: { resolved_render: { views: ['front'], section: [[0, 0, 1, 0]] } },
    },
    { id: 2, tool: 'render', started: 3, finished: 4, arguments: { faint: ['a', 'b'] } },
    { id: 3, tool: 'render', started: 4, finished: 5, arguments: {} },
    {
      id: 4,
      tool: 'inspect',
      started: 5,
      finished: 6,
      arguments: { part: 'plate' },
      presentation: { faces: ['F1', 'F2', 'F2', 'F3'] },
    },
    {
      id: 5,
      tool: 'validate',
      started: 6,
      finished: 7,
      arguments: { part: 'plate' },
      result: { valid: true },
    },
    {
      id: 6,
      tool: 'contacts',
      started: 7,
      finished: 8,
      arguments: {},
      result: { contacts: [{}, {}] },
    },
    { id: 7, tool: 'export', started: 8, finished: 9, arguments: { format: 'step', parts: [] } },
    { id: 8, tool: 'compare_assemblies', started: 9, finished: 10, arguments: {} },
    {
      id: 9,
      tool: 'features',
      started: 10,
      finished: 12,
      error: true,
      arguments: { part: 'plate' },
      result: { error: { message: 'no part plate' } },
    },
    { id: 10, tool: 'run', started: 11, arguments: {} },
    { id: 11, tool: 'run', started: 11, finished: 12, arguments: {}, about: 'Prints the mass.' },
  ];
  const rows: Row[] = history.historyRows(activity, { now: 20 });
  assert.deepEqual(lines(rows), [
    'Section · front',
    'Ghost a, b',
    'Viewed · iso',
    'Inspected plate · 3 faces',
    'Validated plate · valid',
    'Contacts · 2 contacts',
    'Exported as STEP',
    'Compared assemblies',
    'Features of plate · Failed',
    'Ran golf run',
  ]);
  assert.deepEqual(
    rows.map((row: Row) => row.kind),
    [
      'render',
      'render',
      'render',
      'query',
      'query',
      'query',
      'export',
      'compare',
      'query',
      'command',
    ],
  );
  assert.deepEqual(rows[8].details, [{ text: 'no part plate', error: true }]);
  assert.equal(rows.at(-1).about, 'Prints the mass.');
});

test('the history shows the latest rows, and says how many older ones it leaves out', () => {
  const activity = Array.from({ length: 205 }, (_, id) => ({
    id,
    tool: 'inspect',
    started: id,
    finished: id + 1,
    arguments: {},
  }));
  const rows = history.historyRows(activity, { now: 300 });
  const latest = history.latestRows(rows);
  assert.equal(history.HISTORY_LIMIT, 200);
  assert.equal(latest.rows.length, 200);
  assert.equal(latest.older, 5);
  assert.equal(latest.rows[0].id, 5, 'the oldest rows are the ones left out');
  assert.equal(latest.rows.at(-1).id, 204, 'the newest row is last');
  assert.equal(history.latestRows(rows, 400).older, 0);
});

test('a hosted page says when it is not live', () => {
  assert.equal(history.statusText('local', { kind: 'live' }), '');
  assert.equal(
    history.statusText('artifact', { kind: 'signed-out' }),
    'Not live: sign in to claude.ai to see updates.',
  );
  assert.equal(
    history.statusText('artifact', { kind: 'live', missing: true }),
    history.ARTIFACT_MISSING_UPDATES,
  );
  assert.equal(
    history.statusText('site', { kind: 'live', missing: true }),
    'Missing update · catching up',
  );
  assert.equal(history.statusText('site', { kind: 'catching-up' }), 'Reconnecting…');
});

test('a run names its target from its saved model or its entry', () => {
  assert.equal(history.runTarget({ arguments: { entry: 'frame' } }), 'frame');
  assert.equal(history.runTarget({ arguments: {}, result: { artifact: 'stand' } }), 'stand');
  assert.equal(history.runTarget({ arguments: {} }), undefined);
  assert.equal(history.aboutText({ about: '  Prints the mass.\n' }), 'Prints the mass.');
  assert.equal(history.aboutText({ about: 42 }), '');
  assert.deepEqual(history.QUERY_TOOLS, ['inspect', 'features', 'contacts', 'validate']);
  assert.equal(history.duration(75), '1 min 15 s');
});

test("a run lists the other targets it built, with each one's state and time", () => {
  const targets = [
    { target: 'stand', state: 'building', started: 101 },
    { target: 'leg', state: 'reused', started: 100, finished: 100 },
    { target: 'top', state: 'built', started: 100, finished: 104 },
    { target: 'rail', state: 'building', started: 104 },
    { target: 'foot', state: 'queued' },
    { target: 'odd', state: 'unknown' },
  ];
  const activity = {
    id: 0,
    tool: 'build',
    started: 99,
    arguments: { entry: 'stand' },
    targets,
  };
  const [row] = history.historyRows([activity], { now: 110 });
  assert.deepEqual(
    row.targets.map((target: Row) => [target.target, target.text, target.seconds]),
    [
      ['leg', 'Reused', 0],
      ['top', 'Built', 4],
      ['rail', 'Building', 6],
      ['foot', 'Queued', undefined],
      ['odd', 'Queued', undefined],
    ],
  );
  assert.equal(
    history.targetsSummary(row.targets),
    '5 targets · 1 building · 2 queued · 1 built · 1 reused',
  );

  // A finished run keeps its list; a target that was building when the run failed failed, and one
  // it never reached was skipped.
  const failed = {
    ...activity,
    finished: 105,
    error: true,
    targets: [
      { target: 'leg', state: 'reused', started: 100, finished: 100 },
      { target: 'rail', state: 'failed', started: 101, finished: 105 },
      { target: 'top', state: 'skipped', finished: 105 },
    ],
  };
  const [done]: Row[] = history.historyRows([failed], { now: 200 });
  assert.equal(history.targetsSummary(done.targets), '3 targets · 1 failed · 1 reused · 1 skipped');
  assert.equal(done.targets[1].seconds, 4);
  assert.equal(done.targets[2].text, 'Skipped');

  // A run that built only its own target has no list.
  const alone = { ...activity, targets: [{ target: 'stand', state: 'built' }] };
  assert.deepEqual(history.historyRows([alone])[0].targets, []);
});

test('a run with no entry is named by the first target golf live lists, not listed again', () => {
  const activity = {
    id: 0,
    tool: 'build',
    started: 99,
    arguments: {},
    targets: [
      { target: 'stand', state: 'building', started: 100 },
      { target: 'leg', state: 'built', started: 100, finished: 101 },
    ],
  };
  const [row] = history.historyRows([activity], { now: 102 });
  assert.equal(row.title, 'Building stand');
  assert.deepEqual(
    row.targets.map((target: Row) => target.target),
    ['leg'],
  );
  assert.equal(row.time, '3 s', 'a row says how long it ran in its own field too');
});

/** A finished command of `tool` on `target`, started at `started`, with the targets it lists. */
const work = (id: number, tool: string, target: string, listed?: string[]) => ({
  id,
  tool,
  started: id,
  finished: id + 0.5,
  error: false,
  arguments: tool === 'build' ? { entry: target } : { artifact: target },
  presentation: tool === 'inspect' ? { artifact: target, faces: ['Face(1v1)'] } : {},
  result: tool === 'build' ? { artifact: target } : {},
  ...(listed ? { targets: listed.map((name) => ({ target: name, state: 'built' })) } : {}),
});

test('targets are connected through the targets runs list, in either direction', () => {
  const trees = history.targetTrees([
    work(0, 'build', 'machine', ['machine', 'frame', 'gantry']),
    work(1, 'build', 'gantry', ['gantry', 'rail']),
    work(2, 'build', 'lamp', ['lamp']),
  ]);
  assert.equal(trees.connected('frame', 'machine'), true, 'an input and the assembly');
  assert.equal(trees.connected('rail', 'machine'), true, 'through gantry');
  assert.equal(trees.connected('rail', 'frame'), true, 'two inputs of one assembly');
  assert.equal(trees.connected('lamp', 'machine'), false);
  assert.equal(trees.known('lamp'), true);
  // Nothing says how a target no run listed is connected, so it is taken as connected.
  assert.equal(trees.known('shelf'), false);
  assert.equal(trees.connected('shelf', 'lamp'), true);
});

test('work on another target tree clears the models shown; connected work keeps them', () => {
  const entries = ['machine', 'gantry', 'lamp', 'other'];
  const shown = (...activities: object[]) =>
    [...(history.focusSteps(activities, entries).shown ?? [])].sort();
  // No work on a project model yet: every model shows.
  assert.equal(history.focusSteps([], entries).shown, null);
  const machine = work(0, 'build', 'machine', ['machine', 'gantry', 'frame']);
  // Models no run lists stay, as nothing says they are not connected.
  assert.deepEqual(shown(machine), ['gantry', 'lamp', 'machine', 'other']);
  // Work on a part of the machine keeps the machine.
  const gantry = work(1, 'build', 'gantry', ['gantry', 'rail']);
  assert.deepEqual(shown(machine, gantry), ['gantry', 'lamp', 'machine', 'other']);
  // The lamp, which a run lists alone, is on another tree: work on it clears the machine's.
  const lamp = work(2, 'build', 'lamp', ['lamp']);
  const steps = history.focusSteps([machine, gantry, lamp], entries);
  assert.deepEqual([...(steps.shown ?? [])].sort(), ['lamp', 'other']);
  assert.deepEqual(steps.removed.get('2'), ['machine', 'gantry']);
  assert.equal(steps.latest, '2', 'the newest command on a model, which the page follows');
  // A render of the machine and a query of the gantry bring its tree back.
  assert.deepEqual(shown(machine, gantry, lamp, work(3, 'render', 'machine')), [
    'machine',
    'other',
  ]);
  assert.deepEqual(
    shown(machine, gantry, lamp, work(3, 'render', 'machine'), work(4, 'inspect', 'gantry')),
    ['gantry', 'machine', 'other'],
  );
  // A run whose target is not one of the project's models, and a running query, change nothing.
  assert.equal(history.workTarget({ ...work(5, 'inspect', 'lamp'), finished: null }), undefined);
  const script = work(6, 'build', 'probe.py:run', ['probe.py:run']);
  assert.deepEqual(shown(machine, gantry, lamp, script), ['lamp', 'other']);
});

test('finished rows other than the newest fold to one line until the user opens them', () => {
  const rows = history.historyRows([
    { id: 0, tool: 'build', started: 1, finished: 2, error: false, arguments: { entry: 'a' } },
    { id: 1, tool: 'render', started: 3, finished: 4, error: false, arguments: {} },
    { id: 2, tool: 'build', started: 5, arguments: { entry: 'b' } },
  ]);
  const [built, rendered, running] = rows;
  assert.equal(history.rowFolded(built, false, undefined), true, 'an older finished row folds');
  assert.equal(history.rowFolded(rendered, true, undefined), false, 'the newest row stays open');
  assert.equal(history.rowFolded(running, false, undefined), false, 'a running row stays open');
  assert.equal(history.rowFolded(built, false, true), false, 'the user opened it');
  assert.equal(history.rowFolded(rendered, true, false), true, 'the user folded it');
});

test('a run is named by its script file, else its entry', () => {
  const named = (args: object) => history.scriptName({ tool: 'build', arguments: args });
  assert.equal(named({ entry: 'stand', script: 'src/parts/stand_frame.py' }), 'stand_frame');
  assert.equal(named({ entry: 'tools/probe.py:run' }), 'probe');
  assert.equal(named({ entry: 'stand' }), 'stand');
  assert.equal(history.scriptName({ tool: 'analyse', arguments: {} }), 'analyse');
});

test('a command’s title is the command, then the script or model it worked on', () => {
  const title = (tool: string, args: object, extra = {}) =>
    history.runTitle({ tool, arguments: args, ...extra });
  assert.equal(title('build', { entry: 'drill', script: 'src/drill.py' }), 'build drill');
  assert.equal(title('analyse', { entry: 'checks/clearance.py:run' }), 'analyse clearance');
  assert.equal(title('build', { entry: 'frame' }), 'build frame');
  assert.equal(title('build', {}), 'build');
  assert.equal(title('render', { artifact: 'drill', views: ['iso'] }), 'render drill');
  assert.equal(title('contacts', { parts: ['drill.housing', 'drill.motor'] }), 'contacts drill');
  assert.equal(title('inspect', { part: 'drill.chuck' }), 'inspect drill');
  assert.equal(
    title('compare_assemblies', {}, { result: { artifact: 'drill' } }),
    'compare assemblies drill',
  );
});

test('commands that are not scripts group into one entry until a script runs', () => {
  const done = (id: number, tool: string, started: number, extra = {}) => ({
    id,
    tool,
    started,
    finished: started + 1,
    error: false,
    arguments: {},
    ...extra,
  });
  const rows = history.historyRows(
    [
      done(0, 'contacts', 10, { arguments: { parts: ['stand.block'] } }),
      done(1, 'render', 12, { arguments: { artifact: 'stand' } }),
      done(2, 'contacts', 14, { arguments: { parts: ['stand.pin'] } }),
      done(3, 'build', 20, { arguments: { entry: 'stand', script: 'src/stand.py' } }),
      done(4, 'inspect', 30),
      // Long after the last command: an entry of its own.
      done(5, 'render', 30 + history.GROUP_GAP_SECONDS + 5),
      { ...done(6, 'validate', 30 + history.GROUP_GAP_SECONDS + 8), finished: null },
    ],
    { now: 1000 },
  );
  const entries = history.runEntries(rows);
  assert.deepEqual(
    entries.map((entry: Row) => [entry.kind, entry.name, entry.rows.length]),
    [
      ['commands', 'contacts, render stand', 3],
      ['script', 'build stand', 1],
      ['commands', 'inspect', 1],
      ['commands', 'render, validate', 2],
    ],
  );
  assert.deepEqual(
    entries.map((entry: Row) => history.entryState(entry)),
    ['done', 'done', 'done', 'running'],
  );
});

test('the run card says Connected until something runs, then names it with its state', () => {
  assert.deepEqual(history.statusCard(undefined, 'local', { kind: 'live' }), {
    state: 'connected',
    text: 'Connected',
    quiet: true,
  });
  assert.equal(history.statusCard(undefined, 'local', { kind: 'connecting' }).text, 'Connecting…');
  const [entry] = history.runEntries(
    history.historyRows([
      { id: 0, tool: 'build', started: 1, finished: 2, error: true, arguments: { entry: 'a' } },
    ]),
  );
  assert.deepEqual(history.statusCard(entry, 'local', { kind: 'live' }), {
    state: 'failed',
    text: 'build a',
    quiet: false,
  });
});

test('the run card lists a run’s targets in build order, then its results', () => {
  const running = {
    id: 0,
    tool: 'build',
    started: 100,
    arguments: { entry: 'stand', script: 'src/stand.py' },
    about: 'Builds the stand.',
    targets: [
      { target: 'plate', state: 'built', started: 100, finished: 103 },
      { target: 'leg', state: 'building', started: 103 },
      { target: 'top', state: 'queued' },
      { target: 'stand', state: 'queued' },
    ],
  };
  const card = (activity: object, options = {}) =>
    history.runCard(history.runEntries(history.historyRows([activity], { now: 110 }))[0], {
      now: 110,
      ...options,
    });
  const going = card(running);
  assert.equal(going.state, 'running');
  assert.equal(going.name, 'build stand');
  assert.equal(going.about, 'Builds the stand.');
  assert.equal(going.seconds, 10);
  assert.deepEqual(
    going.steps.map((step: Row) => [step.name, step.state, step.text]),
    [
      ['plate', 'built', 'Built · 3 s'],
      ['leg', 'building', 'Building'],
      ['top', 'queued', 'Queued'],
    ],
  );
  assert.equal(going.targets, 'Building leg · 2 of 3');
  assert.deepEqual(going.results, [], 'no results while it runs');

  const built = {
    ...running,
    finished: 115,
    error: false,
    result: { artifact: 'stand' },
    targets: running.targets.map((target) => ({ ...target, state: 'built', finished: 115 })),
  };
  const queries = Array.from({ length: history.CARD_QUERIES + 2 }, (_, i) => ({
    call: 'faces',
    part: `stand.part${i}`,
    faces: [],
  }));
  const done = card(built, {
    changes: {
      target: 'stand',
      parts: 2,
      on: true,
      failures: [
        { name: 'stand.bolt', reason: 'old part missing' },
        { name: 'stand', reason: '' },
      ],
    },
    queries,
  });
  assert.equal(done.state, 'done');
  assert.deepEqual(done.results[0], { kind: 'changes', text: 'Changes · 2 parts', pressed: true });
  assert.deepEqual(done.failures, ['stand.bolt: old part missing', 'stand: comparison failed']);
  const asked: Row[] = done.results.filter((result: Row) => result.kind === 'query');
  assert.equal(asked.length, history.CARD_QUERIES);
  assert.equal(asked[0].text, 'faces · part2', 'the newest queries');
  assert.deepEqual(done.results.at(-1), { kind: 'more', text: '2 more' });
  // An analysis has no changes button.
  const analysed = card({ ...built, tool: 'analyse' }, { changes: { parts: 2, on: true } });
  assert.equal(analysed.results.length, 0);

  const failed = card({
    ...built,
    error: true,
    result: { error: { message: 'stand.py:12: the leg is too short\nTraceback' } },
  });
  assert.equal(failed.state, 'failed');
  assert.equal(failed.error, 'stand.py:12: the leg is too short');
  assert.equal(done.targets, '3 targets: 3 built');
  assert.deepEqual(failed.results, [{ kind: 'details', text: 'Details' }]);
});

test('the closed list of targets says what builds now, then how they ended', () => {
  const targets = [
    { target: 'plate', state: 'built' },
    { target: 'leg', state: 'reused' },
    { target: 'frame', state: 'building' },
    { target: 'top', state: 'queued' },
  ];
  assert.equal(history.targetsLine(targets, true), 'Building frame · 3 of 4');
  assert.equal(
    history.targetsLine(
      targets.map((target, i) => ({ ...target, state: i === 1 ? 'built' : 'queued' })),
      true,
    ),
    '1 of 4 done',
  );
  assert.equal(
    history.targetsLine(
      [
        { target: 'plate', state: 'built' },
        { target: 'leg', state: 'reused' },
        { target: 'frame', state: 'failed' },
        { target: 'top', state: 'skipped' },
      ],
      false,
    ),
    '4 targets: 1 built, 1 reused, 1 failed, 1 skipped · frame failed',
  );
});

test('the run card of a series of commands gives each one that shows something again', () => {
  const rows = history.historyRows(
    [
      {
        id: 0,
        tool: 'contacts',
        started: 1,
        finished: 2,
        error: false,
        arguments: {},
        result: { contacts: [{}, {}] },
      },
      { id: 1, tool: 'render', started: 3, finished: 4, error: false, arguments: {} },
      {
        id: 2,
        tool: 'export',
        started: 5,
        finished: 6,
        error: false,
        arguments: { format: 'step' },
      },
      { id: 3, tool: 'render', started: 7, error: false, arguments: {} },
    ],
    { now: 9 },
  );
  const model = history.runCard(history.runEntries(rows)[0], { now: 9 });
  assert.equal(model.name, 'contacts, render, export');
  assert.deepEqual(
    model.steps.map((step: Row) => [step.name, step.state, step.action]),
    [
      ['Contacts · 2 contacts', 'built', 'query'],
      ['Viewed · iso', 'built', 'render'],
      ['Exported as STEP', 'built', undefined],
      ['Viewed · iso', 'building', undefined],
    ],
  );
  assert.equal(model.seconds, 8);
});
