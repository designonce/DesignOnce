// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The history over the stage: one line for each command the agent ran, newest first, built from
// golf-live's records alone. A run whose script's docstring ends with a question mark asks the user
// something; the user answers in the chat.

/** A `Blob` as a data URL. */
const dataUrl = (blob) =>
  new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(reader.result);
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(blob);
  });

/** The commands that build or analyse a model by running its script. */
export const RUN_TOOLS = ['build', 'analyse'];
/** The commands that ask about a model's geometry. */
export const QUERY_TOOLS = ['inspect', 'features', 'contacts', 'validate'];
/** The commands the history shows. */
export const HISTORY_TOOLS = [
  ...RUN_TOOLS,
  ...QUERY_TOOLS,
  'render',
  'export',
  'compare_assemblies',
];
/** How many rows the history shows at first, and how many more each "Show older" adds. */
export const HISTORY_LIMIT = 200;
/** How many render pictures the history keeps; older render rows show text only. */
export const THUMBNAIL_LIMIT = 20;
/** The text of a Claude artifact whose records are incomplete. */
export const ARTIFACT_MISSING_UPDATES =
  "Some updates are missing; the page will catch up at golf's next full update.";

/**
 * The model a build or analysis run makes, when its record names it: the saved model of a finished
 * build, else the entry as typed (a project target, or `file.py:function`).
 */
export function runTarget(activity) {
  const named = activity?.result?.artifact ?? activity?.arguments?.entry;
  return typeof named === 'string' && named ? named : undefined;
}

/** The first target a run's `targets` records name: the target the run was asked for. */
const firstTarget = (activity) => {
  const first = Array.isArray(activity?.targets) ? activity.targets[0]?.target : undefined;
  return typeof first === 'string' && first ? first : undefined;
};

/** What a script says it does (`about`, its module docstring as golf-live trims it), or ''. */
export function aboutText(activity) {
  const about = activity?.about;
  return typeof about === 'string' ? about.trim() : '';
}

/** A time in seconds as the history writes it: `12 s`, or `1 min 15 s`. */
export function duration(seconds) {
  const whole = Math.max(0, Math.round(seconds));
  return whole < 60 ? `${whole} s` : `${Math.floor(whole / 60)} min ${whole % 60} s`;
}

/** `1 part`, `3 parts`. */
const counted = (count, one, many = `${one}s`) => `${count} ${count === 1 ? one : many}`;
const names = (value) =>
  (Array.isArray(value) ? value : [value]).filter((item) => typeof item === 'string' && item);

/** What a render shows: its view, its section, or the parts it draws faint or hides. */
export function renderTitle(activity) {
  const request = activity?.result?.resolved_render ?? activity?.arguments ?? {};
  const view = request.views?.[0] ?? activity?.presentation?.view ?? 'iso';
  const named = typeof view === 'string' ? view : 'custom';
  if (request.section?.length) return `Section · ${named}`;
  if (request.faint?.length) return `Ghost ${names(request.faint).join(', ')}`;
  if (request.hidden?.length) return `Hide ${names(request.hidden).join(', ')}`;
  return `Viewed · ${named}`;
}

/** A query's one-line title and its result: `Inspected plate`, `3 faces`. */
function queryLine(activity) {
  const args = activity.arguments ?? {};
  const result = activity.result ?? {};
  const part = names(args.part ?? args.parts).join(', ');
  const of = part ? ` ${part}` : '';
  switch (activity.tool) {
    case 'inspect': {
      const faces = new Set(activity.presentation?.faces ?? []).size;
      return [`Inspected${of}`, faces ? counted(faces, 'face') : ''];
    }
    case 'features':
      return [
        `Features of${of || ' the model'}`,
        Array.isArray(result.features) ? counted(result.features.length, 'feature') : '',
      ];
    case 'validate':
      return [
        `Validated${of}`,
        result.valid === true ? 'valid' : result.valid === false ? 'not valid' : '',
      ];
    default:
      return [
        `Contacts${part ? ` of ${part}` : ''}`,
        Array.isArray(result.contacts) ? counted(result.contacts.length, 'contact') : '',
      ];
  }
}

/** The error message of a failed command's result. */
function errorText(result) {
  const error = result?.error;
  if (typeof error === 'string') return error;
  return typeof error?.message === 'string' ? error.message : '';
}

/**
 * The lines a run's row shows when it is opened: its error, warnings, analysis checks and output.
 * `{ text, error }` each; the output is `{ text, output: true }`.
 */
export function runDetails(activity) {
  const result = activity.result ?? {};
  const lines = [];
  const message = errorText(result);
  if (message) lines.push({ text: message, error: true });
  for (const warning of result.warnings ?? []) lines.push({ text: `Warning: ${warning}` });
  for (const check of result.checks ?? [])
    lines.push({
      text: `${check.passed ? 'Passed' : 'Failed'}: ${check.name}`,
      error: !check.passed,
    });
  if (result.save_error && result.save_error !== message)
    lines.push({ text: result.save_error, error: true });
  if (result.extras_error) lines.push({ text: result.extras_error, error: true });
  if (typeof result.output === 'string' && result.output)
    lines.push({ text: result.output, output: true });
  return lines;
}

/** What each state of a run's sub-target reads as. */
export const TARGET_STATES = {
  queued: 'Queued',
  building: 'Building',
  reused: 'Reused',
  built: 'Built',
  failed: 'Failed',
  skipped: 'Skipped',
};

/**
 * The other targets a run built or reused, from its activity's `targets` records
 * (`{ target, state, started?, finished? }`), in the order golf-live recorded them: `{ target,
 * state, text, seconds }`. The run's own target is left out.
 */
export function targetRows(activity, own, now) {
  const records = Array.isArray(activity?.targets) ? activity.targets : [];
  return records
    .filter((record) => typeof record?.target === 'string' && record.target !== own)
    .map((record) => {
      const state = record.state in TARGET_STATES ? record.state : 'queued';
      const end = record.finished ?? (state === 'building' ? now : undefined);
      const seconds = record.started != null && end != null ? end - record.started : undefined;
      return { target: record.target, state, text: TARGET_STATES[state], seconds };
    });
}

/** The line that sums up a run's sub-targets, such as '3 targets · 1 building'. */
export function targetsSummary(targets) {
  const count = (state) => targets.filter((target) => target.state === state).length;
  return [
    counted(targets.length, 'target'),
    ...['building', 'failed', 'queued', 'built', 'reused', 'skipped']
      .filter((state) => count(state))
      .map((state) => `${count(state)} ${TARGET_STATES[state].toLowerCase()}`),
  ].join(' · ');
}

/**
 * The row of `activity`, or `undefined` for a record the history leaves out (notes, and commands
 * it does not know that say nothing of what they do). `now` is in seconds. `live` gives what the
 * page saw of a run while it was open: `target`, `parts` (part paths) and `queries` (`query`
 * records); a finished run's saved counts (`result.streamed`) count too. A row's `time` is the part
 * of its `status` that says how long it ran, which changes every second while it runs.
 */
export function historyRow(activity, now, live) {
  if (!activity || activity.tool === 'note') return undefined;
  const about = aboutText(activity);
  if (!HISTORY_TOOLS.includes(activity.tool) && !about) return undefined;
  const running = activity.finished == null;
  const failed = !running && activity.error === true;
  const seconds = (activity.finished ?? now) - activity.started;
  const row = {
    key: `${activity.id}`,
    id: activity.id,
    tool: activity.tool,
    started: activity.started,
    running,
    failed,
    about,
    // golf-live reads the whole docstring; `about` keeps only its first lines.
    question: activity.asks === true,
    title: '',
    status: [],
    details: [],
    queries: [],
    target: undefined,
    parts: 0,
    queryCount: 0,
    targets: [],
    time: duration(seconds),
    activity,
  };
  if (RUN_TOOLS.includes(activity.tool)) {
    const build = activity.tool === 'build';
    // A run with no entry builds the project's default target: golf live lists it first.
    const target = runTarget(activity) ?? live?.target ?? firstTarget(activity);
    const what = target ? ` ${target}` : '';
    row.kind = 'run';
    row.target = target;
    row.title = running
      ? `${build ? 'Building' : 'Analysing'}${what}`
      : failed
        ? `${build ? 'Build' : 'Analysis'}${what} failed`
        : `${build ? 'Built' : 'Analysed'}${what}`;
    row.status.push(row.time);
    if (running && activity.phase) row.status.push(activity.phase);
    const passed = activity.result?.passed;
    if (!running && !failed && activity.tool === 'analyse' && typeof passed === 'boolean')
      row.status.push(passed ? 'Passed' : 'Checks failed');
    const saved = activity.result?.streamed ?? {};
    row.parts = Math.max(live?.parts?.size ?? 0, Number(saved.parts) || 0);
    row.queries = [...(live?.queries ?? [])];
    row.queryCount = Math.max(row.queries.length, Number(saved.queries) || 0);
    if (row.parts) row.status.push(counted(row.parts, 'part'));
    if (row.queryCount) row.status.push(counted(row.queryCount, 'query', 'queries'));
    if (!running) row.details = runDetails(activity);
    row.targets = targetRows(activity, target, now);
  } else if (activity.tool === 'render') {
    row.kind = 'render';
    row.title = failed ? 'Render failed' : renderTitle(activity);
  } else if (QUERY_TOOLS.includes(activity.tool)) {
    row.kind = 'query';
    const [title, result] = queryLine(activity);
    row.title = title;
    if (!running && !failed && result) row.status.push(result);
  } else if (activity.tool === 'export') {
    row.kind = 'export';
    const format = typeof activity.arguments?.format === 'string' ? activity.arguments.format : '';
    const parts = names(activity.arguments?.parts).join(', ');
    row.title = `${running ? 'Exporting' : 'Exported'}${parts ? ` ${parts}` : ''}${format ? ` as ${format.toUpperCase()}` : ''}`;
  } else if (activity.tool === 'compare_assemblies') {
    row.kind = 'compare';
    row.title = running ? 'Comparing assemblies' : 'Compared assemblies';
  } else {
    row.kind = 'command';
    row.title = `${running ? 'Running' : 'Ran'} golf ${activity.tool}`;
  }
  if (row.kind !== 'run') {
    if (running) row.status.push(row.time);
    if (failed) {
      row.status.push('Failed');
      const message = errorText(activity.result);
      if (message) row.details = [{ text: message, error: true }];
    }
  }
  return row;
}

/**
 * The rows of every command in `activities`, oldest first. `now` is in seconds; `live` maps an
 * activity id to what the page saw of that run (see `historyRow`).
 */
export function historyRows(activities, { now = Date.now() / 1000, live = new Map() } = {}) {
  const rows = [];
  for (const activity of activities ?? []) {
    const row = historyRow(activity, now, live.get(`${activity?.id}`));
    if (row) rows.push(row);
  }
  return rows.sort((a, b) => a.started - b.started || a.id - b.id);
}

