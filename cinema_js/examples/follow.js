// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// What the stage does with no action from the agent: it shows the parts a build makes as it makes
// them, each pulsing and over everything while it is being built (until the saved model loads),
// draws the volume each changed part added and removed once its target publishes (`part_diff` and
// `part_diff_done` records), and overlays the agent's camera and picks.
// It shows the target tree the agent works on: work on a target that no run
// connects to the models shown clears them. The history (`history.js`) lists the runs. The page
// follows the agent until the user turns "Follow agent" off, and again once the user turns it on:
// moving the view or selecting does not change it. An agent's camera move waits while the user
// holds a pointer down on the view.

import { endMove, moveCamera } from './camera-move.js';
import { applyRender, ownStyles, restoreOwnStyles } from './cinema.js';
import { focusSteps, QUERY_TOOLS, RUN_TOOLS, runTarget, targetTrees } from './history.js';
import { pulse } from './model-state.js';
import { renderView as firstView, renderCamera } from './render-capture.js';

/** `restoreOwnStyles`, doing nothing once the styled model was removed. */
function restoreStyles(saved, set) {
  try {
    restoreOwnStyles(saved, set);
  } catch (error) {
    if (error?.code !== 'NotFound') throw error;
  }
}

/**
 * The widest view, in CSS px, whose "Showing render" bar goes above the Follow agent button: on a
 * wider one the two fit side by side along the bottom.
 */
export const REPLAY_ABOVE_WIDTH = 640;
/** The colour of the material a change added, as the revision slider draws it (`ADDED_COLOR`). */
export const ADDED_COLOUR = '#2eb842';
/** The colour of the material a change removed. */
export const REMOVED_COLOUR = '#db2924';
/** The opacity of the material a changed part kept, so the changes inside it show. */
export const UNCHANGED_OPACITY = 0.2;
/** The opacity of removed material, so what is behind it still shows. */
export const REMOVED_OPACITY = 0.35;
/** The outline of a changed part whose change golf live could not compute. */
export const CHANGED_OUTLINE = '#e0a100';
/**
 * Where the revision slider of a run's changes starts, between Before (0) and After (1): halfway,
 * where it draws what the run added and removed.
 */
export const COMPARE_POSITION = 0.5;
/** How many recorded queries may wait; with more, the page skips to the newest. */
export const QUERY_BACKLOG = 3;
/** How long after its run finished a recorded query still plays, in seconds. */
export const QUERY_STALE_SECONDS = 5;
/** How long a recorded query's faces stay coloured while following is off. */
export const QUERY_HIGHLIGHT_MS = 1500;
/** How long a user's choice in the history waits for the model it shows to load, in ms. */
export const SHOW_WAIT_MS = 10000;
/** The marks of a part's change in the assembly tree, by the `change` of its `part_diff` record. */
export const CHANGE_MARKS = {
  new: 'added',
  changed: 'changed',
  failed: 'changed',
  removed: 'removed',
  moved: 'moved',
};
/**
 * The colour of the faces a query looked at: the blue the inspect scan draws its edges and label in
 * (`INSPECT_COLOR` in Cinema JS's `src/render/scan.ts`).
 */
export const QUERY_COLOUR = '#2f74e0';

/**
 * Whether the page shows agent overlays (`following`) or hides them (`off`). Only
 * the user's "Follow agent" toggle changes it (`toggle()`); it starts on. `hold()` says the user
 * holds a pointer down on the view and `release()` that it is up again: `released()` resolves at
 * once, or once nothing is held, so an agent's move never fights a drag. `onChange` gets each new
 * state.
 */
export function createAttention({ onChange = () => {} } = {}) {
  let state = 'following';
  let held = false;
  let waiting = [];
  const set = (next) => {
    if (next === state) return;
    state = next;
    onChange(state);
  };
  const letGo = () => {
    held = false;
    const resolve = waiting;
    waiting = [];
    for (const done of resolve) done();
  };
  return {
    get state() {
      return state;
    },
    get held() {
      return held;
    },
    toggle() {
      set(state === 'following' ? 'off' : 'following');
    },
    hold() {
      held = true;
    },
    release() {
      if (held) letGo();
    },
    released() {
      return held ? new Promise((resolve) => waiting.push(resolve)) : Promise.resolve();
    },
    dispose() {
      letGo();
    },
  };
}

/**
 * The agent's camera moves around the pointer the user holds on the view (`attention`).
 * `start(move)` calls `move` at once and returns its promise when no pointer is held. While one is
 * held, it returns `undefined` at once, so the work that waits on it goes on, and calls `move` once
 * the pointer is up, unless `allowed()` is false then or a later `start` or `skip` came first.
 * `skip()` says the agent's latest view keeps the camera, so no earlier move plays.
 */
export function createAgentMoves({ attention, allowed = () => true }) {
  let latest = 0;
  return {
    start(move) {
      latest += 1;
      if (!attention.held) return move();
      const ticket = latest;
      void attention
        .released()
        .then(() => (ticket === latest && allowed() ? move() : undefined))
        .catch((error) => console.warn('golf follow:', error));
      return undefined;
    },
    skip() {
      latest += 1;
    },
  };
}

/**
 * Plays the queries a running script records, one at a time. `push` adds one; when more than
 * `backlog` wait, only the newest is kept. Before each, the queue waits for `ready()` (so the parts
 * are ready), then skips it when `stale(item)`, else awaits `play(item)`.
 */
export function createQueryQueue({
  play,
  ready = () => undefined,
  stale = () => false,
  backlog = QUERY_BACKLOG,
}) {
  let waiting = [];
  let playing = false;
  let stopped = false;
  async function run() {
    if (playing) return;
    playing = true;
    try {
      while (waiting.length && !stopped) {
        await ready();
        const item = waiting.shift();
        if (item === undefined || stopped || stale(item)) continue;
        try {
          await play(item);
        } catch (error) {
          console.warn('golf follow:', error);
        }
      }
    } finally {
      playing = false;
    }
  }
  return {
    get waiting() {
      return waiting.length;
    },
    get playing() {
      return playing;
    },
    /** Adds a query to play; the returned promise resolves when the queue is empty. */
    push(item) {
      waiting.push(item);
      if (waiting.length > backlog) waiting = waiting.slice(-1);
      return run();
    },
    clear() {
      waiting = [];
    },
    dispose() {
      stopped = true;
      waiting = [];
    },
  };
}

/**
 * Whether the part a `part_shown` record sent is being built. A record with `input` names the
 * input target that gave the part, where the target's saved model was built from the same saved
 * model of that input: the part is as the saved model has it, whether the run reused the input or
 * built it again the same. Any other part (one the script made, or one of an input that changed) is
 * being built until golf live finds what it changed.
 */
export function partBuilt(record) {
  return typeof record?.input !== 'string';
}

/**
 * The index in `items` (`{ name, groups }`) of the part a `part_shown` or `query` record names:
 * by its whole path (`assembly.part`), else by its name, else by its last segment, else by a path
 * that ends with the other, where one item matches. -1 when none matches.
 */
export function matchPart(items, part) {
  return partMatcher(items)(part);
}

/**
 * `matchPart` for many parts of the same `items`: gives a function of the part. It reads `items`
 * once, so matching each of n parts against n items takes time in proportion to n, not n².
 */
export function partMatcher(items) {
  const paths = items.map((item) => [...(item.groups ?? []), item.name].join('.'));
  const byPath = new Map();
  const byName = new Map();
  items.forEach((item, i) => {
    if (!byPath.has(paths[i])) byPath.set(paths[i], i);
    const named = byName.get(item.name);
    if (named) named.push(i);
    else byName.set(item.name, [i]);
  });
  return (part) => {
    const exact = byPath.get(part) ?? byName.get(part)?.[0];
    if (exact !== undefined) return exact;
    const named = byName.get(part.split('.').at(-1)) ?? [];
    if (named.length === 1) return named[0];
    const hits = [];
    paths.forEach((path, i) => {
      if (part.endsWith(`.${path}`) || path.endsWith(`.${part}`)) hits.push(i);
    });
    return hits.length === 1 ? hits[0] : -1;
  };
}

/**
 * The role of a solid of a change transfer, from its name: `before`, `kept[0]`, `added[1]`,
 * `removed[0]`, including `_2`, `_3` suffixes added to repeated body names.
 */
export function changeRole(name) {
  if (/^before(?:_\d+)?$/.test(name ?? '')) return 'before';
  return /^(kept|added|removed)\[\d+\](?:_\d+)?$/.exec(name ?? '')?.[1];
}

/**
 * Draws a change transfer's model as a `part_diff` record says: added solids solid green, removed
 * ones see-through red, kept ones mostly see-through, `before` hidden (used by the revision
 * slider's Before stop), and the faces in the record's `hidden` not at all, so no drawn face lies
 * on another. The change takes no clicks: they reach the part it covers. Gives the selections of
 * the faces it hid.
 */
function presentationFaces(instance, records) {
  const ids = new Set(instance.faceIds);
  return records.map((id) => instance.presentationId?.(id) ?? id).filter((id) => ids.has(id));
}

export function drawChange(model, record) {
  const hid = [];
  for (const instance of instancesOf(model)) {
    const role = changeRole(instance.name);
    const look =
      role === 'before'
        ? { visible: false }
        : role === 'added'
          ? { color: ADDED_COLOUR, opacity: 1 }
          : role === 'removed'
            ? { color: REMOVED_COLOUR, opacity: REMOVED_OPACITY }
            : { opacity: UNCHANGED_OPACITY };
    instance.style({ ...look, pickable: false });
    const baseName = instance.name.replace(/_\d+$/, '');
    const hidden =
      record?.hidden?.[instance.name] ??
      (baseName !== instance.name ? record?.hidden?.[baseName] : undefined);
    const faces = Array.isArray(hidden) ? presentationFaces(instance, hidden) : [];
    if (!faces.length) continue;
    const selection = instance.faces(faces);
    selection.style({ visible: false });
    hid.push(selection);
  }
  return hid;
}

/** Draws a model as the outline of where a moved part was: its edges only, dashed. */
export function drawOldPlace(model) {
  for (const instance of instancesOf(model))
    instance.style({ surface: 'wireframe', strokeStyle: 'dashed', pickable: false });
}

/** The identity location, as 16 numbers by columns. */
const IDENTITY = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];

/**
 * A `part_shown` record's `location`: 16 finite numbers, a 4x4 matrix by columns. Missing, or not
 * such a list, is the identity.
 */
export function partLocation(location) {
  return Array.isArray(location) && location.length === 16 && location.every(Number.isFinite)
    ? location
    : IDENTITY;
}

/**
 * The `position` and `rotation` styles (mm; degrees about X, then the turned Y, then the turned Z,
 * as Cinema JS takes them) that move a part drawn at the identity to the rigid `location`.
 */
export function placement(location) {
  const m = partLocation(location);
  const degrees = (radians) => (radians * 180) / Math.PI;
  const sinY = Math.max(-1, Math.min(1, m[8]));
  const y = Math.asin(sinY);
  let x;
  let z;
  if (Math.abs(sinY) < 0.9999999) {
    x = Math.atan2(-m[9], m[10]);
    z = Math.atan2(-m[4], m[0]);
  } else {
    // Y turns a quarter: only X and Z together are known, so Z is taken as 0.
    x = Math.atan2(m[6], m[5]);
    z = 0;
  }
  return { position: [m[12], m[13], m[14]], rotation: [degrees(x), degrees(y), degrees(z)] };
}

/** `point` moved by the 4x4 matrix `m` (by columns). */
export function placePoint(m, [x, y, z]) {
  return [
    m[0] * x + m[4] * y + m[8] * z + m[12],
    m[1] * x + m[5] * y + m[9] * z + m[13],
    m[2] * x + m[6] * y + m[10] * z + m[14],
  ];
}

const instancesOf = (model) => {
  const out = [];
  model?.traverse?.((node) => {
    if (typeof node.faces === 'function') out.push(node);
  });
  return out;
};
const findPart = (model, part) => {
  const instances = instancesOf(model);
  return instances[matchPart(instances, part)];
};

