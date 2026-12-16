// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// What the stage does with no action from the agent: it shows the parts a build makes as it makes
// them, each pulsing and over everything while it is being built (until golf live finds what it
// changed, or the build ends), draws the volume each changed part added and removed, as golf live
// computed it (`part_change` records), shows each of the agent's renders as the render drew it,
// and frames the agent's queries. It shows the target tree the agent works on: work on a target that no run
// connects to the models shown clears them. The history (`history.js`) lists the runs. The page
// follows the agent until the user turns "Follow agent" off, and again once the user turns it on:
// moving the view or selecting does not change it. An agent's camera move waits while the user
// holds a pointer down on the view.

import { endMove, moveCamera } from './camera-move.js';
import { applyRender, ownStyles, restoreOwnStyles } from './cinema.js';
import { focusSteps, QUERY_TOOLS, RUN_TOOLS, runTarget, targetTrees } from './history.js';
import { captureScan, inspectScan } from './live-scan.js';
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
/** The marks of a part's change in the assembly tree, by the `change` of its `part_change` record. */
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
 * Whether the page follows the agent (`following`) or leaves the camera to the user (`off`). Only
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
 * `backlog` wait, only the newest is kept. Before each, the queue waits for `ready()` (so a query
 * never plays over a capture scan), then skips it when `stale(item)`, else awaits `play(item)`.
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
 * The index in `items` (`{ name, groups }`) of the part a `part_shown` or `part_change` record
 * names: by its whole path (`assembly.part`), else by its name, else by its last segment, else by a
 * path that ends with the other, where one item matches. -1 when none matches. golf live matches
 * the parts it compares the same way (`find` in `part_diff.rs`).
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

/** The role of a solid of a change transfer, from its name: `kept[0]`, `added[1]`, `removed[0]`. */
export function changeRole(name) {
  return /^(kept|added|removed)\[\d+\]$/.exec(name ?? '')?.[1];
}

/**
 * Draws a change transfer's model as a `part_change` record says: added solids solid green, removed
 * ones see-through red, kept ones mostly see-through, and the faces in the record's `hidden` not at
 * all, so no drawn face lies on another. The change takes no clicks: they reach the part it covers.
 * Gives the selections of the faces it hid.
 */
export function drawChange(model, record) {
  const hid = [];
  for (const instance of instancesOf(model)) {
    const role = changeRole(instance.name);
    const look =
      role === 'added'
        ? { color: ADDED_COLOUR, opacity: 1 }
        : role === 'removed'
          ? { color: REMOVED_COLOUR, opacity: REMOVED_OPACITY }
          : { opacity: UNCHANGED_OPACITY };
    instance.style({ ...look, pickable: false });
    const hidden = record?.hidden?.[instance.name];
    const faces = Array.isArray(hidden) ? hidden.filter((id) => instance.faceIds.includes(id)) : [];
    if (!faces.length) continue;
    const selection = instance.faces(faces);
    selection.style({ visible: false });
    hid.push(selection);
  }
  return hid;
}