/** The newest `shown` of `rows`, and how many older ones are left out. */
export function latestRows(rows, shown = HISTORY_LIMIT) {
  const older = Math.max(0, rows.length - shown);
  return { rows: rows.slice(older), older };
}

/**
 * The saved model a command works on, by its project target: a run's target, the model a render
 * drew, or the model a finished query asked about; `undefined` for other commands.
 */
export function workTarget(activity) {
  const named = (...values) => values.find((value) => typeof value === 'string' && value);
  if (RUN_TOOLS.includes(activity?.tool)) return runTarget(activity) ?? firstTarget(activity);
  if (activity?.tool === 'render')
    return named(
      activity.arguments?.artifact,
      activity.arguments?.model,
      activity.result?.artifact,
      activity.presentation?.artifact,
    );
  if (QUERY_TOOLS.includes(activity?.tool) && activity.finished != null)
    return named(
      activity.presentation?.artifact,
      activity.result?.artifact,
      activity.arguments?.artifact,
      activity.arguments?.model,
    );
  return undefined;
}

/**
 * Which targets depend on each other, from the runs in `activities`: each run's `targets` records list
 * the target it was asked for and every target that target reads, directly or through others, so
 * they are all connected. `connected(a, b)` says whether a chain of such runs joins `a` and `b`, in
 * either direction. A target no run listed is `known` to no one, and is taken as connected to every
 * target, as nothing says it is not.
 */
export function targetTrees(activities) {
  const parent = new Map();
  const find = (name) => {
    let root = name;
    while (parent.has(root) && parent.get(root) !== root) root = parent.get(root);
    // Shorten the chain for the next look.
    for (let at = name; at !== root; ) {
      const next = parent.get(at);
      parent.set(at, root);
      at = next;
    }
    return root;
  };
  const join = (a, b) => {
    for (const name of [a, b]) if (!parent.has(name)) parent.set(name, name);
    const [ra, rb] = [find(a), find(b)];
    if (ra !== rb) parent.set(rb, ra);
  };
  for (const activity of activities ?? []) {
    if (!RUN_TOOLS.includes(activity?.tool) || !Array.isArray(activity.targets)) continue;
    const listed = activity.targets
      .map((record) => record?.target)
      .filter((name) => typeof name === 'string' && name);
    if (!listed.length) continue;
    const own = [runTarget(activity), activity.arguments?.entry].filter(
      (name) => typeof name === 'string' && name,
    );
    for (const name of [...own, ...listed]) join(listed[0], name);
  }
  const known = (name) => parent.has(name);
  return {
    known,
    connected: (a, b) => a === b || !known(a) || !known(b) || find(a) === find(b),
  };
}

/**
 * The saved models the stage shows, from the commands in `activities`, out of the project's `entries`
 * (its models' and analyses' names): `{ shown, removed }`. `shown` is `null` until a command works
 * on one of them; then each such command, oldest first, keeps the models connected to its target
 * (`targetTrees`) and adds its target, so work on a model of another target tree clears the models
 * shown. `removed` gives, by activity id, the models each command cleared, and `latest` the
 * activity id of the newest such command.
 */
export function focusSteps(activities, entries) {
  const all = new Set(entries);
  const trees = targetTrees(activities);
  const steps = [];
  for (const activity of activities ?? []) {
    const target = workTarget(activity);
    if (target && all.has(target)) steps.push({ key: `${activity.id}`, activity, target });
  }
  steps.sort((a, b) => a.activity.started - b.activity.started || a.activity.id - b.activity.id);
  let shown = null;
  const removed = new Map();
  for (const step of steps) {
    const current = shown ?? all;
    const next = new Set([...current].filter((name) => trees.connected(step.target, name)));
    next.add(step.target);
    const gone = [...current].filter((name) => !next.has(name));
    if (gone.length) removed.set(step.key, gone);
    shown = next;
  }
  return { shown, removed, latest: steps.at(-1)?.key };
}

/**
 * Whether a row shows as one line: a finished row that is not the newest, unless the user opened
 * it. `choice` is what the user chose for the row: `true` open, `false` folded, `undefined` none.
 */
export function rowFolded(row, newest, choice) {
  if (choice !== undefined) return !choice;
  return !row.running && !newest;
}

/** The line of a row: its title and status, joined. */
export const rowLine = (row) => [row.title, ...row.status].join(' · ');

/**
 * How long, in seconds, the agent may wait between two commands that are not scripts for the
 * second to start an entry of its own (`runEntries`).
 */
export const GROUP_GAP_SECONDS = 600;

/** A path's file name without its folder or its extension: `src/stand.py` is `stand`. */
const stem = (path) =>
  path
    .split(/[\\/]/)
    .at(-1)
    .replace(/\.[^.]*$/, '');

/**
 * The name the page gives a build or analysis: its script's file name without the extension
 * (`arguments.script`, which golf records), else the entry as typed, the file of a
 * `file.py:function` entry without its extension, else the target it ran.
 */
export function scriptName(activity) {
  const script = activity?.arguments?.script;
  if (typeof script === 'string' && script) return stem(script);
  const entry = activity?.arguments?.entry;
  if (typeof entry === 'string' && entry) {
    const file = entry.split(':')[0];
    return /\.py$/.test(file) ? stem(file) : entry;
  }
  return runTarget(activity) ?? firstTarget(activity) ?? activity?.tool ?? '';
}

/** The name of a command in a title: `compare_assemblies` is `compare assemblies`. */
const commandName = (tool) => String(tool).replaceAll('_', ' ');

/**
 * What a command worked on, for its title: the script's name (`scriptName`) for a build or
 * analysis; else the model it names, as its target or the first part it names (`drill.housing`
 * is `drill`).
 */
function subjectOf(activity) {
  if (RUN_TOOLS.includes(activity?.tool)) {
    const name = scriptName(activity);
    return name === activity.tool ? '' : name;
  }
  const named = activity?.arguments?.artifact ?? runTarget(activity) ?? firstTarget(activity);
  if (typeof named === 'string' && named) return named;
  const args = activity?.arguments ?? {};
  const part = [args.part, ...(Array.isArray(args.parts) ? args.parts : [])].find(
    (item) => typeof item === 'string' && item,
  );
  return part ? part.split('.')[0] : '';
}

/**
 * A command's title, as the run card and a folded history row show it: the command, then what it
 * worked on. `golf build drill.py` is `build drill`; a build of a target with no script file
 * named, `build frame`; `golf render drill` is `render drill`.
 */
export function runTitle(activity) {
  return [commandName(activity?.tool ?? ''), subjectOf(activity)].filter(Boolean).join(' ');
}

/**
 * The entries of `rows` (`historyRows`), oldest first: one for each build or analysis script
 * (`kind: 'script'`), and one for each series of other commands (`kind: 'commands'`), such as
 * `golf contacts` then `golf render`, which the page treats as one analysis. A series ends where a
 * script runs or the agent waits more than `GROUP_GAP_SECONDS` between two commands. Each entry has
 * its `key`, its `rows`, its `name` (`runTitle` of a script's run, `build drill`; a series' commands
 * and what the latest worked on, `contacts, render drill`),
 * `running`, `failed` (its script failed, or its last command did), `about`, `question` and the
 * `targets` of a script's run (`targetRows`).
 */
export function runEntries(rows) {
  const entries = [];
  for (const row of rows ?? []) {
    const last = entries.at(-1);
    if (row.kind !== 'run' && last?.kind === 'commands') {
      const end = Math.max(...last.rows.map((item) => item.activity.finished ?? Infinity));
      if (!(row.started - end > GROUP_GAP_SECONDS)) {
        last.rows.push(row);
        continue;
      }
    }
    entries.push({
      key: row.kind === 'run' ? row.key : `commands:${row.key}`,
      kind: row.kind === 'run' ? 'script' : 'commands',
      rows: [row],
    });
  }
  return entries.map((entry) => {
    const latest = entry.rows.at(-1);
    const script = entry.kind === 'script';
    return {
      ...entry,
      // A series names its commands, then what the latest worked on: `contacts, render drill`.
      name: script
        ? runTitle(latest.activity)
        : [
            [...new Set(entry.rows.map((row) => commandName(row.tool)))].join(', '),
            subjectOf(latest.activity),
          ]
            .filter(Boolean)
            .join(' '),
      running: entry.rows.some((row) => row.running),
      failed: latest.failed,
      about: script ? latest.about : '',
      question: script && latest.question,
      started: entry.rows[0].started,
      targets: script ? latest.targets : [],
    };
  });
}

/**
 * The line a run card's closed list of sub-targets (`targetRows`) shows: while the run goes, what
 * builds now and how far it got (`Building frame · 3 of 7`); once it ended, how many targets
 * ended each way, and the one that failed (`7 targets: 4 built, 2 reused, 1 skipped · leg
 * failed`).
 */
export function targetsLine(targets, running) {
  const count = targets.length;
  if (running) {
    const at = targets.findIndex((target) => target.state === 'building');
    if (at >= 0) return `Building ${targets[at].target} · ${at + 1} of ${count}`;
    const done = targets.filter((target) => !['queued', 'building'].includes(target.state)).length;
    return `${done} of ${count} done`;
  }
  const states = ['built', 'reused', 'failed', 'skipped', 'queued']
    .map((state) => [state, targets.filter((target) => target.state === state).length])
    .filter(([, n]) => n)
    .map(([state, n]) => `${n} ${TARGET_STATES[state].toLowerCase()}`);
  const failed = targets.find((target) => target.state === 'failed');
  return `${counted(count, 'target')}: ${states.join(', ')}${failed ? ` · ${failed.target} failed` : ''}`;
}

/** The state an entry's indicator shows: `running`, `failed` or `done`. */
export const entryState = (entry) => (entry.running ? 'running' : entry.failed ? 'failed' : 'done');

/**
 * What a page says of its connection, for `feed.status` on its `feed.host`: nothing on the local
 * server while it is live.
 */
export function statusText(host, status = {}) {
  if (host === 'artifact') {
    if (status.kind === 'signed-out') return 'Not live: sign in to claude.ai to see updates.';
    return status.missing ? ARTIFACT_MISSING_UPDATES : '';
  }
  if (status.missing) return 'Missing update · catching up';
  if (status.kind === 'catching-up') return 'Reconnecting…';
  if (status.kind === 'connecting') return 'Connecting…';
  return '';
}

/** The widest screen, in CSS px, on which the cards stack in place of sitting side by side. */
export const NARROW_WIDTH = 700;

/**
 * The colours, fonts and border of the history and the run cards, as the viewer's assembly tree
 * has them (Cinema JS's `REPORT_THEMES`), so the cards beside it look like it.
 */