/**
 * `work`'s promise, or one that resolves when `document` is hidden first. On hiding, `end()` ends
 * the camera move that runs, so it does not go on when the page shows again, and the work
 * queued after it does not wait for frames a hidden page does not draw. A page already hidden ends
 * the work at once.
 */
export function whileShown(work, { document = globalThis.document, end = () => {} } = {}) {
  if (!work || !document) return work;
  if (document.hidden) {
    end();
    work.catch(() => {});
    return Promise.resolve();
  }
  return new Promise((resolve, reject) => {
    const hidden = () => {
      if (!document.hidden) return;
      document.removeEventListener('visibilitychange', hidden);
      end();
      resolve();
    };
    document.addEventListener('visibilitychange', hidden);
    work.then(
      (value) => {
        document.removeEventListener('visibilitychange', hidden);
        resolve(value);
      },
      (error) => {
        document.removeEventListener('visibilitychange', hidden);
        reject(error);
      },
    );
  });
}

/**
 * Which parts a page shows of the runs going when it opened or read a snapshot. The feed's state
 * (`parts_shown`) from a snapshot, and `part_shown` records the feed replays, are kept until the
 * feed has caught up: `change(change, feed)` gives the parts to show, the latest of each, at the
 * first change that is not replayed while the feed is live, and none at other changes.
 */
export function createPartReplay(pending = false) {
  return {
    get pending() {
      return pending;
    },
    change(change, feed) {
      const type = change?.type;
      if (type === 'snapshot' || type === 'generation')
        pending = Boolean(feed.state?.parts_shown?.length);
      else if (type === 'part_shown' && change.replay === true) pending = true;
      if (!pending || change?.replay === true || feed.status?.kind !== 'live') return [];
      pending = false;
      return [...(feed.state?.parts_shown ?? [])];
    },
  };
}

const STYLE = `
.golf-follow { position: absolute; inset: 0; pointer-events: none; z-index: 3; font: 12px system-ui, sans-serif; container-type: size; }
.golf-follow-actions { position: absolute; right: 12px; bottom: 12px; display: flex; gap: 6px; pointer-events: auto; }
.golf-follow-actions button { padding: 5px 9px; border: 1px solid #0002; border-radius: 4px; color: #354354; background: #ffffffee; font: inherit; cursor: pointer; }
.golf-follow-actions button[aria-pressed='true'] { color: #fff; background: var(--primary, #3b6fd8); border-color: transparent; }
.golf-follow-actions button[aria-pressed='true']::before { content: '\\2713\\00a0'; }
.golf-follow-replay { position: absolute; left: 50%; bottom: 12px; transform: translateX(-50%); display: flex; gap: 8px; align-items: center; padding: 4px 6px 4px 10px; border: 1px solid #0002; border-radius: 4px; color: #354354; background: #ffffffee; pointer-events: auto; }
.golf-follow-replay[hidden] { display: none; }
.golf-follow-replay button { padding: 3px 8px; border: 1px solid #0002; border-radius: 4px; color: inherit; background: transparent; font: inherit; cursor: pointer; }
:root[data-theme='dark'] .golf-follow-replay, :root[data-theme='dark'] .golf-follow-actions button:not([aria-pressed='true']) { color: #dde3ea; background: #1b2027ee; border-color: #fff3; }
/* On a narrow view the render's bar goes above the buttons, not over them. */
@container (max-width: ${REPLAY_ABOVE_WIDTH}px) { .golf-follow-replay { bottom: 48px; } }
`;

function addStyle() {
  if (document.querySelector('#golf-follow-style')) return;
  const style = document.createElement('style');
  style.id = 'golf-follow-style';
  style.textContent = STYLE;
  document.head.append(style);
}

/**
 * Makes `element`, the viewer's element, follow the agent's work in `feed`.
 *
 * - `connect(ensureViewer, refresh)` gives the function that makes or returns the page's viewer,
 *   and the one that reads the project's models again, which the page calls when the models it
 *   shows (`shows(entry)`) change.
 * - `attach(viewer)` is called once the viewer exists.
 * - `retire(entry, model)` is called before a saved model is replaced. It returns `false`: the
 *   follower keeps no old model, as golf live computes what changed, and the caller removes it.
 * - `presented(catalog, visible, findModel)` is called after each project refresh.
 * - `agentMove(apply)` moves the camera for the agent: only while following. While a pointer is held
 *   on the view it returns at once and moves the camera once the pointer is up.
 *
 * Of the agent's camera moves that wait for a pointer to come up, only the latest plays.
 *
 * The user's own choices in the history (`history.js`) use `showTarget`, `showRender`, `showQuery`
 * and `replayQuery`, which move the camera smoothly whether or not the page follows the agent, and
 * `renderThumbnail`, which draws a render's picture. A model they need that the page does not show
 * is shown first, and each takes the place of a render shown.
 *
 * A render shows on the view as the render drew it: its camera, section, hidden and faint parts,
 * highlights and hidden edges, with the other models, the changes and the last query's colours put
 * away, and with no out-of-date look (`showingModel` names its model). It stays until the user leaves
 * it ("Back to model" or Escape), or the displayed model changes.
 * The page shows the saved models of the target tree the agent works on (`focusSteps`). While the
 * page follows, work on a target no run connects to the models shown clears them; while it does
 * not, nothing is cleared, the history marks what would be (`asideMarks`), and turning following on
 * clears it then.
 *
 * `onChange(listener)` calls `listener` when what the tree and the history show of the follower
 * changes: the changes drawn, the render shown, the models shown or following; it gives a function
 * that stops it. `partMarks` and `newParts` give the assembly tree the changes of a target's parts,
 * and `partOf(model)` the target and part of a model the follower draws. The follower lists none
 * of its models in the viewer's assembly tree but one for each part a saved model lacks, under
 * that model's row, and hides that one, when it must, in a display layer, not with `hidden`.
 *
 * `userHidden(instance)` says whether the user hid a part, as the assembly tree does: follow never
 * draws a part the user hid, nor a change of it, and a saved part the user hid takes no clicks.
 * Call `userHiddenChanged()` after the user hides or shows parts. A saved part that a query
 * highlights, or that the user selects, shows in place of the change drawn over it while
 * that lasts, so the colours show on what is drawn.
 *
 * The "Follow agent" button turns following off and on; nothing else does.
 *
 * Records the feed marks `replay` (those from before the page opened) update the page but play
 * nothing. No part of a run that finished is fetched.
 */