/** Whether two `part_change` records say the same of the same part. */
export function sameChange(a, b) {
  const fields = (record) =>
    JSON.stringify(
      [
        'activity',
        'target',
        'part',
        'change',
        'of',
        'blob',
        'location',
        'old_location',
        'hidden',
      ].map((name) => record?.[name] ?? null),
    );
  return fields(a) === fields(b);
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
 * the camera move or scan that runs, so it does not go on when the page shows again, and the work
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
 * Numbers the agent's renders in the order they start. `started(key)` gives a new render its
 * number; `finished(key)` gives the number of the render that finished, and forgets it: 0 for a
 * render that started before the page heard of any, as it is older than all those. A render is the
 * latest while its number is `latest`.
 */
export function createRenderOrder() {
  const numbers = new Map();
  let latest = 0;
  return {
    get latest() {
      return latest;
    },
    started(key) {
      latest += 1;
      numbers.set(key, latest);
      return latest;
    },
    finished(key) {
      const number = numbers.get(key) ?? 0;
      numbers.delete(key);
      return number;
    },
  };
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
 * it ("Back to model" or Escape), which puts back the view the user had, or, while the page follows,
 * until the agent's next render, query or run that sends parts.
 *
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
 * highlights or scans, or that the user selects, shows in place of the change drawn over it while
 * that lasts, so the colours show on what is drawn.
 *
 * The "Follow agent" button turns following off and on; nothing else does.
 *
 * Records the feed marks `replay` (those from before the page opened) update the page but play
 * nothing: no camera move, no scan, and no part of a run that finished is fetched. While the page
 * is hidden, moves and scans are skipped, and of the renders that wait only the newest plays.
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
  followButton.title = 'Move the view to what the agent does';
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
   * The camera moves and scans of renders and finished queries, one at a time. Each starts once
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
  /**
   * The parts golf live found as they were before the run (`part_change` records with `same`), as
   * `run`, part path and blob: a record of such a part that has not loaded yet need not load.
   */
  const knownSame = new Set();
  const sameKey = (run, part, blob) => JSON.stringify([`${run}`, part, blob]);
  /** Targets of runs known from their parts, by activity id. */
  const targets = new Map();
  /**
   * What each target shows of its latest run: `run` (the activity id), `finished`, `handed`
   * (whether the page shows the run's saved model yet) and `parts`, by part path, each
   * `{ path, streamed, change, held }`: `streamed` the part the run sent (`{ model, blob }`),
   * `change` what golf live found it changed (`{ record, model, outline }`), and `held` the saved
   * part they cover (`{ instance, mode, saved }`), hidden or outlined.
   */
  const diffs = new Map();
  /** The runs that finished but whose saved model the page has not shown yet. */
  const handoffs = new Map();
  /** The targets a build or analysis is running for. */
  const running = new Set();
  /** The builds and analyses running, by activity id, whether or not their target is known. */
  const going = new Set();
  /** The renders' numbers, so a render that waited behind a newer one is skipped. */
  const renders = createRenderOrder();
  /** What to undo when the follower is disposed. */
  const cleanups = [];
  /**
   * The last query's highlight: `saved`, the colours its faces had before (`ownStyles`), and `key`,
   * its part's `partKey`.
   */
  let queried;
  /** The render's camera move and capture scan while they run. */
  let capturing;
  /**
   * The revision slider of the newest finished build's changes (`syncCompare`): `{ key, target,
   * controller, entries, models }`, `models` the names of the change transfers it draws.
   */
  let compare;
  /** The saved parts a query scans or colours for a moment, by `partKey`. */
  const scanned = new Map();
  /** Whether a `recoverAll` for the user's hides waits in the queue. */
  let recoveryQueued = false;
  /** What the user selected, as `{ model, path }`; '' is a whole model. */
  let selected = [];
  /** The target and part of each model the follower draws, by model name. */
  const owners = new Map();
  const queries = createQueryQueue({
    play: playQuery,
    // Parts load before their queries play, and no query scan plays over a capture scan.
    ready: () => Promise.all([queue, effects, capturing]),
    stale: staleQuery,
  });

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

  /** Ends the camera move and the scan that run, when the page is hidden. */
  const endMotion = () => {
    if (!viewer) return;
    endMove(viewer);
    try {
      viewer.stopScan?.();
    } catch {
      /* The viewer was disposed. */
    }
  };
  const untilHidden = (work) => whileShown(work, { end: endMotion });
  /** Plays a scan only while the page follows and shows. */
  const scan = (play) => (following() && shown() ? untilHidden(play()) : undefined);
  followButton.addEventListener('click', () => {
    attention.toggle();
    if (!following()) return;
    // What the agent's work cleared while following was off goes now.
    setDisplayed(focus.shown);
    later(fitAll);
  });

  const modelFor = (target) => {
    if (catalogFind && target && catalogVisible[target])
      return catalogFind(target, catalogVisible[target]);
    // A model of the project the page does not show now is not another one's.
    if (!catalogFind || (target && entries?.includes(target))) return undefined;
    const names = Object.keys(catalogVisible);
    return names.length === 1 ? catalogFind(names[0], catalogVisible[names[0]]) : undefined;
  };
  /**
   * An agent's camera move (`createAgentMoves`): `apply` moves the camera, smoothly, and `then` runs
   * after the move, such as a scan. Only while following and shown. While a pointer is held on the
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
   * Draws a change transfer as the change it is (`drawChange`), or, with `plain`, in its own
   * colours with all its faces, as the revision slider draws its stops.
   */
  function lookChange(change, plain) {
    if (!change?.model) return;
    try {
      if (plain) {
        for (const saved of change.own ?? []) restoreStyles(saved);
        for (const faces of change.faces ?? []) faces.style({ visible: true });
      } else change.faces = drawChange(change.model, change.record);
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
    for (const entry of state.entries) if (entry.change) lookChange(entry.change, false);
  }
  /**
   * Shows main's revision slider for the changes of the newest finished build whose changes are on:
   * Before is what the changed parts kept and lost, After what they kept and gained, and between
   * them the slider draws what was removed and added, starting halfway (`COMPARE_POSITION`). The
   * changed parts' change transfers draw both; new, removed and moved parts keep their own marks.
   * The camera stays where it is. Nothing while a render shows.
   */
  function syncCompare() {
    if (!viewer || stopped) return;
    syncUnchanged();
    let target;
    let diff;
    for (const [name, item] of diffs)
      if (item.finished && !item.off && (!diff || Number(item.run) > Number(diff.run)))
        [target, diff] = [name, item];
    const entries =
      diff && !showing
        ? [...diff.parts.values()].filter(
            (entry) => entry.change?.model && entry.change.record.change === 'changed',
          )
        : [];
    const key = entries.length
      ? JSON.stringify([target, diff.run, entries.map((e) => [e.path, e.change.record.blob])])
      : undefined;
    if (key === compare?.key) return;
    closeCompare();
    if (!key) return;
    const roles = { kept: [], added: [], removed: [] };
    for (const entry of entries)
      for (const instance of instancesOf(entry.change.model)) {
        const role = changeRole(instance.name);
        if (role) roles[role].push(instance);
      }
    const before = [...roles.kept, ...roles.removed];
    const after = [...roles.kept, ...roles.added];
    if (!before.length || !after.length) return;
    const base = (instance) => ({ model: instance.model.name, path: instance.path });
    const sum = (field) =>
      entries.reduce((total, entry) => total + (Number(entry.change.record[field]) || 0), 0);
    for (const entry of entries) lookChange(entry.change, true);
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
            method: entries.every((entry) => entry.change.record.method === 'exact')
              ? 'exact'
              : 'mesh',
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
        models: new Set(entries.map((entry) => entry.change.model.name)),
      };
    } catch (error) {
      console.warn('golf follow: cannot compare the changes', error);
      for (const entry of entries) lookChange(entry.change, false);
    } finally {
      viewer.camera.setState(view);
    }
  }
  /**
   * While a finished build's changes show, hides in the assembly tree the saved parts it did not
   * change (`same`, or no change at all), so what changed stands clear and the user can show any of
   * them again with its eye. The follower treats them as the user's hides. When the changes go off,
   * or the target's diff goes, it shows again the parts it hid that are still hidden, and no others:
   * not those the user hid. A run that changed nothing hides nothing.
   */
  function syncUnchanged() {
    if (!viewer) return;
    const tree = viewer.tree;
    for (const [target, diff] of diffs) {
      const changed = [...diff.parts.values()].filter(
        (entry) => entry.change && entry.change.record.change !== 'same',
      );
      // Once the run's saved model shows: the page copies the user's hides to a model that
      // replaces another, and would keep these as the user's.
      const want = diff.finished && diff.handed && !diff.off && !stopped && changed.length > 0;
      if (!want) {
        if (diff.unchanged) showUnchanged(diff);
        continue;
      }
      const model = modelFor(target);
      if (!model) continue;
      // Each part is looked at once per turn of the toggle, so a part the user shows again stays.
      diff.unchanged ??= { hid: new Map(), seen: new Set() };
      const { hid, seen } = diff.unchanged;
      const instances = instancesOf(model);
      const match = partMatcher(instances);
      const kept = new Set(changed.map((entry) => match(entry.path)));
      instances.forEach((instance, index) => {
        const key = `${model.name}\u0000${instance.path}`;
        const part = { model: model.name, path: instance.path };
        try {
          if (kept.has(index)) {
            // A change for it came after it was hidden: it shows again.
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
      });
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
  /** The diff of run `id` (an activity id) and its target, if the page draws one. */
  function diffOfRun(id) {
    for (const [target, diff] of diffs) if (diff.run === `${id}`) return { target, diff };
    return undefined;
  }

  // A change is drawn on models the follower owns: the parts a run streams and the change
  // transfers golf live writes. The saved part they cover is hidden with `visible: false` and
  // `pickable: 'hidden'`, so clicks on the change still select it, or outlined where golf live could
  // not compute its change. Those styles are put back only where no other code changed them since.

  const HIDE = { visible: false, pickable: 'hidden' };
  const OUTLINE = { outline: CHANGED_OUTLINE };
  /** Styles a saved part a change covers; gives what `release` takes. */
  function hold(instance, mode) {
    const style = mode === 'hide' ? HIDE : OUTLINE;
    const saved = ownStyles(instance, Object.keys(style));
    instance.style(style);
    return { instance, mode, saved };
  }
  /** Puts back what `hold` set, unless other code set it since. */
  function release(held) {
    if (held) restoreStyles(held.saved, held.mode === 'hide' ? HIDE : OUTLINE);
  }
  /** The follower's own models of `entry`. */
  const drawnOf = (entry) =>
    [entry.streamed?.model, entry.change?.model, entry.change?.outline].filter(Boolean);
  /**
   * The model of `entry` the assembly tree lists, for a part its target's saved model lacks
   * (`instance`, the saved part, is undefined): the change transfer, else the streamed part.
   */
  const listedOf = (entry, instance) =>
    instance ? undefined : (entry.change?.model ?? entry.streamed?.model);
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
  /** Whether the user hid the part of `entry`: its saved part, or the part the tree lists. */
  function hiddenByUser(entry, instance) {
    try {
      if (instance) return Boolean(userHidden(instance));
      const listed = listedOf(entry, instance);
      return Boolean(listed) && instancesOf(listed).some((i) => userHidden(i));
    } catch {
      return false;
    }
  }
  /**
   * Lists the follower's models of `entry` in the assembly tree: the one `listedOf` gives under
   * `model`, the target's saved model, and none of the others. The user's hide moves with the row
   * when another model takes its place.
   */
  function listDrawn(entry, model, instance) {
    const listed = listedOf(entry, instance);
    if (entry.listed !== listed) {
      try {
        if (entry.listed?.hidden && listed) listed.hidden = true;
      } catch {
        /* The model was removed. */
      }
      entry.listed = listed;
    }
    for (const drawn of drawnOf(entry)) {
      try {
        viewer?.tree?.setModelInfo(
          drawn.name,
          drawn === listed
            ? { label: entry.path.split('.').at(-1), parent: model?.name }
            : { label: drawn.name, listed: false },
        );
      } catch {
        /* The model was removed. */
      }
    }
    return listed;
  }
  /**
   * Hides the saved part of `entry` in `model`, the target's saved model, while a streamed part or
   * a change transfer draws it, outlines it where its change failed, and leaves it otherwise. What
   * the follower draws of a part the user hid is not drawn, and the saved part shows in its place
   * while a query or the user's selection is on it. `instance` is the saved part, when the caller
   * found it.
   */
  function cover(entry, model, instance = findPart(model, entry.path)) {
    const listed = listDrawn(entry, model, instance);
    const hidden = hiddenByUser(entry, instance);
    const open = Boolean(instance) && uncovered(instance);
    // The user turned the run's changes off: the saved part shows, and no change.
    const off = Boolean(entry.diff?.off);
    const change = off ? undefined : entry.change;
    // While a render shows, the saved parts show as the render drew them.
    const mode =
      showing || hidden || open
        ? undefined
        : entry.streamed || change?.model
          ? 'hide'
          : change?.record.change === 'failed'
            ? 'outline'
            : undefined;
    const draws = !hidden && !open;
    let layer = false;
    const setHidden = (drawn, on) => {
      if (!drawn) return;
      // The listed model's `hidden` is the user's; the layer hides it for the follower.
      const inLayer = drawn === listed && on;
      if (inLayer !== layerHidden.has(drawn.name)) {
        if (inLayer) layerHidden.add(drawn.name);
        else layerHidden.delete(drawn.name);
        layer = true;
      }
      if (drawn === listed) return;
      try {
        if (drawn.hidden !== on) drawn.hidden = on;
      } catch {
        /* The model was removed. */
      }
    };
    setHidden(entry.streamed?.model, !draws || Boolean(change?.model));
    setHidden(entry.change?.model, !draws || off);
    setHidden(entry.change?.outline, !draws || off);
    if (layer) syncLayer();
    const same = entry.held
      ? Boolean(instance) &&
        entry.held.mode === mode &&
        partKey(entry.held.instance) === partKey(instance)
      : !(instance && mode);
    if (same) return;
    release(entry.held);
    entry.held = instance && mode ? hold(instance, mode) : undefined;
  }
  /** The key of a part of a model, for the parts the follower shows uncovered. */
  const partKey = (instance) => `${instance.model?.name}\u0000${instance.path}`;
  /** Whether a query or the user's selection is on the saved part `instance`. */
  function uncovered(instance) {
    if (scanned.has(partKey(instance))) return true;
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
    scanned.set(key, (scanned.get(key) ?? 0) + 1);
    recoverAll();
    try {
      return await work();
    } finally {
      const left = (scanned.get(key) ?? 1) - 1;
      if (left > 0) scanned.set(key, left);
      else scanned.delete(key);
      recoverAll();
    }
  }
  /** Removes what `entry` drew and shows its saved part again, as others left it. */
  async function drop(entry) {
    release(entry.held);
    entry.held = undefined;
    for (const model of [entry.streamed?.model, entry.change?.model, entry.change?.outline])
      await removeOwned(model);
    entry.streamed = undefined;
    entry.change = undefined;
  }
  async function clearDiff(target) {
    const diff = diffs.get(target);
    if (!diff) return;
    if (compare?.target === target) closeCompare();
    diffs.delete(target);
    showUnchanged(diff);
    for (const entry of diff.parts.values()) await drop(entry);
  }
  async function clearAll() {
    for (const target of [...diffs.keys()]) await clearDiff(target);
  }
  /** The diff of `target` for run `run`; a new run of the target clears the last one. */
  async function diffFor(target, run) {
    const diff = diffs.get(target);
    if (diff?.run === run) return diff;
    await clearDiff(target);
    const next = {
      run,
      parts: new Map(),
      replaced: new Set(),
      same: new Set(),
      finished: false,
      handed: false,
    };
    diffs.set(target, next);
    return next;
  }
  /** The entry of the part at `path`, made if there is none. */
  function entryOf(diff, path) {
    let entry = diff.parts.get(path);
    if (!entry) {
      entry = { path, diff };
      diff.parts.set(path, entry);
    }
    return entry;
  }
  /** Forgets an entry that draws nothing. */
  function forget(diff, entry) {
    if (entry.streamed || entry.change) return;
    release(entry.held);
    diff.parts.delete(entry.path);
  }

  /** Whether run `activity` has finished, as far as the feed knows. */
  function runFinished(activity) {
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
   * until golf live finds what it changed or its run ends.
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
   * once `current()` fails.
   */
  async function loadPlaced(blob, location, current, target, path) {
    const bytes = await feed.partBlob(blob);
    if (!current()) return undefined;
    const model = await viewer.load(bytes);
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
    viewer = ensureViewer() ?? viewer;
    if (!viewer) return;
    // The run's parts take the place of the render shown, while the page follows.
    if (following()) await leaveReplay();
    const diff = await diffFor(record.target, run);
    if (diff.finished) return;
    const current = () => !stopped && diffs.get(record.target) === diff && !diff.finished;
    const location = partLocation(record.location);
    // A part as the saved model has it (an input the run reused gave it, or golf live found it as
    // it was) shows as the saved part, where the saved model has it and nothing of the run draws it:
    // nothing to load, and it does not pulse.
    const rebuilt =
      partBuilt(record) && !knownSame.has(sameKey(record.activity, record.part, record.blob));
    if (
      !rebuilt &&
      !(typeof record.replaces === 'string' && diff.parts.has(record.replaces)) &&
      !diff.parts.get(record.part)?.streamed &&
      findPart(modelFor(record.target), record.part)
    )
      return;
    // The part went into a larger assembly: this record, with the longer path, replaces the earlier.
    // The same geometry stays loaded and only moves, with the change found for it.
    let reused;
    if (typeof record.replaces === 'string' && record.replaces !== record.part) {
      // A change golf live finds later for the shorter path is of a part placed in the
      // sub-assembly only: it is not drawn.
      diff.replaced.add(record.replaces);
      const earlier = diff.parts.get(record.replaces);
      if (earlier) {
        diff.parts.delete(record.replaces);
        release(earlier.held);
        earlier.held = undefined;
        if (earlier.streamed?.blob === record.blob) {
          reused = earlier;
          if (earlier.change?.model) earlier.change.model.style(placement(location));
          // Where the sub-assembly placed it is no old place of the part.
          if (earlier.change?.outline) {
            await removeOwned(earlier.change.outline);
            earlier.change = undefined;
          }
          for (const model of drawnOf(earlier))
            owners.set(model.name, { target: record.target, path: record.part });
        } else await drop(earlier);
      }
    }
    const entry = entryOf(diff, record.part);
    if (reused) {
      entry.streamed = reused.streamed;
      entry.change = reused.change;
    }
    // A later record for the same part replaces the earlier: no history in between.
    if (entry.streamed?.blob !== record.blob) {
      const earlier = drawnOf(entry);
      entry.streamed = undefined;
      entry.change = undefined;
      for (const model of earlier) await removeOwned(model);
      const model = await loadPlaced(record.blob, location, current, record.target, record.part);
      if (!model) {
        forget(diff, entry);
        return;
      }
      for (const item of instancesOf(model)) item.style({ pickable: false });
      entry.streamed = { model, blob: record.blob };
      if (rebuilt) building(model);
    } else entry.streamed.model.style(placement(location));
    // A change found already draws in place of the streamed part: `cover` hides it.
    cover(entry, modelFor(record.target));
    // A new part may lie outside the view; the next part need not wait for the move.
    if (!findPart(modelFor(record.target), record.part)) void fitAll().catch(() => {});
  }

  /**
   * Draws what golf live found a part changed (a `part_change` record): the change transfer in
   * place of the part, the outline of where a moved part was, or the part outlined where its change
   * could not be computed. Nothing for a part as it was. It plays nothing, so a page that opens
   * after the run draws the same.
   */
  async function showChange(record, settled = false) {
    const run = `${record.activity}`;
    viewer = ensureViewer() ?? viewer;
    if (!viewer || stopped || typeof record.part !== 'string') return;
    let diff = diffs.get(record.target);
    if (diff?.run !== run) {
      // A replayed change, one of a snapshot (`settled`: its run finished) or one of a run whose
      // parts the page did not see: it draws on the saved model, unless a later run of the target
      // started.
      if (!(settled || runFinished(record.activity)) || running.has(record.target)) return;
      diff = await diffFor(record.target, run);
      diff.finished = true;
      diff.handed = true;
    }
    // A part a later record placed in a larger assembly: golf live compared it where its
    // sub-assembly placed it, not where the run put it.
    if (diff.replaced.has(record.part)) return;
    const existing = diff.parts.get(record.part);
    // A change of a part the run sent again since is out of date.
    if (record.of && existing?.streamed && existing.streamed.blob !== record.of) return;
    // The change drawn already, as a snapshot the page reads again gives it.
    if (existing?.change && sameChange(existing.change.record, record)) return;
    const entry = entryOf(diff, record.part);
    // What the part changed is known: it is built.
    built(entry.streamed?.model);
    const current = () =>
      !stopped && diffs.get(record.target) === diff && diff.parts.get(record.part) === entry;
    const earlier = entry.change;
    entry.change = undefined;
    for (const model of [earlier?.model, earlier?.outline]) await removeOwned(model);
    const kind = record.change;
    const change = { record };
    const load = (location) =>
      loadPlaced(record.blob, partLocation(location), current, record.target, record.part);
    if (['changed', 'new', 'removed'].includes(kind) && record.blob) {
      change.model = await load(record.location);
      if (!change.model) return;
      // The transfer's own colours, which the revision slider draws its stops in.
      change.own = instancesOf(change.model).map((instance) =>
        ownStyles(instance, ['color', 'opacity']),
      );
      change.faces = drawChange(change.model, record);
    } else if (kind === 'moved' && record.blob) {
      change.outline = await load(record.old_location);
      if (!change.outline) return;
      drawOldPlace(change.outline);
    }
    if (kind === 'same') {
      // The part is as it was: the saved part shows.
      await removeOwned(entry.streamed?.model);
      entry.streamed = undefined;
      diff.same.add(record.part);
    } else {
      entry.change = change;
      diff.same.delete(record.part);
    }
    if (kind === 'failed' && entry.streamed)
      for (const item of instancesOf(entry.streamed.model)) item.style(OUTLINE);
    cover(entry, modelFor(record.target));
    forget(diff, entry);
    syncCompare();
    // The run card offers the changes once they are known.
    changed();
  }

  /**
   * A finished run's saved model shows: the parts it streamed go, and the changes it found cover the
   * saved parts in their place.
   */
  async function handOff(target) {
    const diff = diffs.get(target);
    if (!diff) return;
    diff.handed = true;
    if (following()) await leaveReplay();
    const model = modelFor(target);
    for (const entry of [...diff.parts.values()]) {
      await removeOwned(entry.streamed?.model);
      entry.streamed = undefined;
      cover(entry, model);
      forget(diff, entry);
    }
    syncCompare();
  }

  /** A target's saved model changed: the changes cover the parts of the new one. */
  function recover(target) {
    const diff = diffs.get(target);
    if (!diff) return;
    const model = modelFor(target);
    const instances = instancesOf(model);
    const match = partMatcher(instances);
    for (const entry of diff.parts.values()) cover(entry, model, instances[match(entry.path)]);
  }

  /** A build or analysis finished. `replayed`: the page opened after it; only its state is kept. */
  async function finishRun(activity, replayed = false) {
    const run = `${activity.id}`;
    going.delete(run);
    for (const key of knownSame) if (JSON.parse(key)[0] === run) knownSame.delete(key);
    const target = runTarget(activity) ?? targets.get(run);
    targets.delete(run);
    if (activity.arguments?.entry) running.delete(activity.arguments.entry);
    if (target) running.delete(target);
    if (!target || replayed) {
      if (target && diffs.get(target)?.run === run) await clearDiff(target);
      return;
    }
    const diff = diffs.get(target);
    if (activity.error || activity.tool !== 'build') {
      // The saved model stays as it was: drop what the run showed.
      if (diff?.run === run) await clearDiff(target);
      return;
    }
    const current = await diffFor(target, run);
    current.finished = true;
    // Its parts are built.
    for (const entry of current.parts.values()) built(entry.streamed?.model);
    handoffs.set(target, { fingerprint: activity.result?.fingerprint, at: Date.now() });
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

  async function renderStarted(key, activity, number) {
    // A newer render waits behind this one, or the page is hidden: nothing to play.
    if (number !== renders.latest || !shown() || !following()) return;
    // A render of a model of another target tree shows once that model has loaded.
    await untilShown(activity.arguments?.artifact ?? activity.arguments?.model);
    if (number !== renders.latest || !viewer || !following()) return;
    const model = renderModel(activity);
    if (!model) return;
    // The render shows, and the capture scan plays after the move, only if the move plays: while
    // the user holds the view, both wait for the pointer to come up, and a later agent move takes
    // their place.
    const done = Promise.resolve(
      move(
        () => {
          const camera = applyReplay(key, activity);
          if (camera) viewer.camera.copy(camera);
        },
        () => scan(() => captureScan(viewer, [model])),
      ),
    );
    const settled = done.catch(() => {});
    capturing = settled;
    try {
      await done;
    } finally {
      if (capturing === settled) capturing = undefined;
    }
  }

  /** golf live resolved the render's request: the render shown takes it, as its capture did. */
  function renderFinished(key, activity) {
    if (showing?.key !== key || !activity.result?.resolved_render || activity.error) return;
    const camera = applyReplay(key, activity);
    if (camera && following()) void move(() => viewer.camera.copy(camera));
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
    const colours = queried?.saved;
    if (colours) unhighlight(colours);
    let scene;
    try {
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
    const ids = faces.filter((id) => instance.faceIds.includes(id));
    setQueried(instance, instance.faces(ids.length ? ids : instance.faceIds));
    await moveCamera(viewer, () => viewer.camera.fit(instance));
  }

  async function queryFinished(activity, replayed = false) {
    const presentation = activity.presentation ?? {};
    const faces = presentation.faces ?? [];
    if (activity.error || !viewer) return;
    if (!faces.length) {
      await partsFinished(presentation, replayed);
      return;
    }
    // A query of a model of another target tree plays once that model has loaded.
    if (!replayed && following()) await untilShown(presentation.artifact);
    const model = modelFor(presentation.artifact);
    const instance =
      (presentation.parts?.length === 1 && findPart(model, presentation.parts[0])) ||
      instancesOf(model).find((item) => faces.every((id) => item.faceIds.includes(id)));
    if (!instance) return;
    // The query takes the place of the render shown, when the page follows.
    if (!replayed && following()) await leaveReplay();
    const selection = instance.faces(faces);
    setQueried(instance, selection);
    if (replayed || !following()) return;
    await move(
      () => viewer.camera.fit(instance),
      () => scan(() => inspectScan(viewer, [instance.model], [selection])),
    );
  }

  /**
   * A query that names parts but no faces finished (`golf features`, `validate`, `contacts`):
   * while following, frames its parts, or the model when it names none, and scans them.
   */
  async function partsFinished(presentation, replayed) {
    if (replayed || !following()) return;
    await untilShown(presentation.artifact);
    const model = modelFor(presentation.artifact);
    if (!viewer || !model || !following()) return;
    const parts = (presentation.parts ?? []).map((part) => findPart(model, part)).filter(Boolean);
    await leaveReplay();
    const framed = parts.length === 1 ? parts[0] : model;
    await move(
      () => viewer.camera.fit(framed),
      () =>
        scan(() =>
          inspectScan(
            viewer,
            [model],
            parts.map((part) => part.faces(part.faceIds)),
          ),
        ),
    );
  }

  /** Colours `faces` in the query's blue; gives what `unhighlight` takes. */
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

  /**
   * Plays a query a running script recorded: while following, frames its part and scans its faces
   * (the whole part when it names none); while following is off, colours its faces briefly.
   */
  async function playQuery(record) {
    viewer = ensureViewer() ?? viewer;
    if (!viewer || stopped) return;
    const diff = diffs.get(record.target);
    const streamed =
      typeof record.part === 'string' && diff?.run === `${record.activity}`
        ? diff.parts.get(record.part)?.streamed
        : undefined;
    const saved = streamed ? undefined : modelFor(record.target);
    const found = streamed
      ? instancesOf(streamed.model)[0]
      : typeof record.part === 'string'
        ? findPart(saved, record.part)
        : undefined;
    const instance = found || undefined;
    const model = instance?.model ?? streamed?.model ?? saved;
    if (!model) return;
    const ids = instance ? record.faces.filter((id) => instance.faceIds.includes(id)) : [];
    // A saved part a change covers shows while the query plays on it.
    const onSaved = streamed ? undefined : instance;
    if (following()) {
      await leaveReplay();
      const faces = instance ? [instance.faces(ids.length ? ids : instance.faceIds)] : record.faces;
      await move(
        () => viewer.camera.fit(instance ?? model),
        () => uncoverWhile(onSaved, () => scan(() => inspectScan(viewer, [model], faces))),
      );
      return;
    }
    if (!instance) return;
    // The faces' own colours, or a highlight, come back after.
    await uncoverWhile(onSaved, async () => {
      const before = highlight(instance.faces(ids.length ? ids : instance.faceIds));
      await new Promise((resolve) => clock.setTimeout(resolve, QUERY_HIGHLIGHT_MS));
      unhighlight(before);
    });
  }

  /**
   * Draws the changes a snapshot gives (`part_changes`, of each target's latest run): a page that
   * opens or reads its state again after a run shows them as one open then does, with no motion.
   */
  function showSnapshotChanges() {
    for (const record of feed.state?.part_changes ?? [])
      if (record && typeof record.target === 'string') later(() => showChange(record, true));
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
    if (change?.type === 'generation') {
      knownSame.clear();
      queries.clear();
      later(clearAll);
      later(() => leaveReplay());
    }
    if (change?.type === 'generation' || change?.type === 'snapshot') {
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
    // Changes come after their run finished, and a page that opens later replays them: those of
    // each target's latest run draw until the next run of the target.
    if (change?.type === 'part_change' && data && typeof data.target === 'string') {
      if (data.change === 'same' && typeof data.of === 'string' && !replayed)
        knownSame.add(sameKey(data.activity, data.part, data.of));
      later(() => showChange(data));
    }
    // The commands and their targets say which models to show; parts and queries do not.
    if (!['part_shown', 'part_change', 'query', 'blob_registered', 'status'].includes(change?.type))
      syncFocus();
    const activity = data?.activity;
    if (change?.type === 'activity_started' && activity) {
      if (RUN_TOOLS.includes(activity.tool) && !runFinished(activity.id)) {
        const run = `${activity.id}`;
        going.add(run);
        const target = runTarget(activity);
        if (target) {
          running.add(target);
          later(() => diffFor(target, run));
        }
      }
      if (activity.tool === 'render' && !replayed) {
        const key = `${activity.id}`;
        const number = renders.started(key);
        play(() => renderStarted(key, activity, number));
      }
    }
    if (change?.type === 'activity_finished' && activity) {
      if (RUN_TOOLS.includes(activity.tool)) later(() => finishRun(activity, replayed));
      // A render that finished leaves the renders that wait.
      if (activity.tool === 'render') {
        const key = `${activity.id}`;
        renders.finished(key);
        play(async () => renderFinished(key, activity));
      }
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
      entries = [...Object.keys(catalog?.models ?? {}), ...Object.keys(catalog?.reports ?? {})];
      syncFocus();
      for (const item of waiting.filter((other) => visible[other.target] !== undefined))
        item.resolve();
      for (const [target, handoff] of handoffs) {
        const fingerprint = visible[target];
        // Wait for the saved model of the run; without its fingerprint, for any new model.
        if (handoff.fingerprint ? fingerprint !== handoff.fingerprint : !handoff.replaced) {
          if (Date.now() - handoff.at < 10000) continue;
        }
        handoffs.delete(target);
        later(() => handOff(target));
      }
      // The changes stay on the parts of each target's saved model, whichever is shown.
      for (const target of diffs.keys()) later(async () => recover(target));
      // A render shows only its own model, also when others load while it shows.
      if (showing) for (const model of viewer?.models ?? []) putAway(model);
      if (!same) changed();
    },
    /** The user hid or showed parts: what the follower draws of them follows. */
    userHiddenChanged() {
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
      const entries = [...(diffs.get(target)?.parts.values() ?? [])];
      if (!entries.length) return out;
      const match = partMatcher(instances);
      for (const entry of entries) {
        const mark = entry.change
          ? CHANGE_MARKS[entry.change.record.change]
          : entry.streamed
            ? 'streamed'
            : undefined;
        const index = mark ? match(entry.path) : -1;
        if (index >= 0) out.set(instances[index], mark);
      }
      return out;
    },
    /**
     * The parts a build of `target` sent or added that its saved model `instances` lack, as
     * `{ path, mark, instances }`: `instances` are those of the model the follower lists for the
     * part in the assembly tree, under the saved model.
     */
    newParts(target, instances) {
      const out = [];
      const entries = [...(diffs.get(target)?.parts.values() ?? [])];
      if (!entries.length) return out;
      const match = partMatcher(instances);
      for (const entry of entries) {
        const model = listedOf(entry);
        if (!model || match(entry.path) >= 0) continue;
        out.push({
          path: entry.path,
          mark: entry.change ? (CHANGE_MARKS[entry.change.record.change] ?? 'added') : 'added',
          instances: instancesOf(model),
        });
      }
      return out;
    },
    /**
     * What build `id` (an activity id) changed, while the page draws its changes: `{ target, parts,
     * on }`, `parts` the number of parts it changed, added, removed or moved (0 when golf live found
     * every part as it was), `on` whether they show. `undefined` for a run with no changes found.
     */
    runChanges(id) {
      const found = diffOfRun(id);
      if (!found?.diff.finished) return undefined;
      const entries = [...found.diff.parts.values()].filter((entry) => entry.change);
      if (!entries.length && !found.diff.same.size) return undefined;
      const parts = entries.filter((entry) => entry.change.record.change !== 'same').length;
      return { target: found.target, parts, on: !found.diff.off };
    },
    /**
     * Shows (`on`) or hides the changes of build `id` and the revision slider of them. Hidden, the
     * saved parts show as they are. A new run of the target draws its own changes again.
     */
    setRunChanges(id, on) {
      return later(async () => {
        const found = diffOfRun(id);
        if (!found || found.diff.off === !on) return;
        found.diff.off = !on;
        recover(found.target);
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
          instancesOf(model).find((item) => faces.every((id) => item.faceIds.includes(id))));
      if (instance) await showFaces(instance, faces);
      else await moveCamera(viewer, () => viewer.camera.fit(model));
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
      })().catch((error) => console.warn('golf follow:', error));
      overlay.remove();
    },
  };
}