export const CARD_STYLE = `
:is(.golf-history, .golf-run-card, .golf-sheet, .golf-run-strip) { --h-text: #16181c; --h-muted: #5e5e5f; --h-line: #dfddd8; --h-back: #fffcf5; --h-raised: #f2efe9; --h-hover: #eceae4; --h-ink: #16181c; --h-primary: #1b1fe6; --h-error: #b3332b; --h-ask: #7a5000; --h-pass: #0b5c43; --h-shadow: 1px 1px 0 0 #525355;
  box-sizing: border-box; border: 1px solid var(--h-ink); border-left: 3px solid var(--h-primary); color: var(--h-text); background: var(--h-back); box-shadow: var(--h-shadow); font: 11px/1.45 "Space Grotesk", ui-sans-serif, system-ui, sans-serif; }
:root[data-theme='dark'] :is(.golf-history, .golf-run-card, .golf-sheet, .golf-run-strip) { --h-text: #f6f0e2; --h-muted: #b7b1a5; --h-line: #2b2f37; --h-back: #181a20; --h-raised: #20232a; --h-hover: #262a32; --h-ink: #f6f0e2; --h-primary: #8a91ff; --h-error: #ff7474; --h-ask: #f5c451; --h-pass: #49d8a3; --h-shadow: 1px 1px 0 0 #4c4b4b; }
:is(.golf-history, .golf-run-card, .golf-sheet, .golf-run-strip) button { font: inherit; color: inherit; }
/* A run's state: a spinner while it runs, a check once it succeeded, a cross once it failed. */
.golf-run-state { flex: none; display: inline-block; box-sizing: border-box; width: 12px; height: 12px; vertical-align: -2px; }
.golf-run-state[data-state='running'] { border: 2px solid var(--h-line); border-top-color: var(--h-primary); border-radius: 50%; animation: golf-run-spin .8s linear infinite; }
.golf-run-state[data-state='done']::before { content: '\\2713'; display: block; color: var(--h-pass); font-weight: 700; line-height: 12px; text-align: center; }
.golf-run-state[data-state='failed']::before { content: '\\2715'; display: block; color: var(--h-error); font-weight: 700; line-height: 12px; text-align: center; }
@keyframes golf-run-spin { to { transform: rotate(1turn); } }
@media (prefers-reduced-motion: reduce) { .golf-run-state[data-state='running'] { animation: none; border-top-color: var(--h-line); border-right-color: var(--h-primary); } }
`;

// The history's own look: a card that floats over the view, beside the assembly tree, opened from
// the run status card. It is the history's, not the page's, so a copy of the page made before the
// history existed still shows it.
const STYLE = `${CARD_STYLE}
.golf-history { position: absolute; z-index: 5; top: calc(var(--golf-run-card-bottom, 42px) + 8px); left: 280px; display: flex; flex-direction: column; width: 300px; max-width: calc(100% - 292px); max-height: calc(100% - var(--golf-run-card-bottom, 42px) - 80px); min-height: 0; }
.golf-history:not([data-open]) { display: none; }
.golf-history-head { flex: none; display: flex; align-items: center; gap: 8px; min-height: 26px; padding: 3px 4px 3px 7px; border-bottom: 1px solid var(--h-line); background: var(--h-raised); }
.golf-history-title { font-weight: 600; }
.golf-history-status { flex: 1; min-width: 0; color: var(--h-muted); overflow-wrap: anywhere; }
.golf-history-close { flex: none; width: 20px; height: 20px; margin-left: auto; padding: 0; border: 0; background: none; font-size: 14px !important; line-height: 1; cursor: pointer; }
.golf-history-close:hover { background: var(--h-hover); }
.golf-history-rows { flex: 1; min-height: 0; margin: 0; padding: 0; list-style: none; overflow: auto; scrollbar-width: thin; }
.golf-history-row { position: relative; border-bottom: 1px solid var(--h-line); }
.golf-history-main { display: flex; gap: 8px; width: 100%; padding: 4px 7px; border: 0; background: none; text-align: left; }
button.golf-history-main { cursor: pointer; }
button.golf-history-main:hover { background: var(--h-hover); }
.golf-history-text { display: grid; gap: 1px; min-width: 0; }
.golf-history-about { white-space: pre-line; overflow-wrap: anywhere; }
.golf-history-line { color: var(--h-muted); overflow-wrap: anywhere; }
.golf-history-about + .golf-history-line { font-size: 10px; }
.golf-history-row[data-running] .golf-history-line::before { content: '\\25CF\\00a0'; color: var(--h-primary); }
.golf-history-row[data-failed] .golf-history-line { color: var(--h-error); }
.golf-history-ask { color: var(--h-ask); font-size: 10px; font-weight: 600; text-transform: uppercase; letter-spacing: .03em; }
.golf-history-row[data-question] .golf-history-about { font-weight: 600; }
.golf-history-marks { display: flex; flex-wrap: wrap; gap: 4px; }
.golf-history-mark { padding: 0 4px; border: 1px solid var(--h-line); border-radius: 2px; color: var(--h-muted); font-size: 10px; }
.golf-history-thumb { flex: none; width: 64px; height: 48px; border: 1px solid var(--h-line); object-fit: cover; background: #fff; }
.golf-history-details, .golf-history-targets { padding: 0 7px 4px 14px; color: var(--h-muted); }
:is(.golf-history-details, .golf-history-targets) summary { cursor: pointer; }
.golf-history-details > div { overflow-wrap: anywhere; }
.golf-history-details [data-error] { color: var(--h-error); }
.golf-history-details pre { max-height: 200px; margin: 4px 0; overflow: auto; white-space: pre-wrap; font-size: 10px; }
.golf-history-details button { display: block; padding: 1px 0; border: 0; background: none; text-align: left; cursor: pointer; text-decoration: underline dotted; }
.golf-history-targets ol { margin: 2px 0 0; padding: 0; list-style: none; }
.golf-history-targets li { display: flex; gap: 8px; padding: 1px 4px; }
.golf-history-targets li > :first-child { flex: 1; min-width: 0; overflow-wrap: anywhere; }
.golf-history-targets li[data-state='building'] { color: var(--h-text); background: var(--h-hover); font-weight: 600; }
.golf-history-targets li[data-state='building'] > :first-child::before { content: '\\25CF\\00a0'; color: var(--h-primary); }
.golf-history-targets li[data-state='failed'] { color: var(--h-error); }
.golf-history-older button { width: 100%; padding: 4px; border: 0; color: var(--h-muted) !important; background: none; cursor: pointer; }
.golf-history-empty { padding: 8px 7px; color: var(--h-muted); }
.golf-history-fold { position: absolute; top: 3px; right: 3px; width: 20px; height: 20px; padding: 0; border: 0; color: var(--h-muted) !important; background: none; line-height: 1; cursor: pointer; }
.golf-history-fold:hover { background: var(--h-hover); }
.golf-history-row:has(.golf-history-fold) .golf-history-main { padding-right: 26px; }
/* A folded row is one line: what the script said it does, then the command's line, cut short. */
.golf-history-row[data-folded] .golf-history-main { cursor: pointer; }
.golf-history-row[data-folded] .golf-history-text { display: block; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
.golf-history-row:not([data-folded]) .golf-history-name { display: none; }
.golf-history-row[data-folded] .golf-history-name { color: var(--h-text); }
.golf-history-row[data-folded][data-failed] .golf-history-name { color: var(--h-error); }
.golf-history-row[data-folded] :is(.golf-history-about, .golf-history-line, .golf-history-thumb, .golf-history-ask, .golf-history-marks, .golf-history-details, .golf-history-targets) { display: none; }
/* The history row that a run card's Details opened. */
.golf-history-row[data-revealed] { background: var(--h-hover); }
@media (max-width: ${NARROW_WIDTH}px) {
  .golf-history { left: 12px; right: 12px; width: auto; max-width: none; max-height: 45%; }
}
`;

function addStyle() {
  if (document.querySelector('#golf-history-style')) return;
  const style = document.createElement('style');
  style.id = 'golf-history-style';
  style.textContent = STYLE;
  document.head.append(style);
}

function node(tag, className, text) {
  const element = document.createElement(tag);
  if (className) element.className = className;
  if (text !== undefined) element.textContent = text;
  return element;
}

/** Whether a run's list of sub-targets is open when the user has not opened or closed it. */
const targetsOpenByDefault = (row) => row.targets.some((target) => target.state === 'building');

/**
 * Shows the history of the agent's commands in `element`, from `feed`'s records. `follow`, from
 * `follow.js`, gives the actions of a row: a run frames its model, a render shows the view as the
 * render drew it and a query highlights its faces; it also draws the render pictures. `element`
 * floats over the view as a card; `open` says whether it starts open, and Escape or its close
 * button closes it. `marks` are functions that each give a row's state marks, `[{
 * kind, text, title? }]`, shown under its line; `addMarks(fn)` adds one later and gives a function
 * that removes it. Call `presented()` after the page shows new models, so a render's picture
 * waiting for its model can be drawn, `redraw()` when what the marks say changed, and `dispose()` to
 * remove the history.
 *
 * A finished row other than the newest is folded to one line (`rowFolded`); a click on it, or its
 * arrow, opens it, and the arrow folds it again.
 *
 * Rows are drawn once and kept: a finished command's row is drawn again only when its record, its
 * picture or its marks change; a running one's time changes in place each second. Drawing waits for
 * the next animation frame, so records that come together are drawn once.
 */