export function createFollow({
  feed,
  element,
  clock = globalThis.__liveClock ?? globalThis,
  userHidden = (instance) => instance.hidden,
}) {
  addStyle();
  const overlay = document.createElement('div');
  overlay.className = 'golf-follow';
  const actions = document.createElement('div');
  actions.className = 'golf-follow-actions';
  const followButton = document.createElement('button');
  followButton.type = 'button';
  followButton.textContent = 'Follow agent';
  followButton.title = 'Show the agent’s view and picks over your model';
  followButton.setAttribute('aria-pressed', 'true');
  actions.append(followButton);
  // The bar that says the view shows a render, and leaves it.
  const replayBar = document.createElement('div');
  replayBar.className = 'golf-follow-replay';
  replayBar.setAttribute('role', 'status');
  replayBar.hidden = true;
  const replayText = document.createElement('span');
  replayText.textContent = 'Showing render';
  const backButton = document.createElement('button');
  backButton.type = 'button';
  backButton.textContent = 'Back to model';
  backButton.title = 'Show the model as it was before the render (Escape)';
  replayBar.append(replayText, backButton);
  overlay.append(actions, replayBar);
  element.append(overlay);

  /** What is told when the tree's and history's view of the follower changes. */
  const listeners = new Set();
  const changed = () => {
    for (const listener of [...listeners])
      try {
        listener();
      } catch (error) {
        console.warn('golf follow:', error);
      }
  };
  const attention = createAttention({
    onChange(state) {
      followButton.setAttribute('aria-pressed', String(state === 'following'));
      element.dataset.attention = state;
      drawExploration(state === 'following' ? latestExploration() : null);
      changed();
    },
  });
  element.dataset.attention = attention.state;

  let ensureViewer = () => undefined;
  let refreshProject = () => {};
  /** The project's models' and analyses' names, from the last catalog the page read. */
  let entries;
  /** The saved models the page shows: `null` for all of them. */
  let displayed = null;
  /** What the agent's work says to show (`focusSteps`): `{ shown, removed }`. */
  let focus = { shown: null, removed: new Map() };
  /** The user's choices that wait for a model to show: `{ target, resolve }`. */
  let waiting = [];
  /**
   * The render the view shows as it drew it: `{ key, activity, model, scene, others, view }`.
   * `others` are the visibility styles of the other models, put away while it shows; `view` is the
   * camera the user had before.
   */
  let showing;
  const attached = new WeakSet();
  let viewer;
  let catalogFind;
  let catalogVisible = {};
  let stopped = false;
  let queue = Promise.resolve();
  const later = (work) => {
    queue = queue
      .catch(() => {})
      .then(() => (stopped ? undefined : work()))
      .catch((error) => console.warn('golf follow:', error));
    return queue;
  };
  /**
   * Highlights from finished queries, one at a time. Each starts once
   * the parts and changes queued before it are drawn, but the parts and changes queued after it do
   * not wait for it: a part shows as soon as its record comes.
   */
  let effects = Promise.resolve();
  const play = (work) => {
    const before = queue;
    effects = effects
      .catch(() => {})
      .then(() => before)
      .catch(() => {})
      .then(() => (stopped ? undefined : work()))
      .catch((error) => console.warn('golf follow:', error));
    return effects;
  };
  /** Targets of runs known from their parts, by activity id. */
  const targets = new Map();
  /**
   * What each target shows of its latest run: `run` (the activity id), `finished`, `handed`
   * (whether the page shows the run's saved model yet), `done` / `doneFingerprint` (set by a
   * non-cut `part_diff_done`), `streamed` (running-build `part_shown` parts by path), and
   * `records` (`part_diff` records by `(change, old, new)` key).
   */
  const diffs = new Map();
  const diffKey = (record) =>
    JSON.stringify([record.change, record.old ?? null, record.new ?? null]);
  const sameDiff = (a, b) =>
    a?.activity === b?.activity &&
    a?.target === b?.target &&
    a?.fingerprint === b?.fingerprint &&
    a?.change === b?.change &&
    (a?.old ?? null) === (b?.old ?? null) &&
    (a?.new ?? null) === (b?.new ?? null) &&
    (a?.blob ?? null) === (b?.blob ?? null) &&
    (a?.reason ?? null) === (b?.reason ?? null) &&
    (a?.method ?? null) === (b?.method ?? null) &&
    (a?.added_mm3 ?? null) === (b?.added_mm3 ?? null) &&
    (a?.removed_mm3 ?? null) === (b?.removed_mm3 ?? null) &&
    (a?.name ?? null) === (b?.name ?? null) &&
    (a?.more ?? null) === (b?.more ?? null) &&
    JSON.stringify(a?.files ?? null) === JSON.stringify(b?.files ?? null) &&
    JSON.stringify(a?.uses ?? null) === JSON.stringify(b?.uses ?? null) &&
    JSON.stringify(a?.placements ?? null) === JSON.stringify(b?.placements ?? null) &&
    JSON.stringify(a?.hidden ?? null) === JSON.stringify(b?.hidden ?? null);
  /** The runs that finished but whose saved model the page has not shown yet. */
  const handoffs = new Map();
  /** Activity ids whose Changes toggle the user turned off. */
  const runOff = new Set();
  /** Activity ids that `finishRun` has seen finish. */
  const finishedRuns = new Set();
  /** Targets being compared for each finished build, by activity id, from `result.targets`. */
  const runCompared = new Map();
  /** The targets of `activity` that golf live compares (those with a comparison snapshot or error). */
  const comparedOf = (activity) => {
    const trace = activity?.result?.targets;
    if (!trace || typeof trace !== 'object' || Array.isArray(trace)) return undefined;
    const out = [];
    for (const [name, info] of Object.entries(trace)) {
      if (
        typeof info?.fingerprint === 'string' &&
        (typeof info?.snapshot === 'string' || typeof info?.snapshot_error === 'string')
      )
        out.push(name);
    }
    return out;
  };
  /** The saved-model fingerprint expected for `name` when build `activity` finishes, if known. */
  const targetFingerprint = (activity, mainTarget, name, item) => {
    if (name === mainTarget && typeof activity.result?.fingerprint === 'string')
      return activity.result.fingerprint;
    const traced = activity.result?.targets?.[name]?.fingerprint;
    if (typeof traced === 'string') return traced;
    if (typeof item.doneFingerprint === 'string') return item.doneFingerprint;
    for (const entry of item.records.values()) {
      if (typeof entry.record.fingerprint === 'string') return entry.record.fingerprint;
    }
    return undefined;
  };
  /** The targets a build or analysis is running for. */
  const running = new Set();
  /** The builds and analyses running, by activity id, whether or not their target is known. */
  const going = new Set();
  /** What to undo when the follower is disposed. */
  const cleanups = [];
  /**
   * The last query's highlight: `saved`, the colours its faces had before (`ownStyles`), and `key`,
   * its part's `partKey`.
   */
  let queried;
  /**
   * The revision slider of the newest finished build's changes (`syncCompare`): `{ key, target,
   * controller, entries, models }`, `models` the names of the change transfers it draws.
   */
  let compare;
  /** Overlapping thumbnail captures suspending a revision controller. */
  const thumbnailSuspends = new WeakMap();
  /** The saved parts a query colours for a moment, by `partKey`. */
  const highlightedParts = new Map();
  /** Whether a `recoverAll` for the user's hides waits in the queue. */
  let recoveryQueued = false;
  /** What the user selected, as `{ model, path }`; '' is a whole model. */
  let selected = [];
  /** The target and part of each model the follower draws, by model name. */
  const owners = new Map();
  const queries = createQueryQueue({
    play: playQuery,
    ready: () => Promise.all([queue, effects]),
    stale: staleQuery,
  });

  let exploration;
  function drawExploration(event) {
    if (!viewer?.setExploration) return;
    exploration = event;
    const model = event && catalogFind?.(event.model, event.fingerprint);
    if (!model || catalogVisible[event.model] !== event.fingerprint) {
      viewer.setExploration([], []);
      return;
    }
    const views = [];
    const highlights = [];
    const tiles = event.tiles ?? [{ camera: event.camera, rect: [0, 0, ...event.size] }];
    const groups = event.groups ?? [event];
    for (const group of groups) {
      const query =
        group.query ??
        group.box ??
        (Array.isArray(group.at) ? [...group.at, group.at[0] + 1, group.at[1] + 1] : undefined);
      for (const { camera, rect } of tiles) {
        const [x, y, w, h] = rect;
        if (query && (query[2] <= x || query[3] <= y || query[0] >= x + w || query[1] >= y + h))
          continue;
        views.push({
          camera: {
            view: camera.view,
            projectionMatrix: camera.projectionMatrix ?? camera.projection_matrix,
          },
          rect,
          query,
          radius: event.radius,
          centre: event.centre,
        });
      }
      for (const hit of group.hits ?? []) {
        try {
          const selection = model.resolveSelection(hit.selection);
          const color = Array.isArray(hit.colour)
            ? `#${hit.colour.map((n) => n.toString(16).padStart(2, '0')).join('')}`
            : hit.colour;
          highlights.push({ selection, color, point: hit.point });
        } catch {
          /* A historical selection may no longer resolve. */
        }
      }
    }
    viewer.setExploration(views, highlights);
  }
  function latestExploration() {
    const events = feed.state?.exploration ?? [];
    const pose = feed.state?.pose;
    return pose && pose.after >= (events.at(-1)?.id ?? 0) ? pose : events.at(-1);
  }
  const following = () => attention.state === 'following';
  const shown = () => !globalThis.document?.hidden;
  const agentMoves = createAgentMoves({
    attention,
    allowed: () => Boolean(viewer) && following() && shown() && !stopped,
  });
  /** The pointers the user holds down on the view: while any is down, no agent move starts. */
  const pointers = new Set();
  const pointerDown = (event) => {
    if (overlay.contains(event.target)) return;
    pointers.add(event.pointerId);
    attention.hold();
  };
  const pointerUp = (event) => {
    if (!pointers.delete(event.pointerId) || pointers.size) return;
    attention.release();
  };
  const lostPointers = () => {
    pointers.clear();
    attention.release();
  };
  element.addEventListener('pointerdown', pointerDown, { capture: true, passive: true });
  for (const type of ['pointerup', 'pointercancel'])
    globalThis.addEventListener?.(type, pointerUp, { capture: true, passive: true });
  globalThis.addEventListener?.('blur', lostPointers);
  cleanups.push(() => {
    element.removeEventListener('pointerdown', pointerDown, { capture: true });
    for (const type of ['pointerup', 'pointercancel'])
      globalThis.removeEventListener?.(type, pointerUp, { capture: true });
    globalThis.removeEventListener?.('blur', lostPointers);
  });
  // A hidden page plays nothing: what waits would play all at once when it shows again.
  const hiddenChange = () => {
    if (!shown()) queries.clear();
  };
  globalThis.document?.addEventListener('visibilitychange', hiddenChange);
  cleanups.push(() => globalThis.document?.removeEventListener('visibilitychange', hiddenChange));

  const untilHidden = (work) => whileShown(work, { end: () => viewer && endMove(viewer) });
  followButton.addEventListener('click', () => {
    attention.toggle();
    if (!following()) return;
    // What the agent's work cleared while following was off goes now.
    setDisplayed(focus.shown);
  });

  const modelFor = (target) => {
    if (catalogFind && target && catalogVisible[target])
      return catalogFind(target, catalogVisible[target]);
    // A model of the project the page does not show now is not another one's.
    if (!catalogFind || (target && entries?.includes(target))) return undefined;
    const names = Object.keys(catalogVisible);
    return names.length === 1 ? catalogFind(names[0], catalogVisible[names[0]]) : undefined;
  };
  const modelForFingerprint = (target, fingerprint) =>
    catalogFind && target && fingerprint && catalogVisible[target] === fingerprint
      ? catalogFind(target, fingerprint)
      : undefined;
  /**
   * An agent's camera move (`createAgentMoves`): `apply` moves the camera, smoothly, and `then` runs
   * after the move. Only while following and shown. While a pointer is held on the
   * view it returns at once, and the move and `then` run once the pointer is up, unless a later
   * agent move or presentation came first; then neither runs.
   */
  const move = (apply, then) => {
    if (!viewer || !following() || !shown()) return undefined;
    return agentMoves.start(async () => {
      await untilHidden(moveCamera(viewer, apply));
      await then?.();
    });
  };
  async function fitAll() {
    if (viewer) await move(() => viewer.camera.fit());
  }

  /**
   * Draws a loaded change transfer model as the change it is (`drawChange`), or, with `plain`, in
   * its own colours with all its faces and `before` visible, as the revision slider draws its
   * stops.
   */
  function lookChange(item, record, plain) {
    if (!item?.model) return;
    try {
      if (plain) {
        for (const saved of item.own ?? []) restoreStyles(saved);
        for (const faces of item.faces ?? []) faces.style({ visible: true });
      } else item.faces = drawChange(item.model, record);
    } catch (error) {
      if (error?.code !== 'NotFound') console.warn('golf follow:', error);
    }
  }
  /** Removes the revision slider of a run's changes, and draws the changes as before. */
  function closeCompare() {
    const state = compare;
    if (!state) return;
    compare = undefined;
    try {
      state.controller.dispose();
    } catch {
      /* The viewer was disposed. */
    }
    for (const entry of state.entries)
      for (const item of entry.drawn) lookChange(item, entry.record, false);
    recover(state.target);
  }
  /**
   * Shows main's revision slider for the changes of the newest finished build whose changes are on:
   * Before is each changed part's `before` solid, After is the saved new part instances, and
   * between them the slider draws `kept`, `removed` and `added`, starting halfway
   * (`COMPARE_POSITION`). New, removed and moved parts keep their own marks. The camera stays where
   * it is. Nothing while a render shows.
   */
  function syncCompare() {
    if (!viewer || stopped) return;
    syncUnchanged();
    let target;
    let diff;
    let fp;
    let entries = [];
    if (!showing) {
      for (const [name, item] of diffs) {
        if ((!item.finished && !item.done) || item.off) continue;
        const visibleFp = catalogVisible[name];
        if (!visibleFp) continue;
        const eligible = [...item.records.values()].filter(
          (entry) =>
            entry.record.change === 'changed' &&
            entry.appliedFingerprint === visibleFp &&
            entry.drawn.length > 0,
        );
        if (!eligible.length) continue;
        if (!diff || Number(item.run) > Number(diff.run)) {
          target = name;
          diff = item;
          fp = visibleFp;
          entries = eligible;
        }
      }
    }
    const key = entries.length
      ? JSON.stringify([
          target,
          diff.run,
          fp,
          entries.map((e) => [
            e.key,
            e.record.blob,
            e.record.method ?? null,
            e.record.added_mm3 ?? null,
            e.record.removed_mm3 ?? null,
            e.drawn.map((d) => d.model.name),
          ]),
        ])
      : undefined;
    if (key === compare?.key) return;
    closeCompare();
    if (!key) return;
    const roles = { before: [], kept: [], added: [], removed: [] };
    const savedInstances = [];
    for (const entry of entries) {
      savedInstances.push(...entry.instances);
      for (const item of entry.drawn)
        for (const instance of instancesOf(item.model)) {
          const role = changeRole(instance.name);
          if (role) roles[role].push(instance);
        }
    }
    const before = roles.before.length ? roles.before : [...roles.kept, ...roles.removed];
    const after = savedInstances.length ? savedInstances : [...roles.kept, ...roles.added];
    if (!before.length || !after.length) return;
    const base = (instance) => ({ model: instance.model.name, path: instance.path });
    const sum = (field) =>
      entries.reduce((total, entry) => total + (Number(entry.record[field]) || 0), 0);
    // Release static holds on the saved instances so the After stop draws solid (opacity 1).
    for (const entry of entries) releaseRecordHolds(entry);
    for (const entry of entries)
      for (const item of entry.drawn) lookChange(item, entry.record, true);
    // The slider fits the view to the changes; the camera stays where the user or agent put it.
    const view = viewer.getView();
    try {
      const controller = viewer.revisions({
        stops: [
          { key: 'before', label: 'Before', objects: before, base: base(before[0]) },
          { key: 'after', label: 'After', objects: after, base: base(after[0]) },
        ],
        pairs: [
          {
            common: roles.kept,
            removed: roles.removed,
            added: roles.added,
            method: entries.every((entry) => entry.record.method === 'exact') ? 'exact' : 'mesh',
            fallback: null,
            deviation: null,
            ignored: 0,
            totals: {
              common: 0,
              removed: sum('removed_mm3'),
              added: sum('added_mm3'),
              net: sum('added_mm3') - sum('removed_mm3'),
            },
          },
        ],
        position: COMPARE_POSITION,
      });
      compare = {
        key,
        target,
        controller,
        entries,
        models: new Set(entries.flatMap((entry) => entry.drawn.map((item) => item.model.name))),
      };
    } catch (error) {
      console.warn('golf follow: cannot compare the changes', error);
      for (const entry of entries)
        for (const item of entry.drawn) lookChange(item, entry.record, false);
      recover(target);
    } finally {
      viewer.camera.setState(view);
    }
  }
  /**
   * After a target's `part_diff_done` arrives for the loaded model, hides in the assembly tree the
   * saved parts with no `part_diff` record, so what changed stands clear and the user can show any
   * of them again with its eye. A run that changed nothing, a target-level `failed` record, or
   * active records that draw nothing and affect no saved instance hide nothing.
   */
  function syncUnchanged() {
    if (!viewer) return;
    const tree = viewer.tree;
    for (const [target, diff] of diffs) {
      const fp = catalogVisible[target];
      const model = modelForFingerprint(target, fp);
      const active = [...diff.records.values()].filter(
        (entry) => entry.record.fingerprint === fp && entry.appliedFingerprint === fp,
      );
      const doneForModel = Boolean(diff.done && diff.doneFingerprint === fp);
      const wholeFailed = active.some((entry) => entry.wholeTarget);
      const hasVisibleChange = active.some(
        (entry) => entry.drawn.length > 0 || entry.instances.length > 0,
      );
      const want = Boolean(
        model &&
          doneForModel &&
          diff.streamed.size === 0 &&
          !diff.off &&
          !stopped &&
          hasVisibleChange &&
          !wholeFailed,
      );
      if (!want) {
        if (diff.unchanged) showUnchanged(diff);
        continue;
      }
      // Each part is looked at once per turn of the toggle, so a part the user shows again stays.
      diff.unchanged ??= { hid: new Map(), seen: new Set() };
      const { hid, seen } = diff.unchanged;
      const changedPaths = new Set();
      for (const entry of active)
        for (const instance of entry.instances) changedPaths.add(instance.path);
      for (const instance of instancesOf(model)) {
        const key = `${model.name}\u0000${instance.path}`;
        const part = { model: model.name, path: instance.path };
        try {
          if (changedPaths.has(instance.path)) {
            if (hid.has(key)) {
              hid.delete(key);
              if (instance.hidden) tree.hide(part, false);
            }
          } else if (!seen.has(key)) {
            seen.add(key);
            if (!instance.hidden) {
              tree.hide(part, true);
              hid.set(key, part);
            }
          }
        } catch (error) {
          console.warn('golf follow:', error);
        }
      }
    }
  }
  /** Shows again the parts `syncUnchanged` hid for `diff` that are still hidden. */
  function showUnchanged(diff) {
    const parts = [...(diff.unchanged?.hid.values() ?? [])];
    diff.unchanged = undefined;
    for (const part of parts)
      try {
        viewer?.tree.hide(part, false);
      } catch {
        /* The model or part is gone. */
      }
  }
  /** Every `{ target, diff }` belonging to run `id` (an activity id). */
  function diffsOfRun(id) {
    const out = [];
    for (const [target, diff] of diffs) if (diff.run === `${id}`) out.push({ target, diff });
    return out;
  }

  // A change is drawn on models the follower owns (streamed parts during a build, change indexes
  // for `changed`/`removed`/`moved`) or directly on the saved instances (`new` styled green,
  // `failed` outlined, or `changed` hidden/faded under its change model). Those styles are put
  // back only where no other code changed them since.

  const HIDE = { visible: false, pickable: 'hidden' };
  const FAINT = { opacity: UNCHANGED_OPACITY };
  const ADDED = { color: ADDED_COLOUR, opacity: 1 };
  const OUTLINE = { outline: CHANGED_OUTLINE };
  const holdStyle = (mode) =>
    mode === 'hide' ? HIDE : mode === 'faint' ? FAINT : mode === 'new' ? ADDED : OUTLINE;
  /** Styles a saved part a change covers; gives what `release` takes. */
  function hold(instance, mode) {
    const style = holdStyle(mode);
    const saved = ownStyles(instance, Object.keys(style));
    instance.style(style);
    return { instance, mode, saved };
  }
  /** Puts back what `hold` set, unless other code set it since. */
  function release(held) {
    if (held) restoreStyles(held.saved, holdStyle(held.mode));
  }
  /**
   * The names of the listed models the follower hides for its own reasons. A display layer hides
   * them, as `hidden` is the user's: the tree would show the follower's hides as the user's.
   */
  const layerHidden = new Set();
  function syncLayer() {
    if (!viewer) return;
    try {
      const models = (viewer.models ?? []).filter((model) => layerHidden.has(model.name));
      viewer.setDisplayLayer(
        'golf-follow-hidden',
        models.length ? models.map((target) => ({ target, style: { hidden: true } })) : null,
      );
    } catch (error) {
      console.warn('golf follow:', error);
    }
  }
  const setModelHidden = (drawn, listed, on) => {
    if (!drawn) return false;
    const inLayer = listed && on;
    let layer = false;
    if (inLayer !== layerHidden.has(drawn.name)) {
      if (inLayer) layerHidden.add(drawn.name);
      else layerHidden.delete(drawn.name);
      layer = true;
    }
    if (listed) return layer;
    try {
      if (drawn.hidden !== on) drawn.hidden = on;
    } catch {
      /* The model was removed. */
    }
    return layer;
  };
  /** Whether the user hid `instance` or listed model `listed`. */
  function isUserHidden(instance, listed) {
    try {
      if (instance) return Boolean(userHidden(instance));
      return Boolean(listed) && instancesOf(listed).some((i) => userHidden(i));
    } catch {
      return false;
    }
  }
  /** Covers a streamed `part_shown` entry against the saved model while a build runs. */
  function coverStreamed(entry, model, instance = findPart(model, entry.path)) {
    const listed = instance ? undefined : entry.model;
    if (entry.listed !== listed) {
      try {
        if (entry.listed?.hidden && listed) listed.hidden = true;
      } catch {
        /* The model was removed. */
      }
      entry.listed = listed;
    }
    if (entry.model) {
      try {
        viewer?.tree?.setModelInfo(
          entry.model.name,
          listed
            ? { label: entry.path.split('.').at(-1), parent: model?.name }
            : { label: entry.model.name, listed: false },
        );
      } catch {
        /* The model was removed. */
      }
    }
    const hidden = isUserHidden(instance, listed);
    const open = Boolean(instance) && uncovered(instance);
    const mode = showing || hidden || open ? undefined : entry.model ? 'hide' : undefined;
    const draws = !hidden && !open;
    if (setModelHidden(entry.model, Boolean(listed), !draws)) syncLayer();
    const same = entry.held
      ? Boolean(instance) &&
        entry.held.mode === mode &&
        partKey(entry.held.instance) === partKey(instance)
      : !(instance && mode);
    if (same) return;
    release(entry.held);
    entry.held = instance && mode ? hold(instance, mode) : undefined;
  }
  /** Releases every saved-instance hold owned by `part_diff` entry `entry`. */
  function releaseRecordHolds(entry) {
    for (const held of entry.held.values()) release(held);
    entry.held.clear();
  }
  /** Synchronises one saved instance's hold in `entry.held` to `mode` (or releases it). */
  function syncRecordHold(entry, instance, mode) {
    const key = partKey(instance);
    const existing = entry.held.get(key);
    if (existing?.mode === mode && existing?.instance === instance) return;
    if (existing) {
      release(existing);
      entry.held.delete(key);
    }
    if (mode) entry.held.set(key, hold(instance, mode));
  }
  /**
   * Covers a `part_diff` record's drawn models and saved instances against the loaded saved model
   * with its `fingerprint`.
   */
  function coverRecord(entry, model) {
    const fp = catalogVisible[entry.record.target];
    if (!model || entry.appliedFingerprint !== fp) {
      releaseRecordHolds(entry);
      return;
    }
    const off = Boolean(entry.diff?.off);
    const inCompare = Boolean(compare?.entries?.includes(entry));
    const kind = entry.record.change;
    let layer = false;
    const activeKeys = new Set();

    if (kind === 'changed') {
      for (const item of entry.drawn) {
        const hidden =
          item.instances.length > 0 && item.instances.some((inst) => isUserHidden(inst));
        const open = item.instances.some((inst) => uncovered(inst));
        if (setModelHidden(item.model, false, showing || off || hidden || open)) layer = true;
        for (const inst of item.instances) {
          activeKeys.add(partKey(inst));
          const instMode =
            showing || off || inCompare || isUserHidden(inst) || uncovered(inst)
              ? undefined
              : item.hasKept
                ? 'hide'
                : 'faint';
          syncRecordHold(entry, inst, instMode);
        }
      }
    } else if (kind === 'new') {
      for (const inst of entry.instances) {
        activeKeys.add(partKey(inst));
        const instMode =
          showing || off || isUserHidden(inst) || uncovered(inst) ? undefined : 'new';
        syncRecordHold(entry, inst, instMode);
      }
    } else if (kind === 'failed') {
      for (const inst of entry.instances) {
        activeKeys.add(partKey(inst));
        const instMode =
          showing || off || isUserHidden(inst) || uncovered(inst) ? undefined : 'outline';
        syncRecordHold(entry, inst, instMode);
      }
    } else if (kind === 'removed') {
      const label = (entry.record.name ?? 'removed').split('.').at(-1);
      for (const item of entry.drawn) {
        try {
          viewer?.tree?.setModelInfo(item.model.name, { label, parent: model.name });
        } catch {
          /* The model was removed. */
        }
        if (setModelHidden(item.model, true, showing || off)) layer = true;
      }
    } else if (kind === 'moved') {
      const hidden =
        entry.instances.length > 0 && entry.instances.every((inst) => isUserHidden(inst));
      const open = entry.instances.some((inst) => uncovered(inst));
      for (const item of entry.drawn) {
        if (setModelHidden(item.model, false, showing || off || hidden || open)) layer = true;
      }
    }
    for (const [key, held] of [...entry.held.entries()]) {
      if (!activeKeys.has(key)) {
        release(held);
        entry.held.delete(key);
      }
    }
    if (layer) syncLayer();
  }
  /** The key of a part of a model, for the parts the follower shows uncovered. */
  const partKey = (instance) => `${instance.model?.name}\u0000${instance.path}`;
  /** Whether a query or the user's selection is on the saved part `instance`. */
  function uncovered(instance) {
    if (highlightedParts.has(partKey(instance))) return true;
    if (queried?.key === partKey(instance)) return true;
    const model = instance.model?.name;
    return selected.some(
      (item) =>
        item.model === model &&
        (item.path === '' ||
          item.path === instance.path ||
          instance.path.startsWith(`${item.path}/`)),
    );
  }
  /** Covers each target's saved parts again, as what is on them changed. */
  function recoverAll() {
    for (const target of diffs.keys()) recover(target);
  }
  /** Shows the saved part `instance` in place of its change while `work` runs. */
  async function uncoverWhile(instance, work) {
    if (!instance) return work();
    const key = partKey(instance);
    highlightedParts.set(key, (highlightedParts.get(key) ?? 0) + 1);
    recoverAll();
    try {
      return await work();
    } finally {
      const left = (highlightedParts.get(key) ?? 1) - 1;
      if (left > 0) highlightedParts.set(key, left);
      else highlightedParts.delete(key);
      recoverAll();
    }
  }
  /** Removes a streamed part entry and restores its saved part. */
  async function dropStreamed(entry) {
    release(entry.held);
    entry.held = undefined;
    await removeOwned(entry.model);
    entry.model = undefined;
    entry.blob = undefined;
  }
  /** Removes the drawn models and saved-part holds of a `part_diff` entry. */
  async function dropRecord(entry) {
    releaseRecordHolds(entry);
    const models = entry.drawn.map((item) => item.model);
    entry.drawn = [];
    entry.instances = [];
    entry.wholeTarget = false;
    entry.appliedFingerprint = undefined;
    entry.appliedModel = undefined;
    for (const model of models) await removeOwned(model);
  }
  async function clearDiff(target) {
    handoffs.delete(target);
    const diff = diffs.get(target);
    if (!diff) return;
    if (compare?.target === target) closeCompare();
    diffs.delete(target);
    showUnchanged(diff);
    for (const entry of diff.streamed.values()) await dropStreamed(entry);
    for (const entry of diff.records.values()) await dropRecord(entry);
  }
  async function clearAll() {
    for (const target of [...diffs.keys()]) await clearDiff(target);
  }
  /**
   * The diff of `target` for run `run`; a newer run of the target clears the last one.
   * Gives `undefined` when a newer run already owns `target`, so late work from an older run
   * never erases a newer display.
   */
  async function diffFor(target, run) {
    const diff = diffs.get(target);
    if (diff) {
      if (diff.run === run) return diff;
      if (Number(diff.run) > Number(run)) return undefined;
    }
    await clearDiff(target);
    const after = diffs.get(target);
    if (after) {
      if (after.run === run) return after;
      if (Number(after.run) > Number(run)) return undefined;
    }
    const next = {
      run,
      streamed: new Map(),
      records: new Map(),
      done: false,
      doneFingerprint: undefined,
      finished: false,
      handed: false,
      off: runOff.has(run),
    };
    diffs.set(target, next);
    return next;
  }
  /** The streamed entry of the part at `path`, made if there is none. */
  function streamedOf(diff, path) {
    let entry = diff.streamed.get(path);
    if (!entry) {
      entry = { path, diff };
      diff.streamed.set(path, entry);
    }
    return entry;
  }
  /** Forgets a streamed entry that draws nothing. */
  function forgetStreamed(diff, entry) {
    if (entry.model) return;
    release(entry.held);
    diff.streamed.delete(entry.path);
  }

  /** Whether run `activity` has finished, as far as the feed or follower knows. */
  function runFinished(activity) {
    if (finishedRuns.has(`${activity}`)) return true;
    const found = feed.state?.activities?.find((item) => item.id === activity);
    return found?.finished != null;
  }

  /** The pulses of the parts running builds sent, by model name: each gives the pulse's stop. */
  const pulses = new Map();
  cleanups.push(() => {
    for (const stop of pulses.values()) stop();
    pulses.clear();
  });
  /**
   * A part a running build sent is being built (`partBuilt`): it pulses between see-through and
   * solid (`pulse`, as a model the agent edits does) and draws over everything, out of date or not,
   * until its run ends.
   */
  function building(model) {
    const set = (options) => {
      try {
        model.style(options);
      } catch {
        /* The model was removed. */
      }
    };
    set({ depthMode: 'overlay' });
    pulses.get(model.name)?.();
    pulses.set(
      model.name,
      pulse((opacity, duration) => set(duration ? { opacity, duration } : { opacity }), {
        clock,
      }),
    );
  }
  /** A part that was being built is built: it draws solid, with the rest. */
  function built(model) {
    const stop = model && pulses.get(model.name);
    if (!stop) return;
    stop();
    pulses.delete(model.name);
    try {
      model.style({ opacity: 1, depthMode: 'normal' });
    } catch {
      /* The model was removed. */
    }
  }

  /** Removes a model the follower drew. */
  async function removeOwned(model) {
    if (!model) return;
    if (compare?.models.has(model.name)) closeCompare();
    pulses.get(model.name)?.();
    pulses.delete(model.name);
    owners.delete(model.name);
    if (layerHidden.delete(model.name)) syncLayer();
    await model.remove().catch(() => {});
  }
  /**
   * Loads a transfer golf live wrote for part `path` of `target`, placed at `location`; undefined
   * once `current()` fails. Passes `feed.partBlob` so split change indexes load their part files.
   */
  async function loadPlaced(blob, location, current, target, path) {
    const bytes = await feed.partBlob(blob);
    if (!current()) return undefined;
    const model = await viewer.load(bytes, {
      parts: (sha) => feed.partBlob(sha),
    });
    // The assembly tree lists the follower's models only where a page says (a part a saved model
    // lacks, under that model): none is a model of its own.
    viewer.tree?.setModelInfo(model.name, { label: model.name, listed: false });
    if (!current()) {
      await model.remove().catch(() => {});
      return undefined;
    }
    owners.set(model.name, { target, path });
    model.style(placement(location));
    // A render shows only its own model.
    if (showing) putAway(model);
    return model;
  }

  async function showPart(record) {
    const run = `${record.activity}`;
    targets.set(run, record.target);
    // A part too large to send has no blob; the part of a finished run is history, and the saved
    // model shows what the run made.
    if (!record.blob || runFinished(record.activity)) return;
    const existing = diffs.get(record.target);
    if (existing && Number(existing.run) > Number(record.activity)) return;
    viewer = ensureViewer() ?? viewer;
    if (!viewer) return;
    // The run's parts take the place of the render shown, while the page follows.
    if (following()) await leaveReplay();
    const diff = await diffFor(record.target, run);
    if (!diff || diff.finished) return;
    const current = () => !stopped && diffs.get(record.target) === diff && !diff.finished;
    const location = partLocation(record.location);
    const rebuilt = partBuilt(record);
    if (
      !rebuilt &&
      !(typeof record.replaces === 'string' && diff.streamed.has(record.replaces)) &&
      !diff.streamed.get(record.part)?.model &&
      findPart(modelFor(record.target), record.part)
    )
      return;
    // The part went into a larger assembly: this record, with the longer path, moves the streamed
    // geometry without reloading it.
    let reused;
    if (typeof record.replaces === 'string' && record.replaces !== record.part) {
      const earlier = diff.streamed.get(record.replaces);
      if (earlier) {
        diff.streamed.delete(record.replaces);
        release(earlier.held);
        earlier.held = undefined;
        if (earlier.blob === record.blob && earlier.model) {
          reused = earlier;
          owners.set(earlier.model.name, { target: record.target, path: record.part });
        } else await dropStreamed(earlier);
      }
    }
    const entry = streamedOf(diff, record.part);
    if (reused) {
      entry.model = reused.model;
      entry.blob = reused.blob;
    }
    // A later record for the same part replaces the earlier: no history in between.
    if (entry.blob !== record.blob || !entry.model) {
      const earlierModel = entry.model;
      entry.model = undefined;
      entry.blob = undefined;
      await removeOwned(earlierModel);
      const model = await loadPlaced(record.blob, location, current, record.target, record.part);
      if (!model) {
        forgetStreamed(diff, entry);
        return;
      }
      for (const item of instancesOf(model)) item.style({ pickable: false });
      entry.model = model;
      entry.blob = record.blob;
      if (rebuilt) building(model);
    } else entry.model.style(placement(location));
    coverStreamed(entry, modelFor(record.target));
    // Frame the first streamed model without refitting a user's existing saved view.
    if (!Object.keys(catalogVisible).length && viewer.models.length === 1)
      void fitAll().catch(() => {});
  }

  /**
   * Applies a `part_diff` entry to the loaded saved model matching `entry.record.fingerprint`,
   * loading split change indexes at each resolved use or placement. Waits while that saved model
   * is not yet loaded.
   */
  async function applyRecord(diff, entry) {
    const record = entry.record;
    const target = record.target;
    const model = modelForFingerprint(target, record.fingerprint);
    if (!model) {
      if (entry.appliedFingerprint !== undefined) await dropRecord(entry);
      return;
    }
    if (entry.appliedFingerprint === record.fingerprint && entry.appliedModel === model) {
      coverRecord(entry, model);
      return;
    }
    await dropRecord(entry);
    const current = () =>
      !stopped &&
      diffs.get(target) === diff &&
      diff.records.get(entry.key) === entry &&
      modelForFingerprint(target, record.fingerprint) === model;

    const resolvedUses = [];
    for (const pair of record.uses ?? []) {
      const found = model.partUses?.(pair[0])?.[pair[1]];
      if (found)
        resolvedUses.push({
          row: pair[0],
          use: pair[1],
          matrix: found.matrix,
          instances: [...found.instances],
        });
    }
    const kind = record.change;
    const wholeTarget =
      kind === 'failed' &&
      record.old === undefined &&
      record.new === undefined &&
      (!record.uses || record.uses.length === 0);
    const resolvedInstances = wholeTarget
      ? instancesOf(model)
      : resolvedUses.flatMap((use) => use.instances);
    const label = record.name ?? target;
    const loaded = [];
    const cleanup = async () => {
      for (const item of loaded) await removeOwned(item.model);
    };

    if (kind === 'changed' && record.blob) {
      for (const use of resolvedUses) {
        const changeModel = await loadPlaced(record.blob, use.matrix, current, target, label);
        if (!changeModel) {
          await cleanup();
          return;
        }
        const own = instancesOf(changeModel).map((instance) =>
          ownStyles(instance, ['color', 'opacity', 'visible']),
        );
        const faces = drawChange(changeModel, record);
        const hasKept = instancesOf(changeModel).some(
          (instance) => changeRole(instance.name) === 'kept',
        );
        loaded.push({
          model: changeModel,
          matrix: use.matrix,
          instances: use.instances,
          own,
          faces,
          hasKept,
        });
      }
    } else if (kind === 'removed' && record.blob) {
      for (const matrix of record.placements ?? []) {
        const changeModel = await loadPlaced(record.blob, matrix, current, target, label);
        if (!changeModel) {
          await cleanup();
          return;
        }
        const own = instancesOf(changeModel).map((instance) =>
          ownStyles(instance, ['color', 'opacity', 'visible']),
        );
        const faces = drawChange(changeModel, record);
        loaded.push({ model: changeModel, matrix, instances: [], own, faces, hasKept: false });
      }
    } else if (kind === 'moved' && record.blob) {
      for (const matrix of record.placements ?? []) {
        const outlineModel = await loadPlaced(record.blob, matrix, current, target, label);
        if (!outlineModel) {
          await cleanup();
          return;
        }
        drawOldPlace(outlineModel);
        loaded.push({ model: outlineModel, matrix, instances: [] });
      }
    }
    if (!current()) {
      await cleanup();
      return;
    }
    entry.drawn = loaded;
    entry.instances = resolvedInstances;
    entry.wholeTarget = wholeTarget;
    entry.appliedFingerprint = record.fingerprint;
    entry.appliedModel = model;
    coverRecord(entry, model);
  }

  /** Applies every pending or active `part_diff` record for `target` against its loaded model. */
  async function applyTargetDiffs(target) {
    const diff = diffs.get(target);
    if (!diff) return;
    for (const entry of [...diff.records.values()]) await applyRecord(diff, entry);
    recover(target);
    syncCompare();
    changed();
  }

  /**
   * Records a `part_diff` for `record.target` and draws it once the saved model with
   * `record.fingerprint` is loaded. Older runs never replace a newer run.
   */
  async function showDiff(record, settled = false) {
    viewer = ensureViewer() ?? viewer;
    if (
      !viewer ||
      stopped ||
      typeof record?.target !== 'string' ||
      typeof record?.fingerprint !== 'string' ||
      typeof record?.change !== 'string'
    )
      return;
    const run = `${record.activity}`;
    let diff = diffs.get(record.target);
    if (diff && Number(diff.run) > Number(record.activity)) return;
    if (!diff || Number(diff.run) < Number(record.activity)) {
      diff = await diffFor(record.target, run);
      if (!diff) return;
      if (settled || runFinished(record.activity)) {
        diff.finished = true;
        diff.handed = true;
      }
    }
    const key = diffKey(record);
    const existing = diff.records.get(key);
    if (existing && sameDiff(existing.record, record)) {
      await applyRecord(diff, existing);
      syncCompare();
      changed();
      return;
    }
    if (existing) await dropRecord(existing);
    const entry = {
      key,
      diff,
      record,
      drawn: [],
      held: new Map(),
      instances: [],
      wholeTarget: false,
      appliedFingerprint: undefined,
      appliedModel: undefined,
    };
    diff.records.set(key, entry);
    const handoff = handoffs.get(record.target);
    if (handoff && handoff.run === run && !handoff.fingerprint) {
      handoff.fingerprint = record.fingerprint;
      if (catalogVisible[record.target] === record.fingerprint) {
        handoffs.delete(record.target);
        await handOff(record.target, run);
      }
    }
    await applyRecord(diff, entry);
    syncCompare();
    changed();
  }

  /**
   * Records that comparisons finished for `record.target` at `record.fingerprint`. Events with
   * `cut: true` are ignored so a cancelled older run never marks a target done.
   */
  async function showDiffDone(record, settled = false) {
    if (
      stopped ||
      !record ||
      record.cut === true ||
      typeof record.target !== 'string' ||
      typeof record.fingerprint !== 'string'
    )
      return;
    const run = `${record.activity}`;
    let diff = diffs.get(record.target);
    if (diff && Number(diff.run) > Number(record.activity)) return;
    if (!diff || Number(diff.run) < Number(record.activity)) {
      diff = await diffFor(record.target, run);
      if (!diff) return;
      if (settled || runFinished(record.activity)) {
        diff.finished = true;
        diff.handed = true;
      }
    }
    diff.done = true;
    diff.doneFingerprint = record.fingerprint;
    const handoff = handoffs.get(record.target);
    if (handoff && handoff.run === run && !handoff.fingerprint) {
      handoff.fingerprint = record.fingerprint;
      if (catalogVisible[record.target] === record.fingerprint) {
        handoffs.delete(record.target);
        await handOff(record.target, run);
      }
    }
    syncCompare();
    changed();
  }

  /**
   * A finished run's saved model shows: the parts it streamed go, and any `part_diff` records
   * waiting for its fingerprint apply in their place.
   */
  async function handOff(target, expectedRun) {
    const diff = diffs.get(target);
    if (!diff || (expectedRun !== undefined && diff.run !== expectedRun)) return;
    diff.handed = true;
    if (following()) await leaveReplay();
    for (const entry of [...diff.streamed.values()]) {
      await dropStreamed(entry);
      diff.streamed.delete(entry.path);
    }
    await applyTargetDiffs(target);
  }

  /** A target's saved model or visibility changed: re-cover streamed parts and saved diffs. */
  function recover(target) {
    const diff = diffs.get(target);
    if (!diff) return;
    const model = modelFor(target);
    if (diff.streamed.size) {
      const instances = instancesOf(model);
      const match = partMatcher(instances);
      for (const entry of diff.streamed.values())
        coverStreamed(entry, model, instances[match(entry.path)]);
    }
    for (const entry of diff.records.values())
      coverRecord(entry, modelForFingerprint(target, entry.record.fingerprint));
  }

  /** A build or analysis finished. `replayed`: the page opened after it; only its state is kept. */
  async function finishRun(activity, replayed = false) {
    const run = `${activity.id}`;
    finishedRuns.add(run);
    const compared = comparedOf(activity);
    if (compared) runCompared.set(run, compared);
    going.delete(run);
    const target = runTarget(activity) ?? targets.get(run);
    targets.delete(run);
    if (activity.arguments?.entry) running.delete(activity.arguments.entry);
    if (target) running.delete(target);
    const runDiffs = diffsOfRun(run);
    if (!target || replayed) {
      for (const { target: name, diff } of runDiffs) {
        for (const entry of [...diff.streamed.values()]) await dropStreamed(entry);
        diff.streamed.clear();
        if (!diff.records.size && !diff.done) await clearDiff(name);
      }
      return;
    }
    if (activity.error || activity.tool !== 'build') {
      for (const { target: name, diff } of runDiffs) {
        for (const entry of [...diff.streamed.values()]) await dropStreamed(entry);
        diff.streamed.clear();
        if (!diff.records.size && !diff.done) await clearDiff(name);
        else {
          diff.finished = true;
          diff.handed = true;
          await applyTargetDiffs(name);
        }
      }
      return;
    }
    const existing = diffs.get(target);
    const superseded = Boolean(existing && Number(existing.run) > Number(run));
    if (superseded && !runDiffs.length) return;
    if (!superseded) {
      const current = await diffFor(target, run);
      if (current && !runDiffs.some((item) => item.diff === current))
        runDiffs.push({ target, diff: current });
    }
    // Its parts are built.
    for (const { diff: item } of runDiffs) {
      item.finished = true;
      for (const entry of item.streamed.values()) built(entry.model);
    }
    for (const { target: name, diff: item } of runDiffs) {
      if (name === target && superseded) continue;
      if (name !== target && item.streamed.size === 0) {
        item.handed = true;
        continue;
      }
      const fp = targetFingerprint(activity, target, name, item);
      if (fp && catalogVisible[name] === fp) {
        handoffs.delete(name);
        await handOff(name, run);
      } else {
        handoffs.set(name, {
          run,
          main: target,
          fingerprint: fp,
          prior: catalogVisible[name],
          at: Date.now(),
        });
      }
    }
    syncCompare();
    changed();
  }

  /** The target of the saved model a render drew. */
  const renderTarget = (activity) =>
    activity?.presentation?.artifact ??
    activity?.result?.artifact ??
    activity?.arguments?.artifact ??
    activity?.arguments?.model;
  /** The model a render drew: the saved model of its target, when the page shows it. */
  const renderModel = (activity) => modelFor(renderTarget(activity));
  /** The request a render's capture drew: golf live's resolved one once it has it. */
  const renderRequest = (activity) =>
    activity?.result?.resolved_render ?? activity?.arguments ?? {};

  /** Hides `model` while a render shows, as its capture drew only its own model. */
  function putAway(model) {
    if (!showing || model.name === showing.model.name || showing.away.has(model.name)) return;
    showing.away.add(model.name);
    showing.others.push(ownStyles(model, ['visible']));
    model.style({ visible: false });
  }
  /** Takes a render's request off the view: its styles, section and hidden edges. */
  function dropReplay(state) {
    try {
      state.scene.clear();
    } catch (error) {
      // The render's model was removed: what it styled went with it.
      console.warn('golf follow:', error);
    }
    for (const saved of state.others) restoreStyles(saved, { visible: false });
  }
  /**
   * Shows render `activity` (`key` is its activity id) on the view as its capture drew it:
   * its request applied to its model, the other models and the query's colours put away. Gives the
   * camera of its first image, or `undefined` when the page does not show its model. A render shown
   * before gives way, and the view the user had before it is kept to go back to.
   */
  function applyReplay(key, activity) {
    const model = renderModel(activity);
    if (!viewer || !model) return undefined;
    const request = renderRequest(activity);
    const previous = showing;
    if (previous) dropReplay(previous);
    // The capture drew no query's colours.
    unquery();
    // The capture drew no revision slider.
    closeCompare();
    showing = {
      key,
      activity,
      model,
      others: [],
      away: new Set(),
      view: previous?.view ?? viewer.getView(),
    };
    // The changes drawn over the saved parts go while the render shows.
    for (const target of diffs.keys()) recover(target);
    for (const other of viewer.models ?? []) if (other.name !== model.name) putAway(other);
    try {
      showing.scene = applyRender(viewer, model, request);
    } catch (error) {
      console.warn('golf follow: cannot show the render', error);
      const failed = showing;
      showing = undefined;
      for (const saved of failed.others) restoreStyles(saved, { visible: false });
      for (const target of diffs.keys()) recover(target);
      return undefined;
    }
    replayBar.hidden = false;
    element.dataset.replay = key;
    changed();
    return showing.scene.camera(firstView(request));
  }
  /**
   * The view shows the model again, not the render: the render's request comes off, and the other
   * models and the changes show again. `back` moves the camera to where the user had it before.
   */
  async function leaveReplay(back = false) {
    const state = showing;
    if (!state) return;
    showing = undefined;
    dropReplay(state);
    replayBar.hidden = true;
    delete element.dataset.replay;
    for (const target of diffs.keys()) recover(target);
    syncCompare();
    changed();
    if (back && viewer && state.view)
      await moveCamera(viewer, () => viewer.camera.setState(state.view));
  }
  backButton.addEventListener('click', () => later(() => leaveReplay(true)));
  const onEscape = (event) => {
    if (event.key !== 'Escape' || !showing || event.defaultPrevented) return;
    if (event.target?.closest?.('input, textarea, select, [contenteditable="true"]')) return;
    later(() => leaveReplay(true));
  };
  globalThis.document?.addEventListener('keydown', onEscape);
  cleanups.push(() => globalThis.document?.removeEventListener('keydown', onEscape));

  /** Resolves once the page shows the saved model `target`, or after `SHOW_WAIT_MS`. */
  function untilShown(target) {
    if (!target || modelFor(target) || !entries?.includes(target)) return Promise.resolve();
    return new Promise((resolve) => {
      const timer = clock.setTimeout(done, SHOW_WAIT_MS);
      const item = { target, resolve: done };
      function done() {
        clock.clearTimeout(timer);
        waiting = waiting.filter((other) => other !== item);
        resolve();
      }
      waiting.push(item);
    });
  }

  /** The saved model a render drew, and the camera of its first image, when the page shows it. */
  function renderView(activity) {
    const model = renderModel(activity);
    if (!viewer || !model) return undefined;
    const request = renderRequest(activity);
    return { model, request, camera: renderCamera(viewer, model, request) };
  }

  /**
   * A small picture of a render, drawn from the model the page shows at the render's camera as the
   * render's capture drew it: its request (section, hidden and faint parts, highlights), with no
   * change, query colour or out-of-date look on the model. A PNG `Blob`, or `undefined` while the
   * page does not show its model.
   */
  async function renderThumbnail(activity) {
    if (stopped || activity?.error) return undefined;
    // A picture never makes the page's viewer: a stage that shows no model stays empty.
    const view = renderView(activity);
    if (!view) return undefined;
    const { model, request, camera } = view;
    const size = { camera, width: 160, height: 120 };
    // The view shows the render as its capture drew it already.
    if (showing?.activity?.id === activity.id && showing.model === model)
      return viewer.capture(size);
    // The request on the model for the picture alone; the other models, the changes over the
    // saved parts, the query's colours and the out-of-date look are left out of it.
    const target = renderTarget(activity);
    const diff = target ? diffs.get(target) : undefined;
    const activeCompare = compare?.controller;
    let suspended = false;
    if (activeCompare?.setSuspended) {
      try {
        const count = thumbnailSuspends.get(activeCompare) ?? 0;
        if (count === 0) activeCompare.setSuspended('presentation', true);
        thumbnailSuspends.set(activeCompare, count + 1);
        suspended = true;
      } catch {
        /* The controller was disposed. */
      }
    }
    let colours;
    let scene;
    try {
      if (diff) for (const entry of diff.records.values()) releaseRecordHolds(entry);
      colours = queried?.saved;
      if (colours) unhighlight(colours);
      scene = applyRender(viewer, model, request);
      const style = [
        ...(viewer.models ?? [])
          .filter((item) => item.name !== model.name)
          .map((item) => ({ target: item, style: { visible: false } })),
        { target: model, style: { opacity: 1, depthMode: 'normal' } },
        ...scene.visible.map((instance) => ({ target: instance, style: { visible: true } })),
      ];
      return await viewer.capture({ ...size, style });
    } finally {
      scene?.clear();
      if (suspended) {
        const left = (thumbnailSuspends.get(activeCompare) ?? 1) - 1;
        if (left > 0) thumbnailSuspends.set(activeCompare, left);
        else {
          thumbnailSuspends.delete(activeCompare);
          if (compare?.controller === activeCompare) {
            try {
              activeCompare.setSuspended('presentation', false);
            } catch {
              /* The controller was disposed while capturing. */
            }
          }
        }
      }
      if (target) recover(target);
      if (colours && queried?.saved === colours) queried.saved = highlight(colours.target);
    }
  }

  /** Colours `faces` of `instance` until the next query, and shows its saved part to show them. */
  function setQueried(instance, faces) {
    unquery();
    queried = { saved: highlight(faces), key: partKey(instance) };
    recoverAll();
  }
  /** Faces `faces` of `instance`, or the whole part, coloured and framed for the user. */
  async function showFaces(instance, faces) {
    const ids = presentationFaces(instance, faces);
    setQueried(instance, instance.faces(ids.length ? ids : instance.faceIds));
    await moveCamera(viewer, () => viewer.camera.fit(instance));
  }

  async function queryFinished(activity, replayed = false) {
    const presentation = activity.presentation ?? {};
    const faces = presentation.faces ?? [];
    if (activity.error || !viewer) return;
    if (!faces.length) return;
    // A query of a model of another target tree plays once that model has loaded.
    if (!replayed && following()) await untilShown(presentation.artifact);
    const model = modelFor(presentation.artifact);
    const instance =
      (presentation.parts?.length === 1 && findPart(model, presentation.parts[0])) ||
      instancesOf(model).find((item) => presentationFaces(item, faces).length === faces.length);
    if (!instance || showing) return;
    const ids = presentationFaces(instance, faces);
    if (ids.length !== faces.length) return;
    const selection = instance.faces(ids);
    setQueried(instance, selection);
  }
  function highlight(faces) {
    const saved = ownStyles(faces, ['color']);
    faces.style({ color: QUERY_COLOUR });
    return saved;
  }
  /** Puts back the faces' colours, where no other code changed them since. */
  function unhighlight(saved) {
    restoreStyles(saved, { color: QUERY_COLOUR });
  }
  /** Puts back the colours of the faces the last query highlighted. */
  function unquery() {
    if (!queried) return;
    unhighlight(queried.saved);
    queried = undefined;
    recoverAll();
  }
  /** Whether a query's run finished more than a few seconds ago: it is history, not news. */
  function staleQuery(record) {
    if (!shown()) return true;
    const activity = feed.state?.activities?.find((item) => item.id === record.activity);
    if (activity?.finished == null) return false;
    return Date.now() / 1000 - activity.finished > QUERY_STALE_SECONDS;
  }

  /** Briefly colour the faces a running script queried, keeping the user’s camera. */
  async function playQuery(record) {
    viewer = ensureViewer() ?? viewer;
    if (!viewer || stopped) return;
    const diff = diffs.get(record.target);
    const streamed =
      typeof record.part === 'string' && diff?.run === `${record.activity}`
        ? diff.streamed.get(record.part)
        : undefined;
    const saved = streamed ? undefined : modelFor(record.target);
    const found = streamed
      ? instancesOf(streamed.model)[0]
      : typeof record.part === 'string'
        ? findPart(saved, record.part)
        : undefined;
    const instance = found || undefined;
    if (!instance || showing) return;
    const ids = presentationFaces(instance, record.faces);
    // A saved part a change covers shows while the query plays on it.
    const onSaved = streamed ? undefined : instance;
    // The faces' own colours, or a highlight, come back after.
    await uncoverWhile(onSaved, async () => {
      const before = highlight(instance.faces(ids.length ? ids : instance.faceIds));
      await new Promise((resolve) => clock.setTimeout(resolve, QUERY_HIGHLIGHT_MS));
      unhighlight(before);
    });
  }

  /**
   * Reconciles `diffs` with the snapshot or checkpoint's `part_diffs` and `part_diffs_done`:
   * clears superseded targets and entries, and draws the current ones with no motion.
   */
  function showSnapshotChanges() {
    const snapshotDiffs = (feed.state?.part_diffs ?? []).filter(
      (record) => record && typeof record.target === 'string',
    );
    const snapshotDone = (feed.state?.part_diffs_done ?? []).filter(
      (record) => record && typeof record.target === 'string' && record.cut !== true,
    );
    later(async () => {
      const expected = new Map();
      const ensureExpected = (target, run) => {
        let item = expected.get(target);
        if (!item || run > item.run) {
          item = { run, keys: new Set(), done: undefined };
          expected.set(target, item);
        }
        return item;
      };
      for (const record of snapshotDiffs) {
        const item = ensureExpected(record.target, Number(record.activity));
        if (Number(record.activity) === item.run) item.keys.add(diffKey(record));
      }
      for (const record of snapshotDone) {
        const item = ensureExpected(record.target, Number(record.activity));
        if (Number(record.activity) === item.run) item.done = record;
      }
      let mutated = false;
      for (const [target, diff] of [...diffs.entries()]) {
        const want = expected.get(target);
        if (!want) {
          if (diff.streamed.size > 0 && going.has(diff.run)) {
            for (const entry of [...diff.records.values()]) {
              await dropRecord(entry);
              mutated = true;
            }
            diff.records.clear();
            if (diff.done || diff.doneFingerprint !== undefined) {
              diff.done = false;
              diff.doneFingerprint = undefined;
              mutated = true;
            }
            showUnchanged(diff);
          } else {
            await clearDiff(target);
            mutated = true;
          }
          continue;
        }
        if (Number(diff.run) > want.run) continue;
        if (Number(diff.run) < want.run) {
          await clearDiff(target);
          mutated = true;
          continue;
        }
        for (const [key, entry] of [...diff.records.entries()]) {
          if (!want.keys.has(key)) {
            await dropRecord(entry);
            diff.records.delete(key);
            mutated = true;
          }
        }
        if (!want.done && (diff.done || diff.doneFingerprint !== undefined)) {
          diff.done = false;
          diff.doneFingerprint = undefined;
          showUnchanged(diff);
          mutated = true;
        }
        if (!going.has(diff.run)) {
          if (diff.streamed.size > 0) {
            for (const entry of [...diff.streamed.values()]) await dropStreamed(entry);
            diff.streamed.clear();
            mutated = true;
          }
          if (!diff.finished || !diff.handed) {
            diff.finished = true;
            diff.handed = true;
            mutated = true;
          }
        }
      }
      for (const record of snapshotDiffs) await showDiff(record, true);
      for (const record of snapshotDone) await showDiffDone(record, true);
      if (mutated) {
        syncCompare();
        changed();
      }
    });
  }

  /**
   * Clears older target diffs when a newer build or analysis starts, updates, or finishes with
   * those targets in `activityTargets` (or `artifact`), matching `golf-feed.js`.
   */
  function clearOlderTargets(runId, activityTargets, artifact) {
    if (!Number.isSafeInteger(runId)) return;
    const names = new Set();
    for (const entry of activityTargets ?? []) {
      if (
        typeof entry?.target === 'string' &&
        (entry.state === 'building' || entry.state === 'built' || entry.state === 'failed')
      )
        names.add(entry.target);
    }
    if (typeof artifact === 'string') names.add(artifact);
    if (!names.size) return;
    later(async () => {
      let cleared = false;
      for (const target of names) {
        const existing = diffs.get(target);
        if (existing && Number(existing.run) < runId) {
          await clearDiff(target);
          cleared = true;
        }
      }
      if (cleared) {
        syncCompare();
        changed();
      }
    });
  }

  /** The runs going are those the feed's state has not seen finish. */
  function syncGoing() {
    going.clear();
    for (const item of feed.state?.activities ?? [])
      if (RUN_TOOLS.includes(item.tool) && item.finished == null) {
        going.add(`${item.id}`);
        const target = runTarget(item);
        if (target) running.add(target);
      }
  }
  // The feed may have read records before the page made its follower: a run going then, and the
  // parts it showed, which the page shows once the feed is live.
  syncGoing();
  showSnapshotChanges();
  const partReplay = createPartReplay(Boolean(feed.state?.parts_shown?.length));

  /** Whether the page shows saved model `entry` (a project model's or analysis's name). */
  const shows = (entry) => displayed === null || displayed.has(entry);
  const sameSet = (a, b) =>
    a === b || (a !== null && b !== null && a.size === b.size && [...a].every((x) => b.has(x)));
  /**
   * Shows the saved models `next` (`null` for all): the page reads the project again, and what the
   * follower drew for the models that go goes with them.
   */
  function setDisplayed(next) {
    if (sameSet(displayed, next)) return;
    displayed = next;
    if (showing && !shows(renderTarget(showing.activity))) later(() => leaveReplay());
    for (const target of [...diffs.keys()]) if (!shows(target)) later(() => clearDiff(target));
    refreshProject();
    changed();
  }
  /**
   * Reads which models the agent's work shows (`focusSteps`). While following, the page shows them
   * at each new command, also after the user chose models of another tree in the history; while
   * not, it only adds the models the agent's work adds, and keeps the rest until following is
   * turned on.
   */
  function syncFocus() {
    if (!entries) return;
    const next = focusSteps(feed.state?.activities, entries);
    const moved = !sameSet(next.shown, focus.shown);
    const newer = next.latest !== focus.latest;
    focus = next;
    if (following() && (moved || newer)) setDisplayed(next.shown);
    else if (!moved) return;
    else if (next.shown === null) setDisplayed(null);
    else if (displayed !== null) setDisplayed(new Set([...displayed, ...next.shown]));
    changed();
  }
  /** Shows the saved model `target` for the user's own choice, with the models connected to it. */
  async function bring(target) {
    if (!target || shows(target) || !entries?.includes(target)) return;
    const trees = targetTrees(feed.state?.activities);
    const base = displayed ?? new Set(entries);
    setDisplayed(new Set([...[...base].filter((name) => trees.connected(target, name)), target]));
    await untilShown(target);
  }

  const unsubscribe = feed.subscribe?.((_source, change) => {
    if (stopped) return;
    const data = change?.data;
    // A record from before the page opened: keep what it says, play nothing.
    const replayed = change?.replay === true;
    if (['exploration', 'pose'].includes(change?.type) && following() && !replayed)
      drawExploration(data);
    if (['snapshot', 'state_changed', 'exploration_history'].includes(change?.type) && following())
      drawExploration(latestExploration());
    if (change?.type === 'generation') drawExploration(null);
    if (change?.type === 'generation') {
      queries.clear();
      later(async () => {
        runOff.clear();
        finishedRuns.clear();
        runCompared.clear();
        await clearAll();
      });
      later(() => leaveReplay());
    }
    if (
      change?.type === 'generation' ||
      change?.type === 'snapshot' ||
      change?.type === 'state_changed'
    ) {
      syncGoing();
      showSnapshotChanges();
    }
    if (change?.type === 'query' && data && Array.isArray(data.faces) && !replayed && shown())
      void queries.push(data);
    // Parts from a snapshot or replayed records: whether their run is still going is known only
    // once the feed has caught up. Then the page shows those of runs still going.
    const caughtUp = partReplay.change(change, feed);
    for (const record of caughtUp) later(() => showPart(record));
    if (change?.type === 'part_shown' && data) {
      if (typeof data.target === 'string' && !runFinished(data.activity)) running.add(data.target);
      if (replayed) targets.set(`${data.activity}`, data.target);
      // The parts the feed caught up on include this one.
      else if (!caughtUp.length) later(() => showPart(data));
    }
    // Changes arrive once a target publishes, and a page that opens later replays them: those of
    // each target's latest run draw until the next run of the target.
    if (change?.type === 'part_diff' && data && typeof data.target === 'string')
      later(() => showDiff(data));
    if (change?.type === 'part_diff_done' && data && typeof data.target === 'string')
      later(() => showDiffDone(data));
    // The commands and their targets say which models to show; parts and queries do not.
    if (
      !['part_shown', 'part_diff', 'part_diff_done', 'query', 'blob_registered', 'status'].includes(
        change?.type,
      )
    )
      syncFocus();
    const activity = data?.activity;
    if (change?.type === 'activity_targets' && data && Array.isArray(data.targets)) {
      clearOlderTargets(Number(data.activity), data.targets, undefined);
    }
    if (
      (change?.type === 'activity_started' ||
        change?.type === 'activity_updated' ||
        change?.type === 'activity_finished') &&
      activity &&
      RUN_TOOLS.includes(activity.tool)
    ) {
      clearOlderTargets(activity.id, activity.targets, activity.result?.artifact);
    }
    if (change?.type === 'activity_started' && activity) {
      if (RUN_TOOLS.includes(activity.tool) && !runFinished(activity.id)) {
        const run = `${activity.id}`;
        going.add(run);
        const target = runTarget(activity);
        if (target) {
          running.add(target);
          later(async () => {
            const existing = diffs.get(target);
            if (!existing || Number(existing.run) < Number(activity.id)) await diffFor(target, run);
          });
        }
      }
    }
    if (change?.type === 'activity_finished' && activity) {
      if (RUN_TOOLS.includes(activity.tool)) later(() => finishRun(activity, replayed));
      if (QUERY_TOOLS.includes(activity.tool)) play(() => queryFinished(activity, replayed));
    }
  });

  return {
    get attention() {
      return attention.state;
    },
    get following() {
      return following();
    },
    /** The activity id of the render the view shows as it drew it, if any. */
    get showingRender() {
      return showing?.key;
    },
    /** The saved model the render the view shows drew, if any. */
    get showingModel() {
      return showing ? renderTarget(showing.activity) : undefined;
    },
    connect(make, refresh = () => {}) {
      ensureViewer = make;
      refreshProject = refresh;
    },
    attach(next) {
      if (attached.has(next)) return;
      attached.add(next);
      viewer = next;
      // A saved part the user selects shows in place of its change, with the selection's colours.
      const stop = next.on?.('selectionchange', (event) => {
        selected = (event?.selection ?? []).flatMap((item) => {
          const node = item?.instance ?? item;
          if (typeof node?.path === 'string' && node.model?.name)
            return [{ model: node.model.name, path: node.path }];
          return typeof item?.name === 'string' && item.path === undefined
            ? [{ model: item.name, path: '' }]
            : [];
        });
        recoverAll();
      });
      if (stop) cleanups.push(stop);
    },
    shows,
    /** Calls `listener` when the changes drawn, the render shown, the models or following change. */
    onChange(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    /**
     * A new saved model of `entry` takes the place of the old one, which the caller removes: the
     * follower keeps nothing of it, as golf live draws what changed.
     */
    retire(entry, model) {
      const handoff = handoffs.get(entry);
      if (handoff) handoff.replaced = true;
      if (showing?.model === model) later(() => leaveReplay());
      return false;
    },
    presented(catalog, visible, findModel) {
      catalogFind = findModel;
      const same = JSON.stringify(visible) === JSON.stringify(catalogVisible);
      catalogVisible = visible;
      if (!same) drawExploration(following() ? latestExploration() : null);
      entries = [...Object.keys(catalog?.models ?? {}), ...Object.keys(catalog?.reports ?? {})];
      syncFocus();
      for (const item of waiting.filter((other) => visible[other.target] !== undefined))
        item.resolve();
      const readyHandoffs = new Set();
      const now = Date.now();
      for (const [target, handoff] of handoffs) {
        const fingerprint = visible[target];
        // Wait for the saved model of the run; without its fingerprint, for a replaced or new model.
        const matched = handoff.fingerprint
          ? fingerprint === handoff.fingerprint
          : Boolean(handoff.replaced) ||
            (fingerprint !== undefined && fingerprint !== handoff.prior);
        if (matched || now - handoff.at >= 10000) readyHandoffs.add(target);
      }
      // Once the build's main target is ready (or has no pending handoff), any input target that
      // streamed parts with no saved replacement in the catalog (or with an unchanged saved model
      // and no expected new fingerprint) drops its temporary streamed models too.
      const catalogNames = new Set(entries);
      for (const [target, handoff] of handoffs) {
        if (readyHandoffs.has(target) || target === handoff.main) continue;
        const mainPending = handoffs.has(handoff.main) && !readyHandoffs.has(handoff.main);
        if (mainPending) continue;
        const fingerprint = visible[target];
        if (!catalogNames.has(target) || (!handoff.fingerprint && fingerprint !== undefined))
          readyHandoffs.add(target);
      }
      for (const target of readyHandoffs) {
        const handoff = handoffs.get(target);
        handoffs.delete(target);
        later(() => handOff(target, handoff?.run));
      }
      // Apply any pending `part_diff` records whose fingerprint now matches, and re-cover the rest.
      for (const target of diffs.keys()) later(() => applyTargetDiffs(target));
      // A render shows only its own model, also when others load while it shows.
      if (showing) for (const model of viewer?.models ?? []) putAway(model);
      if (!same) changed();
    },
    /** The user hid or showed parts: what the follower draws of them follows. */
    userHiddenChanged() {
      if (exploration) drawExploration(exploration);
      // A page may hide many parts in one task (`syncUnchanged`): one recovery after them.
      if (recoveryQueued) return;
      recoveryQueued = true;
      later(async () => {
        recoveryQueued = false;
        recoverAll();
      });
    },
    /** The target and part path of `model` when the follower draws it, else `undefined`. */
    partOf(model) {
      return model?.name ? owners.get(model.name) : undefined;
    },
    /**
     * The marks the history gives command `row` (`history.js`): while following is off, the models
     * its work would have cleared, which the page still shows.
     */
    asideMarks(row) {
      if (following() || displayed === null) return [];
      const kept = (focus.removed.get(row.key) ?? []).filter(
        (name) => displayed.has(name) && !focus.shown?.has(name),
      );
      return kept.length
        ? [
            {
              kind: 'kept',
              text: `Still shown: ${kept.join(', ')}`,
              title:
                'This work is on another target tree. Follow agent is off, so the page keeps the models you look at; turn it on to show only this tree.',
            },
          ]
        : [];
    },
    /**
     * The change marks of the saved parts `instances` of `target` (`CHANGE_MARKS`, or `streamed`
     * for a part a running build sent again), as a map from instance to mark.
     */
    partMarks(target, instances) {
      const out = new Map();
      const diff = diffs.get(target);
      if (!diff) return out;
      const fp = catalogVisible[target];
      const byPath = new Map(instances.map((inst) => [inst.path, inst]));
      for (const entry of diff.records.values()) {
        if (entry.appliedFingerprint !== fp) continue;
        const mark = CHANGE_MARKS[entry.record.change];
        if (!mark) continue;
        for (const inst of entry.instances) {
          const matched = byPath.get(inst.path);
          if (matched) out.set(matched, mark);
        }
      }
      if (diff.streamed.size) {
        const match = partMatcher(instances);
        for (const entry of diff.streamed.values()) {
          if (!entry.model) continue;
          const index = match(entry.path);
          if (index >= 0 && !out.has(instances[index])) out.set(instances[index], 'streamed');
        }
      }
      return out;
    },
    /**
     * The parts a build of `target` sent or removed that its saved model `instances` lack, as
     * `{ path, mark, instances }`: `instances` are those of the model the follower lists for the
     * part in the assembly tree, under the saved model.
     */
    newParts(target, instances) {
      const out = [];
      const diff = diffs.get(target);
      if (!diff) return out;
      const fp = catalogVisible[target];
      for (const entry of diff.records.values()) {
        if (entry.appliedFingerprint !== fp || entry.record.change !== 'removed') continue;
        for (const item of entry.drawn) {
          out.push({
            path: entry.record.name ?? 'removed',
            mark: CHANGE_MARKS.removed,
            instances: instancesOf(item.model),
          });
        }
      }
      if (diff.streamed.size) {
        const match = partMatcher(instances);
        for (const entry of diff.streamed.values()) {
          if (!entry.model || match(entry.path) >= 0) continue;
          out.push({
            path: entry.path,
            mark: 'added',
            instances: instancesOf(entry.model),
          });
        }
      }
      return out;
    },
    /**
     * What build `id` (an activity id) changed across all its targets while the page draws them:
     * `{ target, parts, on, failures? }`, `parts` the total number of changed part records across
     * its targets (0 once every compared target has its `part_diff_done` event with no changes),
     * `on` whether the run's changes show, and `failures` (`{ name, reason }[]`) when any
     * comparison failed. `undefined` while no finished target has changes and comparisons are not
     * all done.
     */
    runChanges(id) {
      const run = `${id}`;
      const found = diffsOfRun(run).filter(({ diff }) => diff.finished);
      if (!found.length) return undefined;
      let parts = 0;
      const failures = [];
      for (const { target, diff } of found) {
        parts += diff.records.size;
        for (const entry of diff.records.values()) {
          if (entry.record.change !== 'failed') continue;
          failures.push({
            name:
              typeof entry.record.name === 'string' && entry.record.name
                ? entry.record.name
                : target,
            reason: typeof entry.record.reason === 'string' ? entry.record.reason : '',
          });
        }
      }
      if (!parts) {
        const activity = feed.state?.activities?.find((item) => `${item?.id}` === run);
        const expected = runCompared.get(run) ?? comparedOf(activity);
        const byTarget = new Map(found.map(({ target, diff }) => [target, diff]));
        const allDone = expected?.length
          ? expected.every((name) => byTarget.get(name)?.done === true)
          : found.every(({ diff }) => diff.done);
        if (!allDone) return undefined;
      }
      return {
        target: found[0].target,
        parts,
        on: !runOff.has(run),
        ...(failures.length ? { failures } : {}),
      };
    },
    /**
     * Shows (`on`) or hides the changes of build `id` across every target of the run, including
     * targets whose records arrive later, and updates the revision slider once. Hidden, the saved
     * parts show as they are. A new run of a target draws its own changes again.
     */
    setRunChanges(id, on) {
      return later(async () => {
        const run = `${id}`;
        const off = !on;
        const had = runOff.has(run);
        if (off) runOff.add(run);
        else runOff.delete(run);
        const found = diffsOfRun(run);
        let toggled = had !== off;
        for (const { target, diff } of found) {
          if (Boolean(diff.off) === off) continue;
          diff.off = off;
          recover(target);
          toggled = true;
        }
        if (!toggled) return;
        syncCompare();
        changed();
      });
    },
    /** Moves the camera smoothly, whatever the attention: for the user's own choices. */
    moveCamera: (apply) => (viewer ? moveCamera(viewer, apply) : undefined),
    renderThumbnail,
    /** Frames the saved model `target`, shown first if the page does not show it. */
    async showTarget(target) {
      await bring(target);
      // The user's choice takes the place of the render shown.
      await leaveReplay();
      const model = modelFor(target);
      if (viewer && model) await moveCamera(viewer, () => viewer.camera.fit(model));
    },
    /**
     * Shows a render on the view as it drew it, whatever the Follow agent toggle says, until the
     * agent's next render, query or run that sends parts, or until the user leaves it.
     */
    showRender(activity, key = `render:${activity?.id}`) {
      return later(async () => {
        await bring(renderTarget(activity));
        const camera = applyReplay(key, activity);
        if (camera) await moveCamera(viewer, () => viewer.camera.copy(camera));
      });
    },
    /** Colours the faces a finished query named and frames them. */
    async showQuery(activity) {
      const presentation = activity?.presentation ?? {};
      const faces = presentation.faces ?? [];
      await bring(presentation.artifact ?? activity?.result?.artifact);
      // Only a model the page shows: a stage that shows none stays empty.
      const model = modelFor(presentation.artifact ?? activity?.result?.artifact);
      if (!viewer || !model) return;
      await leaveReplay();
      const instance =
        (presentation.parts?.length === 1 && findPart(model, presentation.parts[0])) ||
        (faces.length &&
          instancesOf(model).find(
            (item) => presentationFaces(item, faces).length === faces.length,
          ));
      if (instance) await showFaces(instance, faces);
      else await moveCamera(viewer, () => viewer.camera.fit(model));
    },
    replayExploration(event) {
      drawExploration(event);
    },
    /** Colours the faces of a query a script made (a `query` record) and frames them. */
    async replayQuery(record) {
      await bring(record?.target);
      const model = modelFor(record?.target);
      if (!viewer || !model) return;
      await leaveReplay();
      const instance = typeof record.part === 'string' ? findPart(model, record.part) : undefined;
      if (instance) await showFaces(instance, record.faces ?? []);
      else await moveCamera(viewer, () => viewer.camera.fit(model));
    },
    /**
     * Moves the camera smoothly for the agent, only while following. While a pointer is held on the
     * view, returns at once and moves once it is up, unless a later agent move came first.
     */
    agentMove(apply) {
      return move(apply);
    },
    /** Removes everything the follower added: its models, marks, buttons and listeners. */
    dispose() {
      if (stopped) return;
      stopped = true;
      queries.dispose();
      unsubscribe?.();
      attention.dispose();
      for (const cleanup of cleanups.splice(0)) cleanup();
      unquery();
      closeCompare();
      if (showing) {
        dropReplay(showing);
        showing = undefined;
      }
      for (const item of [...waiting]) item.resolve();
      listeners.clear();
      // The work queue stops at `stopped`; the models it kept go now.
      const kept = [...diffs.keys()];
      void (async () => {
        for (const target of kept) await clearDiff(target);
        handoffs.clear();
        runOff.clear();
        finishedRuns.clear();
        runCompared.clear();
      })().catch((error) => console.warn('golf follow:', error));
      overlay.remove();
    },
  };
}