export function createHistory({
  feed,
  element,
  follow,
  open = false,
  marks = [],
  clock = globalThis.__liveClock ?? globalThis,
}) {
  addStyle();
  const markers = [...marks];
  element.classList.add('golf-history');
  element.setAttribute('role', 'dialog');
  element.setAttribute('aria-label', 'History');
  const head = node('div', 'golf-history-head');
  // The connection's state, which screen readers say when it changes; the rows are not read out.
  const status = node('span', 'golf-history-status');
  status.setAttribute('role', 'status');
  status.setAttribute('aria-live', 'polite');
  const close = node('button', 'golf-history-close', '\u00d7');
  close.type = 'button';
  close.title = 'Close the history (Escape)';
  close.setAttribute('aria-label', 'Close the history');
  head.append(node('span', 'golf-history-title', 'History'), status, close);
  const list = node('ol', 'golf-history-rows');
  list.setAttribute('aria-label', 'What the agent did');
  element.replaceChildren(head, list);
  /** What is told when the history opens or closes. */
  const openListeners = new Set();
  const setOpen = (value) => {
    if (value === 'open' in element.dataset) return;
    if (value) element.dataset.open = '';
    else delete element.dataset.open;
    if (value) list.scrollTop = 0;
    for (const listener of [...openListeners]) listener(value);
  };
  if (open) element.dataset.open = '';
  close.addEventListener('click', () => setOpen(false));
  // Escape closes the history before anything else on the page takes it.
  const onEscape = (event) => {
    if (event.key !== 'Escape' || !('open' in element.dataset) || event.defaultPrevented) return;
    event.preventDefault();
    setOpen(false);
  };
  globalThis.document?.addEventListener('keydown', onEscape, { capture: true });

  /** What the page saw of each run while it was open, by activity id. */
  const live = new Map();
  /** The rows of finished commands, by their records, which golf-live replaces when they change. */
  const explorationRows = new WeakMap();
  let finishedRows = new WeakMap();
  /**
   * The rows drawn, by key: `{ item, activity, structure, line, times }`. `times` are the elements
   * of a running row whose text is a time, with the function that gives it.
   */
  const drawn = new Map();
  /** The rows the user opened (true) or folded to one line (false). */
  const folds = new Map();
  /** The rows whose details are open. */
  const expanded = new Set();
  /** The rows whose list of sub-targets the user opened (true) or closed (false). */
  const targetsOpen = new Map();
  /** Render pictures by row key: data URLs, newest last. */
  const thumbnails = new Map();
  /** The render rows whose picture was asked for. */
  const asked = new Set();
  /** Counts the feed's generations, so a picture asked for in an earlier one is dropped. */
  let generation = 0;
  let shown = HISTORY_LIMIT;
  let timer;
  let frame;
  let stopped = false;

  const seen = (data) => {
    const key = `${data.activity}`;
    let run = live.get(key);
    if (!run) {
      run = { parts: new Set(), queries: [] };
      live.set(key, run);
    }
    if (typeof data.target === 'string') run.target = data.target;
    return run;
  };
  /** What the page knows of the runs going from the feed's state, as at a snapshot. */
  const seed = () => {
    for (const record of feed.state?.parts_shown ?? []) seen(record).parts.add(record.part);
    for (const record of feed.state?.queries ?? []) seen(record).queries.push(record);
  };
  seed();

  /**
   * Keeps a render's picture as a data URL. golf-live's local page allows images from data URLs
   * but not from `blob:` URLs (its `img-src`), so an object URL would show as a broken image.
   */
  function keepThumbnail(key, url) {
    if (stopped || !url) return;
    thumbnails.delete(key);
    thumbnails.set(key, url);
    while (thumbnails.size > THUMBNAIL_LIMIT) thumbnails.delete(thumbnails.keys().next().value);
    schedule();
  }
  function askThumbnail(row) {
    if (!follow?.renderThumbnail || asked.has(row.key) || row.failed || row.running) return;
    asked.add(row.key);
    const asking = generation;
    Promise.resolve(follow.renderThumbnail(row.activity))
      .then((blob) => (blob ? dataUrl(blob) : undefined))
      .then((url) => {
        // The feed started again since: the picture is of a render that is gone.
        if (asking !== generation) return;
        // No model to draw yet: a later `presented()` asks again.
        if (!url) asked.delete(row.key);
        keepThumbnail(row.key, url);
      })
      .catch((error) => console.warn('golf history:', error));
  }
  /** The newest render without a picture gets one, once its model shows. */
  function thumbnailLatest(rows) {
    const latest = rows.findLast((row) => row.kind === 'render' && !row.running && !row.failed);
    if (latest && !thumbnails.has(latest.key)) askThumbnail(latest);
  }

  function act(row) {
    if (!follow) return;
    if (row.kind === 'run' && row.target) follow.showTarget?.(row.target);
    else if (row.kind === 'render') follow.showRender?.(row.activity, row.key);
    else if (row.kind === 'query') follow.showQuery?.(row.activity);
  }
  const acts = (row) =>
    !row.running &&
    !row.failed &&
    ((row.kind === 'run' && row.target) || row.kind === 'render' || row.kind === 'query');

  /** The marks of `row`, from every marker. */
  function marksOf(row) {
    const out = [];
    for (const marker of markers) {
      try {
        for (const mark of marker(row) ?? [])
          if (mark && typeof mark.text === 'string' && mark.text) out.push(mark);
      } catch (error) {
        console.warn('golf history:', error);
      }
    }
    return out;
  }

  /** Keeps the user's choice to fold `row` or open it; a choice that is the default is dropped. */
  function setFolded(row, newest, folded) {
    if (folded === rowFolded(row, newest, undefined)) folds.delete(row.key);
    else folds.set(row.key, !folded);
    schedule();
  }

  /** The row's element, with the parts of it a running row updates in place. */
  function rowItem(row, rowMarks, folded, newest) {
    const item = node('li', 'golf-history-row');
    if (folded) item.dataset.folded = '';
    item.dataset.key = row.key;
    item.dataset.kind = row.kind;
    item.dataset.tool = row.tool;
    if (row.running) item.dataset.running = '';
    if (row.failed) item.dataset.failed = '';
    if (row.question) item.dataset.question = '';
    const main = node(acts(row) ? 'button' : 'div', 'golf-history-main');
    if (main.tagName === 'BUTTON') {
      main.type = 'button';
      main.title =
        row.kind === 'render'
          ? 'Show the view as the render drew it'
          : row.kind === 'query'
            ? 'Show the faces it asked about'
            : 'Show this model';
      main.addEventListener('click', () => act(row));
    }
    // A click on a folded row opens it, and does what the row does.
    if (folded) main.addEventListener('click', () => setFolded(row, newest, false));
    const picture = thumbnails.get(row.key);
    if (picture) {
      const image = node('img', 'golf-history-thumb');
      image.alt = 'The agent’s render';
      image.src = picture;
      main.append(image);
    }
    const text = node('span', 'golf-history-text');
    // Folded, the row shows only its title: `build drill`.
    text.append(node('span', 'golf-history-name', runTitle(row.activity)));
    if (row.about) text.append(node('span', 'golf-history-about', row.about));
    const line = node('span', 'golf-history-line', rowLine(row));
    text.append(line);
    if (row.question) text.append(node('span', 'golf-history-ask', 'Answer in chat'));
    if (rowMarks.length) {
      const box = node('span', 'golf-history-marks');
      for (const mark of rowMarks) {
        const span = node('span', 'golf-history-mark', mark.text);
        if (mark.kind) span.dataset.mark = mark.kind;
        if (mark.title) span.title = mark.title;
        box.append(span);
      }
      text.append(box);
    }
    main.append(text);
    item.append(main);
    // A finished row can be folded to one line and opened again.
    if (!row.running) {
      const fold = node('button', 'golf-history-fold', folded ? '\u25B8' : '\u25BE');
      fold.type = 'button';
      fold.title = folded ? 'Show all of this row' : 'Show this row as one line';
      fold.setAttribute('aria-expanded', String(!folded));
      fold.addEventListener('click', () => setFolded(row, newest, !folded));
      item.append(fold);
    }
    const times = [];
    if (row.targets.length) {
      const targets = node('details', 'golf-history-targets');
      // Open while a sub-target builds, unless the user closed it.
      targets.open = targetsOpen.get(row.key) ?? targetsOpenByDefault(row);
      // Only what the user chose is kept: a list that is as it would be anyway follows the default.
      targets.addEventListener('toggle', () => {
        const current = drawn.get(row.key)?.row ?? row;
        if (targets.open === targetsOpenByDefault(current)) targetsOpen.delete(row.key);
        else targetsOpen.set(row.key, targets.open);
      });
      targets.append(node('summary', undefined, targetsSummary(row.targets)));
      const items = node('ol');
      row.targets.forEach((target, index) => {
        const entry = node('li');
        entry.dataset.state = target.state;
        entry.append(node('span', undefined, target.target));
        entry.append(node('span', undefined, target.text));
        if (target.seconds != null) {
          const time = node('span', undefined, duration(target.seconds));
          entry.append(time);
          if (target.state === 'building')
            times.push([time, (next) => duration(next.targets[index]?.seconds ?? 0)]);
        }
        items.append(entry);
      });
      targets.append(items);
      item.append(targets);
    }
    if (row.details.length || row.queries.length) {
      const details = node('details', 'golf-history-details');
      details.open = expanded.has(row.key);
      details.addEventListener('toggle', () => {
        if (details.open) expanded.add(row.key);
        else expanded.delete(row.key);
      });
      details.append(node('summary', undefined, 'Details'));
      for (const entry of row.details) {
        const part = node(entry.output ? 'pre' : 'div', undefined, entry.text);
        if (entry.error) part.dataset.error = '';
        details.append(part);
      }
      for (const query of row.queries) {
        const button = node(
          'button',
          undefined,
          `${query.call}${query.line ? ` · line ${query.line}` : ''}`,
        );
        button.type = 'button';
        button.title = 'Show the faces it asked about';
        button.addEventListener('click', () => follow?.replayQuery?.(query));
        details.append(button);
      }
      item.append(details);
    }
    return { item, line, times };
  }

  /**
   * What a row shows apart from its times: when this changes, the row is drawn again. Cheap for a
   * finished row, whose record golf-live replaces rather than changes.
   */
  function structure(row, rowMarks, folded) {
    const common = [
      thumbnails.get(row.key) ?? '',
      acts(row),
      rowMarks.map((mark) => mark.text),
      folded,
    ];
    if (!row.running) return JSON.stringify(common);
    return JSON.stringify([
      ...common,
      row.title,
      row.about,
      row.status.filter((part) => part !== row.time),
      row.targets.map((target) => [target.target, target.state]),
      row.queries.length,
    ]);
  }

  /** Every command's row, oldest first; a finished one's from the last time it was read. */
  function allRows(now) {
    const rows = [];
    for (const activity of feed.state?.activities ?? []) {
      if (!activity) continue;
      let row;
      if (activity.finished != null && finishedRows.has(activity)) row = finishedRows.get(activity);
      else {
        row = historyRow(activity, now, live.get(`${activity.id}`));
        if (activity.finished != null) finishedRows.set(activity, row);
      }
      if (row) rows.push(row);
    }
    return rows.sort((a, b) => a.started - b.started || a.id - b.id);
  }

  function draw() {
    if (stopped) return;
    if (frame?.animation !== undefined) globalThis.cancelAnimationFrame?.(frame.animation);
    if (frame?.timer !== undefined) clock.clearTimeout(frame.timer);
    frame = undefined;
    clock.clearTimeout(timer);
    status.textContent = statusText(feed.host, feed.status);
    const all = allRows(Date.now() / 1000);
    const { rows, older } = latestRows(all, shown);
    const items = [];
    const keys = new Set();
    const newestKey = rows.at(-1)?.key;
    // Newest first: a new run goes on top and pushes the earlier ones down.
    for (const row of [...rows].reverse()) {
      keys.add(row.key);
      const rowMarks = marksOf(row);
      const newest = row.key === newestKey;
      const folded = rowFolded(row, newest, folds.get(row.key));
      const shape = structure(row, rowMarks, folded);
      let entry = drawn.get(row.key);
      if (entry?.activity !== row.activity || entry.structure !== shape) {
        entry = {
          ...rowItem(row, rowMarks, folded, newest),
          activity: row.activity,
          structure: shape,
          row,
        };
        drawn.set(row.key, entry);
      } else if (row.running) {
        // Only the times change.
        entry.row = row;
        const text = rowLine(row);
        if (entry.line.textContent !== text) entry.line.textContent = text;
        for (const [time, read] of entry.times) {
          const value = read(row);
          if (time.textContent !== value) time.textContent = value;
        }
      }
      items.push(entry.item);
    }
    for (const key of [...drawn.keys()]) if (!keys.has(key)) drawn.delete(key);
    if (older) {
      const item = node('li', 'golf-history-older');
      const more = node('button', undefined, `Show older (${older})`);
      more.type = 'button';
      more.addEventListener('click', () => {
        shown += HISTORY_LIMIT;
        draw();
      });
      item.append(more);
      items.push(item);
    }
    const exploration = feed.state?.exploration ?? [];
    for (const event of exploration) {
      const cached = explorationRows.get(event);
      if (cached) {
        items.unshift(cached);
        continue;
      }
      const item = node('li', 'golf-history-row golf-history-exploration');
      const groups = event.groups ?? [event];
      const count = groups.reduce((total, g) => total + (g.hits?.length ?? 0), 0);
      const detail = event.kind === 'pick' ? ` · ${count ? `${count} picked` : 'miss'}` : '';
      const button = node(
        'button',
        'golf-history-main',
        event.model +
          (event.session ? ' · Browser ' : ' · CLI ') +
          event.kind +
          detail +
          (event.omitted ? ` · ${event.omitted} omitted` : ''),
      );
      button.type = 'button';
      button.addEventListener('click', () => follow?.replayExploration?.(event));
      item.append(button);
      explorationRows.set(event, item);
      items.unshift(item);
    }
    if (!items.length)
      items.push(node('li', 'golf-history-empty', 'What the agent does with golf shows here.'));
    // Only a list whose items changed is put together again, so a running row's time is all that
    // changes each second.
    const children = list.children;
    if (children.length !== items.length || items.some((item, index) => children[index] !== item))
      list.replaceChildren(...items);
    element.dataset.rows = String(rows.length + exploration.length);
    thumbnailLatest(all);
    if (rows.some((row) => row.running)) timer = clock.setTimeout(schedule, 1000);
  }
  /** Draws at the next animation frame, once for everything that changed before it. */
  function schedule() {
    if (stopped || frame !== undefined) return;
    frame = globalThis.requestAnimationFrame
      ? { animation: globalThis.requestAnimationFrame(() => draw()) }
      : { timer: clock.setTimeout(() => draw(), 16) };
  }

  const unsubscribe = feed.subscribe?.((_source, change) => {
    if (stopped || change?.type === 'pose') return;
    const data = change?.data;
    if (change?.type === 'generation' || change?.type === 'snapshot') {
      // A new run of golf live, or a state read whole: what was kept of the last one goes.
      if (change.type === 'generation') {
        generation += 1;
        expanded.clear();
        folds.clear();
        targetsOpen.clear();
        asked.clear();
        shown = HISTORY_LIMIT;
        thumbnails.clear();
      }
      live.clear();
      drawn.clear();
      finishedRows = new WeakMap();
      seed();
    }
    if (change?.type === 'part_shown' && typeof data?.part === 'string')
      seen(data).parts.add(data.part);
    if (change?.type === 'query' && data && Array.isArray(data.faces))
      seen(data).queries.push(data);
    const activity = data?.activity;
    // A render's picture is drawn when it finishes while the page is open.
    if (
      change?.type === 'activity_finished' &&
      activity?.tool === 'render' &&
      !activity.error &&
      !change.replay
    ) {
      const row = historyRow(activity, Date.now() / 1000);
      if (row) askThumbnail(row);
    }
    schedule();
  });
  draw();

  return {
    /** The history's element. */
    element,
    /** The models the page shows changed: a picture waiting for its model may be drawn now. */
    presented() {
      if (!stopped) thumbnailLatest(allRows(Date.now() / 1000));
    },
    /** Draws the rows again, at the next animation frame: what their marks say changed. */
    redraw: schedule,
    /** Adds a function that gives a row's marks; gives a function that removes it. */
    addMarks(marker) {
      markers.push(marker);
      schedule();
      return () => {
        const index = markers.indexOf(marker);
        if (index >= 0) markers.splice(index, 1);
        schedule();
      };
    },
    get open() {
      return 'open' in element.dataset;
    },
    set open(value) {
      setOpen(Boolean(value));
    },
    /** Calls `listener(open)` when the history opens or closes; gives a function that stops it. */
    onOpenChange(listener) {
      openListeners.add(listener);
      return () => openListeners.delete(listener);
    },
    /** Every command's row, oldest first, as the history draws them (`historyRow`). */
    rows: () => allRows(Date.now() / 1000),
    /** What the page saw of run `id` while it was open: `{ target, parts, queries }`, if anything. */
    live: (id) => live.get(`${id}`),
    /** Opens the history at the row of `key`, unfolded, with its details open. */
    reveal(key) {
      if (stopped) return;
      folds.set(key, true);
      expanded.add(key);
      setOpen(true);
      draw();
      const item = drawn.get(key)?.item;
      if (!item) return;
      for (const other of list.querySelectorAll('[data-revealed]')) delete other.dataset.revealed;
      item.dataset.revealed = '';
      const details = item.querySelector('.golf-history-details');
      if (details) details.open = true;
      item.scrollIntoView?.({ block: 'nearest' });
    },
    dispose() {
      if (stopped) return;
      stopped = true;
      unsubscribe?.();
      globalThis.document?.removeEventListener('keydown', onEscape, { capture: true });
      openListeners.clear();
      clock.clearTimeout(timer);
      if (frame?.animation !== undefined) globalThis.cancelAnimationFrame?.(frame.animation);
      if (frame?.timer !== undefined) clock.clearTimeout(frame.timer);
      thumbnails.clear();
      element.replaceChildren();
      element.classList.remove('golf-history');
    },
  };
}

/** The history button's picture: a clock face with an arrow turning back round it. */
const HISTORY_ICON =
  '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M2.5 8a5.5 5.5 0 1 0 1.6-3.9"/><path d="M2.2 2.2v2.6h2.6"/><path d="M8 5v3.2l2.2 1.4"/></svg>';
/** Where the page keeps whether the user opened a run card's list of sub-targets. */
const TARGETS_OPEN_KEY = 'golf-live-run-targets';
/** How many of a run's recorded queries its card gives a button; the history lists them all. */
export const CARD_QUERIES = 8;

/** The narrowest view with room for the slider (430px) right of the tree and the run card (592px). */
const SLIDER_BESIDE_WIDTH = 592 + 430 + 12;

// The run card's look. Right of the assembly tree, at the top left, the run card, with the history
// under it while it is open. The top centre has the revision slider of a run's changes, while it
// shows, and the agent's labels ("Agent Viewing Geometry") under it. On a narrow screen the run card
// and the history span the view over the tree, and the labels go to the bottom.
const CARDS_STYLE = `${CARD_STYLE}
/* Right of the assembly tree: the run card, and the history under it while it is open. */
.golf-run-card { position: absolute; z-index: 4; top: 12px; left: 280px; display: flex; flex-direction: column; width: 300px; max-width: calc(100% - 292px); max-height: 45%; pointer-events: auto; }
.golf-run-card-head { flex: none; display: flex; align-items: center; gap: 6px; min-height: 26px; padding: 2px 3px 2px 7px; border-bottom: 1px solid var(--h-line); background: var(--h-raised); }
.golf-run-card-name { min-width: 0; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; font-weight: 600; }
.golf-run-card-time { margin-left: auto; color: var(--h-muted); white-space: nowrap; font-variant-numeric: tabular-nums; }
.golf-run-card[data-quiet] .golf-run-card-name { font-weight: 400; color: var(--h-muted); }
.golf-run-card[data-quiet] .golf-run-card-head { border-bottom: 0; }
.golf-run-card-history { flex: none; display: grid; place-items: center; width: 22px; height: 22px; margin-left: auto; padding: 0; border: 1px solid transparent; background: none; cursor: pointer; }
.golf-run-card-time + .golf-run-card-history { margin-left: 0; }
.golf-run-card-history svg { width: 14px; height: 14px; fill: none; stroke: currentColor; stroke-width: 1.6; stroke-linecap: round; stroke-linejoin: round; }
.golf-run-card-history:hover:not(:disabled) { background: var(--h-hover); }
.golf-run-card-history[aria-expanded='true'] { border-color: var(--h-primary); color: var(--h-primary); }
.golf-run-card-history:disabled { opacity: .35; cursor: default; }
.golf-run-card-body { display: grid; gap: 4px; min-height: 0; padding: 4px 7px 6px; overflow: auto; scrollbar-width: thin; }
.golf-run-card-about { white-space: pre-line; overflow-wrap: anywhere; }
.golf-run-card[data-question] .golf-run-card-about { font-weight: 600; }
.golf-run-card-ask { color: var(--h-ask); font-size: 10px; font-weight: 600; text-transform: uppercase; letter-spacing: .03em; }
.golf-run-card-line { color: var(--h-muted); overflow-wrap: anywhere; }
.golf-run-card-steps { display: grid; gap: 1px; margin: 0; padding: 0; list-style: none; }
.golf-run-card-step { display: flex; align-items: center; gap: 6px; width: 100%; min-height: 19px; padding: 0 2px; border: 0; background: none; text-align: left; }
button.golf-run-card-step { cursor: pointer; }
button.golf-run-card-step:hover { background: var(--h-hover); }
.golf-run-card-step-name { flex: 1; min-width: 0; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
.golf-run-card-step-text { flex: none; color: var(--h-muted); font-variant-numeric: tabular-nums; }
.golf-run-card-step[data-state='building'] .golf-run-card-step-name { font-weight: 600; }
.golf-run-card-step[data-state='failed'] { color: var(--h-error); }
.golf-run-card-step[data-state='queued'], .golf-run-card-step[data-state='skipped'] { color: var(--h-muted); }
.golf-run-card-error { color: var(--h-error); overflow-wrap: anywhere; }
.golf-run-card-failures { display: grid; gap: 2px; margin: 0; padding: 0; list-style: none; }
.golf-run-card-failure { color: var(--h-error); overflow-wrap: anywhere; }
.golf-run-card-actions { display: flex; flex-wrap: wrap; gap: 4px; }
.golf-run-card-actions button { min-height: 22px; padding: 1px 8px; border: 1px solid var(--h-line); background: var(--h-raised); cursor: pointer; }
.golf-run-card-actions button:hover { background: var(--h-hover); }
.golf-run-card-actions button[aria-pressed='true'] { border-color: var(--h-primary); color: var(--h-back); background: var(--h-primary); }
.golf-run-card-actions button[aria-pressed='true']::before { content: '\\2713\\00a0'; }
.golf-run-state[data-state='building'] { border: 2px solid var(--h-line); border-top-color: var(--h-primary); border-radius: 50%; animation: golf-run-spin .8s linear infinite; }
.golf-run-state:is([data-state='built'], [data-state='reused'])::before { content: '\\2713'; display: block; color: var(--h-pass); font-weight: 700; line-height: 12px; text-align: center; }
.golf-run-state[data-state='reused']::before { color: var(--h-muted); }
.golf-run-state[data-state='queued'] { border: 1.5px solid var(--h-muted); border-radius: 50%; transform: scale(.7); }
.golf-run-state[data-state='connected']::before { content: ''; display: block; width: 8px; height: 8px; margin: 2px; border-radius: 50%; background: var(--h-pass); }
.golf-run-state[data-state='skipped']::before { content: '\\2013'; display: block; color: var(--h-muted); line-height: 12px; text-align: center; }
/* The sub-targets: one line while closed, the list in build order while open. */
.golf-run-card-targets { border-top: 1px solid var(--h-line); margin: 2px -7px -6px; padding: 3px 7px 4px; color: var(--h-muted); }
.golf-run-card-targets > summary { display: flex; align-items: center; gap: 6px; cursor: pointer; list-style: none; }
.golf-run-card-targets > summary::-webkit-details-marker { display: none; }
.golf-run-card-targets > summary::after { content: '\\25B8'; margin-left: auto; }
.golf-run-card-targets[open] > summary::after { content: '\\25BE'; }
.golf-run-card-targets > summary span { min-width: 0; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
.golf-run-card-targets[data-failed] > summary { color: var(--h-error); }
.golf-run-card-targets .golf-run-card-steps { margin-top: 3px; color: var(--h-text); }
/* The revision slider of a run's changes sits at the top centre; the agent's labels go under it. */
/* Both stay right of the two columns (592px) and centre on the view when it is wide enough. */
#stage .golf-viewer-ui .golf-revisions { top: 12px; bottom: auto; left: max(592px, calc(50% - 215px)); transform: none; width: min(430px, calc(100% - 604px)); }
#stage :is(.golf-scan-label, .golf-status-label) { left: max(50%, 807px) !important; }
#stage:has(.golf-revisions) :is(.golf-scan-label, .golf-status-label) { top: calc(var(--golf-revisions-bottom, 96px) + 8px) !important; }
/* Where the slider does not fit right of the two columns, it is at the bottom centre. */
@media (max-width: ${SLIDER_BESIDE_WIDTH - 1}px) {
  #stage:not([data-phone]) .golf-viewer-ui .golf-revisions { top: auto; bottom: 52px; left: 50%; transform: translateX(-50%); width: min(430px, calc(100% - 24px)); }
  #stage:not([data-phone]):has(.golf-revisions) :is(.golf-scan-label, .golf-status-label) { left: 50% !important; top: auto !important; bottom: 140px; }
}
/* A page without the phone sheet (\`createPhoneSheet\`) stacks the cards on a narrow screen. */
@media (max-width: ${NARROW_WIDTH}px) {
  #stage:not([data-phone]) .golf-run-card { left: 12px; right: 12px; width: auto; max-width: none; max-height: 35%; }
  #stage:not([data-phone]) .golf-viewer-ui .golf-assembly-tree { top: var(--golf-tree-top, 50px); }
  #stage:not([data-phone]) :is(.golf-scan-label, .golf-status-label) { left: 50% !important; top: auto !important; bottom: 56px; }
}
.golf-run-strip { display: none; }
`;

function addCardsStyle() {
  if (document.querySelector('#golf-run-cards-style')) return;
  const style = document.createElement('style');
  style.id = 'golf-run-cards-style';
  style.textContent = CARDS_STYLE;
  document.head.append(style);
}

/** How long an entry ran, or has run so far: from its first command's start to its last's end. */
function entrySeconds(entry, now) {
  const end = entry.running
    ? now
    : Math.max(...entry.rows.map((row) => row.activity.finished ?? row.started));
  return end - entry.started;
}

/** The first line of a failed entry's error, or '' when its records give none. */
function entryError(entry) {
  for (const row of [...entry.rows].reverse())
    for (const line of row.details) if (line.error) return line.text.split('\n')[0];
  return '';
}

/**
 * What the run card's head says (`createRunCards`): `{ state, text, quiet }`. With an entry, its
 * state (`entryState`) and name. While golf live has run nothing, `quiet` is true and the card says
 * "Connected" (`state` `connected`), or the connection's state (`statusText`; a saved Claude
 * artifact: "Saved page") with no `state`.
 */
export function statusCard(entry, host, status) {
  if (entry) return { state: entryState(entry), text: entry.name, quiet: false };
  const connection = statusText(host, status);
  if (connection || host === 'artifact')
    return { state: undefined, text: connection || 'Saved page', quiet: true };
  return { state: 'connected', text: 'Connected', quiet: true };
}

/**
 * What the run card shows of `entry` (`runEntries`) at `now`, in seconds: `{ key, kind, state,
 * name, seconds, about, question, line, steps, results, error, failures }`.
 *
 * - `steps`: a script's sub-targets, in the order they build (`{ name, state, text }`, `state` a
 *   `TARGET_STATES` key), with `targets` the line that sums them up (`targetsLine`), or each
 *   command of a series (`{ name, state, row, action }`, where
 *   `action` is `render` or `query` once it can be shown again).
 * - `results`, once the entry finished: `{ kind: 'changes', text, pressed }` for the changes of a
 *   build (`changes`, from `follow.runChanges`); `{ kind: 'query', text, query }` for each of the
 *   last `CARD_QUERIES` of `queries`, the queries a script made, and `{ kind: 'more', text }` for
 *   the rest; `{ kind: 'details', text }` for a failed entry, whose `error` is its error's first
 *   line.
 * - `failures`: lines naming any part or target whose change comparison failed (`changes.failures`).
 *
 * @param {any} entry
 * @param {{ now?: number, changes?: { target?: string, parts?: number, on?: boolean, failures?: Array<{ name?: string, reason?: string }> }, queries?: any[] }} [options]
 */
export function runCard(entry, { now = Date.now() / 1000, changes, queries = [] } = {}) {
  const latest = entry.rows.at(-1);
  const card = {
    key: entry.key,
    kind: entry.kind,
    state: entryState(entry),
    name: entry.name,
    seconds: entrySeconds(entry, now),
    about: entry.about,
    question: Boolean(entry.question),
    line: '',
    steps: [],
    targets: '',
    results: [],
    error: entry.failed ? entryError(entry) : '',
    failures: [],
  };
  if (entry.kind === 'script') {
    card.line = [latest.title, ...latest.status.filter((part) => part !== latest.time)].join(' · ');
    card.steps = entry.targets.map((target) => ({
      name: target.target,
      state: target.state,
      // A sub-target's time once it is done; the card's own time counts while it runs.
      text:
        target.seconds != null && !['queued', 'building'].includes(target.state)
          ? `${target.text} · ${duration(target.seconds)}`
          : target.text,
    }));
    if (entry.targets.length) card.targets = targetsLine(entry.targets, entry.running);
    if (!entry.running && !entry.failed) {
      if (latest.tool === 'build' && changes && !changes.parts)
        card.line = `${card.line} · No geometry changed`;
      else if (latest.tool === 'build' && changes?.parts) {
        card.results.push({
          kind: 'changes',
          text: `Changes · ${counted(changes.parts, 'part')}`,
          pressed: Boolean(changes.on),
        });
        for (const failure of changes.failures ?? []) {
          const name = typeof failure?.name === 'string' && failure.name ? failure.name : '';
          const reason =
            typeof failure?.reason === 'string' && failure.reason ? failure.reason : '';
          card.failures.push(
            name && reason
              ? `${name}: ${reason}`
              : name
                ? `${name}: comparison failed`
                : reason || 'Comparison failed',
          );
        }
      }
      for (const query of queries.slice(-CARD_QUERIES)) {
        const part = typeof query.part === 'string' ? query.part.split('.').at(-1) : '';
        card.results.push({
          kind: 'query',
          text: [query.call, part].filter(Boolean).join(' · '),
          query,
        });
      }
      if (queries.length > CARD_QUERIES)
        card.results.push({ kind: 'more', text: `${queries.length - CARD_QUERIES} more` });
    }
  } else
    card.steps = entry.rows.map((row) => ({
      name: rowLine(row).replace(` · ${row.time}`, ''),
      state: row.running ? 'building' : row.failed ? 'failed' : 'built',
      row,
      action:
        !row.running && !row.failed && (row.kind === 'render' || row.kind === 'query')
          ? row.kind
          : undefined,
    }));
  if (entry.failed) card.results.push({ kind: 'details', text: 'Details' });
  return card;
}

/** A run's state indicator: `state` is an entry's (`entryState`) or a sub-target's state. */
function stateIcon(state) {
  const icon = node('span', 'golf-run-state');
  icon.dataset.state = state;
  icon.setAttribute('role', 'img');
  icon.setAttribute('aria-label', STATE_LABELS[state] ?? TARGET_STATES[state] ?? state);
  return icon;
}
const STATE_LABELS = {
  running: 'Running',
  done: 'Succeeded',
  failed: 'Failed',
  connected: 'Connected',
};

/**
 * The run card at the top left of `element`, the stage, from `history`'s rows (`createHistory`)
 * grouped into entries (`runEntries`). It shows the latest entry: its name with its state (a
 * spinner, a check or a cross), what its script says it does, its results, and last its
 * sub-targets in the order they build, folded to one line unless the user opens them. Once the
 * entry finishes, it stays until the next one: the changes of a build (`follow.runChanges` and
 * `follow.setRunChanges` turn them and the revision slider on and off), a button for each query a
 * script made (`follow.replayQuery`), each command as a button that shows its render or query
 * again, or the error of a failed run, with a button that opens its row in the history. Before
 * anything ran it says "Connected". It sits right of the assembly tree. Its History button opens
 * and closes `history`, which goes under it.
 *
 * `dispose()` removes the card.
 */
export function createRunCards({
  feed,
  element,
  history,
  follow,
  clock = globalThis.__liveClock ?? globalThis,
}) {
  addCardsStyle();
  const historyButton = node('button', 'golf-run-card-history');
  historyButton.type = 'button';
  historyButton.title = 'Show what the agent ran, newest first';
  historyButton.setAttribute('aria-label', 'History');
  historyButton.setAttribute('aria-expanded', String(history.open));
  historyButton.innerHTML = HISTORY_ICON;
  historyButton.addEventListener('click', () => {
    history.open = !history.open;
  });

  const card = node('section', 'golf-run-card');
  card.setAttribute('aria-label', 'Run');
  // On a phone, one line at the top of the view stands for the card: its state, its title and what
  // builds now. A tap on it opens the sheet (`createPhoneSheet`).
  const strip = node('button', 'golf-run-strip');
  strip.type = 'button';
  strip.title = 'Show the run, the history and the assembly';
  const stripName = node('span', 'golf-run-strip-name');
  const stripLine = node('span', 'golf-run-strip-line');
  strip.append(stripName, stripLine);
  element.append(card, strip);
  const stopOpen = history.onOpenChange((open) => {
    historyButton.setAttribute('aria-expanded', String(open));
    placeLabels();
  });

  /** Whether the user keeps a run's list of sub-targets open; it starts folded to one line. */
  let targetsOpen = false;
  try {
    targetsOpen = localStorage.getItem(TARGETS_OPEN_KEY) === 'open';
  } catch {
    /* No storage in this window. */
  }
  /** The card's structure as last drawn, and the element whose text is its time. */
  let shape;
  let time;
  let timer;
  let frame;
  let stopped = false;
  const resize = globalThis.ResizeObserver ? new ResizeObserver(() => placeLabels()) : undefined;
  resize?.observe(card);
  if (history.element) resize?.observe(history.element);
  /**
   * The history goes under the run card (on a narrow screen the assembly tree under both), and the
   * agent's labels under the revision slider: the stage gets where each ends.
   */
  function placeLabels() {
    const cardBottom = card.offsetTop + card.offsetHeight;
    element.style.setProperty('--golf-run-card-bottom', `${cardBottom}px`);
    const open = history.open && history.element;
    const bottom = open ? history.element.offsetTop + history.element.offsetHeight : cardBottom;
    element.style.setProperty('--golf-tree-top', `${bottom + 8}px`);
    const slider = element.querySelector('.golf-revisions');
    if (slider) {
      const bottom = slider.getBoundingClientRect().bottom - element.getBoundingClientRect().top;
      element.style.setProperty('--golf-revisions-bottom', `${Math.round(bottom)}px`);
    } else element.style.removeProperty('--golf-revisions-bottom');
  }

  /** What a result button does. */
  function act(result, latest) {
    if (result.kind === 'changes') follow?.setRunChanges?.(latest.id, !result.pressed);
    else if (result.kind === 'query') follow?.replayQuery?.(result.query);
    else history.reveal(latest.key);
  }
  const RESULT_TITLES = {
    changes: (result) =>
      result.pressed
        ? 'Hide what this run changed, and the revision slider'
        : 'Show what this run changed, with the revision slider',
    query: (result) =>
      `Show the faces it asked about${result.query.line ? ` (line ${result.query.line})` : ''}`,
    more: () => 'Show every query in the history',
    details: () => 'Open this run in the history',
  };

  /** The card's elements for `model` (`runCard`), and the element whose text is its time. */
  function cardParts(model, entry) {
    const latest = entry.rows.at(-1);
    const head = node('div', 'golf-run-card-head');
    const name = node('span', 'golf-run-card-name', model.name);
    name.title = model.name;
    const seconds = node('span', 'golf-run-card-time', duration(model.seconds));
    head.append(stateIcon(model.state), name, seconds, historyButton);
    const body = node('div', 'golf-run-card-body');
    if (model.about) body.append(node('div', 'golf-run-card-about', model.about));
    if (model.question) body.append(node('div', 'golf-run-card-ask', 'Answer in chat'));
    if (model.line) body.append(node('div', 'golf-run-card-line', model.line));
    if (model.error) body.append(node('div', 'golf-run-card-error', model.error));
    if (model.results.length) {
      const actions = node('div', 'golf-run-card-actions');
      for (const result of model.results) {
        const button = node('button', undefined, result.text);
        button.type = 'button';
        button.dataset.action = result.kind;
        button.title = RESULT_TITLES[result.kind](result);
        if (result.kind === 'changes') button.setAttribute('aria-pressed', String(result.pressed));
        button.addEventListener('click', () => act(result, latest));
        actions.append(button);
      }
      body.append(actions);
    }
    if (model.failures.length) {
      const failures = node('ul', 'golf-run-card-failures');
      failures.setAttribute('aria-label', 'Comparison failures');
      for (const text of model.failures) failures.append(node('li', 'golf-run-card-failure', text));
      body.append(failures);
    }
    if (model.steps.length) {
      const steps = node('ol', 'golf-run-card-steps');
      steps.setAttribute(
        'aria-label',
        model.kind === 'script' ? 'Targets, in the order they build' : 'Commands',
      );
      for (const step of model.steps) {
        const item = node('li');
        const line = node(step.action ? 'button' : 'div', 'golf-run-card-step');
        line.dataset.state = step.state;
        if (step.row) {
          line.dataset.key = step.row.key;
          line.dataset.kind = step.row.kind;
        }
        if (step.action === 'render') {
          line.type = 'button';
          line.title = 'Show the view as the render drew it';
          line.addEventListener('click', () =>
            follow?.showRender?.(step.row.activity, step.row.key),
          );
        } else if (step.action === 'query') {
          line.type = 'button';
          line.title = 'Show what it asked about';
          line.addEventListener('click', () => follow?.showQuery?.(step.row.activity));
        }
        line.append(stateIcon(step.state), node('span', 'golf-run-card-step-name', step.name));
        if (step.text) line.append(node('span', 'golf-run-card-step-text', step.text));
        item.append(line);
        steps.append(item);
      }
      if (model.kind === 'script') {
        // The sub-targets come last, folded to one line unless the user opened them, so the
        // result buttons stay near the top.
        const targets = node('details', 'golf-run-card-targets');
        targets.open = targetsOpen;
        if (model.steps.some((step) => step.state === 'failed')) targets.dataset.failed = '';
        const summary = node('summary');
        summary.append(node('span', undefined, model.targets));
        targets.append(summary, steps);
        targets.addEventListener('toggle', () => {
          targetsOpen = targets.open;
          try {
            localStorage.setItem(TARGETS_OPEN_KEY, targetsOpen ? 'open' : 'closed');
          } catch {
            /* No storage in this window. */
          }
        });
        body.append(targets);
      } else body.append(steps);
    }
    return { parts: [head, body], time: seconds };
  }

  /** What the card shows apart from its time: when this changes, the card is drawn again. */
  const cardShape = (model) =>
    JSON.stringify({
      ...model,
      seconds: undefined,
      steps: model.steps.map(({ row, ...step }) => ({ ...step, row: row?.key })),
      results: model.results.map(({ query, ...result }) => result),
    });

  function draw() {
    if (stopped) return;
    if (frame?.animation !== undefined) globalThis.cancelAnimationFrame?.(frame.animation);
    if (frame?.timer !== undefined) clock.clearTimeout(frame.timer);
    frame = undefined;
    clock.clearTimeout(timer);
    const now = Date.now() / 1000;
    const rows = history.rows();
    const entry = runEntries(rows).at(-1);
    historyButton.disabled = rows.length === 0 && !feed.state?.exploration?.length;
    if (!entry) {
      // Nothing ran yet: one quiet line that says the page is connected.
      const { state, text } = statusCard(undefined, feed.host, feed.status);
      const next = JSON.stringify({ state, text });
      if (next !== shape) {
        shape = next;
        const head = node('div', 'golf-run-card-head');
        head.append(...(state ? [stateIcon(state)] : []), node('span', 'golf-run-card-name', text));
        head.append(historyButton);
        card.replaceChildren(head);
        card.dataset.state = state ?? 'idle';
        card.dataset.quiet = '';
        delete card.dataset.key;
        delete card.dataset.kind;
        delete card.dataset.question;
      }
    } else {
      const latest = entry.rows.at(-1);
      const model = runCard(entry, {
        now,
        changes: entry.running ? undefined : follow?.runChanges?.(latest.id),
        queries: history.live(latest.id)?.queries ?? [],
      });
      const next = cardShape(model);
      if (next !== shape) {
        shape = next;
        const { parts, time: seconds } = cardParts(model, entry);
        card.replaceChildren(...parts);
        time = seconds;
        card.dataset.key = model.key;
        card.dataset.kind = model.kind;
        card.dataset.state = model.state;
        delete card.dataset.quiet;
        if (model.question) card.dataset.question = '';
        else delete card.dataset.question;
      } else time.textContent = duration(model.seconds);
    }
    drawStrip(entry);
    placeLabels();
    if (entry?.running) timer = clock.setTimeout(schedule, 1000);
  }
  function drawStrip(entry) {
    const { state, text } = statusCard(entry, feed.host, feed.status);
    const line =
      entry?.kind === 'script' && entry.targets.length
        ? targetsLine(entry.targets, entry.running)
        : '';
    if (strip.dataset.state !== (state ?? 'idle')) {
      strip.querySelector('.golf-run-state')?.remove();
      if (state) strip.prepend(stateIcon(state));
      strip.dataset.state = state ?? 'idle';
    }
    if (stripName.textContent !== text) stripName.textContent = text;
    if (stripLine.textContent !== line) stripLine.textContent = line;
  }
  function schedule() {
    if (stopped || frame !== undefined) return;
    frame = globalThis.requestAnimationFrame
      ? { animation: globalThis.requestAnimationFrame(() => draw()) }
      : { timer: clock.setTimeout(() => draw(), 16) };
  }
  const unsubscribe = feed.subscribe?.(() => schedule());
  const stopFollow = follow?.onChange?.(() => schedule());
  draw();

  return {
    /** The run card, and the line that stands for it on a phone. */
    card,
    strip,
    /** Draws the cards again, at the next animation frame. */
    redraw: schedule,
    dispose() {
      if (stopped) return;
      stopped = true;
      unsubscribe?.();
      stopFollow?.();
      stopOpen();
      resize?.disconnect();
      clock.clearTimeout(timer);
      if (frame?.animation !== undefined) globalThis.cancelAnimationFrame?.(frame.animation);
      if (frame?.timer !== undefined) clock.clearTimeout(frame.timer);
      card.remove();
      strip.remove();
      for (const name of ['--golf-run-card-bottom', '--golf-tree-top', '--golf-revisions-bottom'])
        element.style.removeProperty(name);
    },
  };
}

/** The screens the phone layout is for: narrow ones, and short ones a finger works. */
export const PHONE_QUERY = `(max-width: ${NARROW_WIDTH}px), (pointer: coarse) and (max-height: 520px)`;
/** The sheet's heights, as parts of the stage's: open and full. */
const SHEET_OPEN = 0.5;
/** The height of the sheet's handle, and of every control a finger works on a phone, in px. */
const TOUCH = 44;

// The phone layout. The view fills the screen; over it only the run strip at the top, the revision
// slider under it while a run's changes show, and the agent's labels under those. The run card, the
// history and the assembly tree are in a sheet at the bottom, under tabs; closed, only its handle
// shows, with the Follow agent button above it.
const PHONE_STYLE = `
#stage[data-phone] :is(.golf-run-card, .golf-history) { position: static; width: auto; max-width: none; max-height: none; box-shadow: none; border: 0; transform: none; }
#stage[data-phone] .golf-history:not([data-open]) { display: flex; }
#stage[data-phone] .golf-run-card-history { display: none; }
#stage[data-phone] .golf-history :is(.golf-history-title, .golf-history-close) { display: none; }
#stage[data-phone] .golf-history-head:not(:has(.golf-history-status:not(:empty))) { display: none; }
#stage[data-phone] .golf-run-strip { position: absolute; z-index: 6; top: 8px; left: 8px; right: 8px; display: flex; align-items: center; gap: 8px; min-height: ${TOUCH}px; padding: 0 12px; border: 1px solid var(--h-ink); border-left: 3px solid var(--h-primary); background: var(--h-back); color: var(--h-text); box-shadow: var(--h-shadow); font: 13px/1.3 'Space Grotesk', system-ui, sans-serif; text-align: left; cursor: pointer; }
#stage[data-phone] .golf-run-strip-name { flex: none; max-width: 55%; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; font-weight: 600; }
#stage[data-phone] .golf-run-strip[data-state='idle'] .golf-run-strip-name, #stage[data-phone] .golf-run-strip[data-state='connected'] .golf-run-strip-name { font-weight: 400; color: var(--h-muted); }
#stage[data-phone] .golf-run-strip-line { flex: 1; min-width: 0; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; color: var(--h-muted); }
#stage[data-phone] .golf-viewer-ui :is(.golf-view-cube, .golf-controls-hint, .golf-measurement-status) { display: none !important; }
#stage[data-phone] .golf-viewer-ui .golf-revisions { top: 60px; bottom: auto; left: 8px; right: 8px; width: auto; transform: none; }
#stage[data-phone] :is(.golf-scan-label, .golf-status-label) { left: 50% !important; top: 60px !important; }
#stage[data-phone]:has(.golf-revisions) :is(.golf-scan-label, .golf-status-label) { top: calc(var(--golf-revisions-bottom, 140px) + 8px) !important; }
#stage[data-phone] .golf-follow-actions { right: 8px; bottom: ${TOUCH + 8}px; }
#stage[data-phone] .golf-follow-actions button, #stage[data-phone] #corner :is(button, summary) { min-height: ${TOUCH}px; min-width: ${TOUCH}px; padding: 0 14px; font-size: 14px; }
#stage[data-phone] #corner { top: auto; right: auto; left: 8px; bottom: ${TOUCH + 8}px; }
#stage[data-phone] .golf-follow-replay { bottom: ${2 * TOUCH + 16}px; }
#stage[data-phone] .golf-follow-replay button { min-height: ${TOUCH}px; }
.golf-sheet { display: none; }
#stage[data-phone] .golf-sheet { position: absolute; z-index: 7; left: 0; right: 0; bottom: 0; display: flex; flex-direction: column; height: ${TOUCH}px; border: 0; border-top: 1px solid var(--h-ink); background: var(--h-back); color: var(--h-text); font: 13px/1.4 'Space Grotesk', system-ui, sans-serif; box-shadow: 0 -2px 8px #0002; transition: height .2s ease; touch-action: none; opacity: 0.999; }
#stage[data-phone] .golf-sheet[data-dragging] { transition: none; }
#stage[data-phone] .golf-sheet[data-state='open'] { height: ${SHEET_OPEN * 100}%; }
#stage[data-phone] .golf-sheet[data-state='full'] { height: calc(100% - 60px); }
.golf-sheet-handle { flex: none; display: grid; place-items: center; height: ${TOUCH}px; border: 0; background: none; cursor: grab; }
.golf-sheet-handle::before { content: ''; width: 40px; height: 5px; border-radius: 3px; background: var(--h-muted); }
.golf-sheet-tabs { flex: none; display: flex; border-bottom: 1px solid var(--h-line); }
.golf-sheet-tabs button { flex: 1; min-height: ${TOUCH}px; border: 0; border-bottom: 3px solid transparent; background: none; color: var(--h-muted); font: inherit; font-weight: 600; cursor: pointer; }
.golf-sheet-tabs button[aria-selected='true'] { color: var(--h-text); border-bottom-color: var(--h-primary); }
.golf-sheet-panel { flex: 1; min-height: 0; display: flex; flex-direction: column; overflow: hidden; }
.golf-sheet-panel > * { flex: 1; min-height: 0; }
.golf-sheet[data-state='closed'] :is(.golf-sheet-tabs, .golf-sheet-panel) { display: none; }
.golf-sheet-panel[hidden] { display: none; }
#stage[data-phone] .golf-sheet .golf-run-card-actions button, #stage[data-phone] .golf-sheet button.golf-run-card-step, #stage[data-phone] .golf-sheet .golf-run-card-targets > summary { min-height: ${TOUCH}px; }
#stage[data-phone] .golf-sheet .golf-history-main { min-height: ${TOUCH}px; }
/* The sheet and the tree are drawn at an opacity just under 1. In the tests' Chromium, a fully opaque
   layer this wide over the view's canvas left an area of the same size, mirrored top to bottom,
   undrawn in the canvas. */
/* The tree stays the viewer's; while the Tree tab shows, it fills the sheet's panel. */
#stage[data-phone] .golf-viewer-ui .golf-assembly-tree { display: none; }
#stage[data-phone][data-sheet-tab='tree']:not([data-sheet-state='closed']) .golf-viewer-ui .golf-assembly-tree { display: flex; z-index: 8; top: calc(100% - var(--golf-sheet-panel, 40%)); left: 0; right: 0; bottom: auto; width: auto; max-width: none; height: var(--golf-sheet-panel, 40%); max-height: none; border: 0; box-shadow: none; font-size: 13px; opacity: 0.999; }
#stage[data-phone] .golf-viewer-ui .golf-assembly-tree .golf-assembly-row { min-height: ${TOUCH}px; }
#stage[data-phone] .golf-viewer-ui .golf-assembly-tree :is(.golf-assembly-eye, .golf-assembly-isolate) { min-width: ${TOUCH}px; min-height: ${TOUCH}px; }
`;

/**
 * Lays out the stage `element` for a phone while the screen matches `PHONE_QUERY` (the stage gets
 * `data-phone`): `cards` (`createRunCards`) show as their strip at the top, and a sheet at the
 * bottom holds, under the tabs Run, History and Tree, the run card, `history` and the viewer's
 * assembly tree. A tap on the strip or the handle opens the sheet, about half the view; dragging the
 * handle opens it to the full view or closes it, and Escape closes it. `dispose()` puts everything
 * back.
 */
export function createPhoneSheet({ element, cards, history }) {
  if (!document.querySelector('#golf-phone-style')) {
    const style = document.createElement('style');
    style.id = 'golf-phone-style';
    style.textContent = PHONE_STYLE;
    document.head.append(style);
  }
  const sheet = node('section', 'golf-sheet');
  sheet.setAttribute('aria-label', 'Run, history and assembly');
  const handle = node('button', 'golf-sheet-handle');
  handle.type = 'button';
  handle.setAttribute('aria-label', 'Show the run, the history and the assembly');
  const tabs = node('div', 'golf-sheet-tabs');
  tabs.setAttribute('role', 'tablist');
  const panels = {};
  const buttons = {};
  for (const [key, label] of [
    ['run', 'Run'],
    ['history', 'History'],
    ['tree', 'Tree'],
  ]) {
    const button = node('button', undefined, label);
    button.type = 'button';
    button.setAttribute('role', 'tab');
    button.dataset.tab = key;
    button.addEventListener('click', () => select(key));
    buttons[key] = button;
    tabs.append(button);
    const panel = node('div', 'golf-sheet-panel');
    panel.setAttribute('role', 'tabpanel');
    panel.dataset.tab = key;
    panels[key] = panel;
  }
  sheet.append(handle, tabs, panels.run, panels.history, panels.tree);
  let tab = 'run';
  let state = 'closed';
  let phone = false;
  const homes = new Map();
  const query = globalThis.matchMedia?.(PHONE_QUERY);

  function setState(next) {
    state = next;
    sheet.dataset.state = next;
    element.dataset.sheetState = next;
    handle.setAttribute('aria-expanded', String(next !== 'closed'));
    measure();
  }
  function select(next) {
    tab = next;
    element.dataset.sheetTab = next;
    for (const [key, button] of Object.entries(buttons)) {
      button.setAttribute('aria-selected', String(key === next));
      panels[key].hidden = key !== next;
    }
    if (phone) history.open = next === 'history';
    measure();
  }
  /** Where the tree, which stays in the viewer's layer, goes: over the sheet's panel. */
  function measure() {
    const panel = panels[tab];
    const height = state === 'closed' ? 0 : panel.getBoundingClientRect().height;
    element.style.setProperty('--golf-sheet-panel', `${Math.round(height)}px`);
  }
  /** Puts `item` into `panel`, remembering where it was. */
  function move(item, panel) {
    if (!item || homes.has(item)) return;
    homes.set(item, { parent: item.parentNode, next: item.nextSibling });
    panel.append(item);
  }
  function apply(next = Boolean(query?.matches)) {
    if (next === phone) return;
    phone = next;
    if (phone) {
      element.dataset.phone = '';
      move(cards.card, panels.run);
      move(history.element, panels.history);
      element.append(sheet);
      select(tab);
      setState('closed');
    } else {
      delete element.dataset.phone;
      delete element.dataset.sheetState;
      delete element.dataset.sheetTab;
      for (const [item, { parent, next }] of homes)
        parent?.insertBefore(item, next?.parentNode === parent ? next : null);
      homes.clear();
      sheet.remove();
      history.open = false;
    }
  }
  const open = () => setState(state === 'closed' ? 'open' : state);
  cards.strip.addEventListener('click', open);

  // The handle: a tap opens or closes; a drag follows the finger, then settles closed, open or full.
  let drag;
  handle.addEventListener('pointerdown', (event) => {
    drag = { y: event.clientY, height: sheet.getBoundingClientRect().height, moved: false };
    handle.setPointerCapture?.(event.pointerId);
  });
  handle.addEventListener('pointermove', (event) => {
    if (!drag) return;
    const dy = event.clientY - drag.y;
    if (!drag.moved && Math.abs(dy) < 6) return;
    drag.moved = true;
    sheet.dataset.dragging = '';
    const limit = element.getBoundingClientRect().height - 60;
    sheet.style.height = `${Math.max(TOUCH, Math.min(limit, drag.height - dy))}px`;
  });
  const end = () => {
    if (!drag) return;
    const { moved } = drag;
    drag = undefined;
    if (!moved) return;
    const height = sheet.getBoundingClientRect().height;
    const whole = element.getBoundingClientRect().height;
    delete sheet.dataset.dragging;
    sheet.style.height = '';
    setState(height < whole * 0.25 ? 'closed' : height < whole * 0.75 ? 'open' : 'full');
    dragged = true;
  };
  let dragged = false;
  handle.addEventListener('pointerup', end);
  handle.addEventListener('pointercancel', end);
  handle.addEventListener('click', () => {
    if (dragged) {
      dragged = false;
      return;
    }
    setState(state === 'closed' ? 'open' : 'closed');
  });
  const onEscape = (event) => {
    if (!phone || event.key !== 'Escape' || state === 'closed' || event.defaultPrevented) return;
    event.preventDefault();
    setState('closed');
  };
  globalThis.document?.addEventListener('keydown', onEscape);
  const resize = globalThis.ResizeObserver ? new ResizeObserver(() => measure()) : undefined;
  resize?.observe(sheet);
  const onChange = () => apply();
  query?.addEventListener?.('change', onChange);
  apply();

  return {
    /** The sheet's element. */
    element: sheet,
    /** Whether the sheet is `closed`, `open` or `full`; setting it moves the sheet. */
    get state() {
      return state;
    },
    set state(value) {
      if (['closed', 'open', 'full'].includes(value)) setState(value);
    },
    /** The tab shown: `run`, `history` or `tree`. */
    get tab() {
      return tab;
    },
    set tab(value) {
      if (value in panels) select(value);
    },
    dispose() {
      query?.removeEventListener?.('change', onChange);
      globalThis.document?.removeEventListener('keydown', onEscape);
      resize?.disconnect();
      cards.strip.removeEventListener('click', open);
      apply(false);
    },
  };
}
