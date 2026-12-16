// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Which saved models the agent is editing and which are out of date, from golf-live's
// `model_state` records: golf-live watches the files each saved model's build read. A record with
// `parts` names the drawn parts (`/0`, `/1` and on) that are not current, so only those take the
// looks; one without it marks the whole model. A part that is out of date is drawn see-through,
// faint and grey, edges too, and under everything else (`depthMode: 'underlay'`), so the parts a build sends draw
// over it whole; its row in the assembly tree, its model's row ("2 parts out of date") and the
// model's latest build in the history are marked. A part whose files the agent edits pulses
// (`pulse`, as the parts of a running build do in `follow.js`), and the view says "Agent Editing
// Geometry" at its top centre. The marks go when the model is rebuilt. The looks are styles on the
// saved model or its parts, put back only where no other code changed them since.

import { ownStyles, restoreOwnStyles } from './cinema.js';

/**
 * The opacity of a saved model that is out of date, its faces and its edges: a faint picture of
 * it, under the parts that are current.
 */
export const OUT_OF_DATE_OPACITY = 0.18;
/** How much of its colour a part that is out of date keeps; the rest is grey. */
export const OUT_OF_DATE_SATURATION = 0.15;
/** The colour Cinema JS draws a part with when it has none of its own. */
const PART_COLOR = '#a3b9c8';

/** `color` (`#rrggbb`) with `OUT_OF_DATE_SATURATION` of its saturation: its grey. */
export function greyed(color) {
  const match = /^#([0-9a-f]{6})$/i.exec(color ?? '');
  const value = Number.parseInt(match ? match[1] : PART_COLOR.slice(1), 16);
  const channels = [value >> 16, (value >> 8) & 255, value & 255];
  const grey = 0.3 * channels[0] + 0.59 * channels[1] + 0.11 * channels[2];
  return `#${channels
    .map((c) => Math.round(grey + (c - grey) * OUT_OF_DATE_SATURATION))
    .map((c) => c.toString(16).padStart(2, '0'))
    .join('')}`;
}
/** How a saved model that is out of date is drawn: under the rest, so the rest is never behind it. */
export const OUT_OF_DATE_DEPTH = 'underlay';
/**
 * The two opacities a model being edited, and a part a running build sent, pulse between: see-through
 * and solid.
 */
export const PULSE_OPACITIES = [0.25, 1];
/** How long each half of the pulse takes, in ms. */
export const PULSE_MS = 700;
/** The opacity of a pulsing model under reduced motion, where it does not pulse. */
export const STILL_PULSE_OPACITY = 0.5;

/** Whether the user asked for reduced motion. */
export const reducedMotion = () =>
  Boolean(globalThis.matchMedia?.('(prefers-reduced-motion: reduce)').matches);

/**
 * The pulses going on each clock. One timer steps them all together: each task that restyles a
 * model also lists the assembly tree again, so a page that pulses many parts must restyle them in
 * one task, not one task each.
 */
const pulsing = new WeakMap();

/**
 * Pulses an opacity between the two `PULSE_OPACITIES`, each half over `PULSE_MS`: `apply(opacity,
 * duration)` sets it. All the pulses on one clock step together; one that starts takes the step the
 * others are at. Under reduced motion (`still()`) it sets `STILL_PULSE_OPACITY` once, with no
 * duration. Gives a function that stops the pulse; the opacity stays as it was set last.
 */
export function pulse(apply, { clock = globalThis, still = reducedMotion } = {}) {
  if (still()) {
    apply(STILL_PULSE_OPACITY);
    return () => {};
  }
  let shared = pulsing.get(clock);
  if (!shared) {
    const started = { pulses: new Set(), step: 0, timer: undefined };
    const tick = () => {
      if (pulsing.get(clock) !== started) return;
      started.step += 1;
      for (const each of [...started.pulses]) each(PULSE_OPACITIES[started.step % 2], PULSE_MS);
      started.timer = clock.setTimeout(tick, PULSE_MS);
    };
    started.timer = clock.setTimeout(tick, PULSE_MS);
    pulsing.set(clock, started);
    shared = started;
  }
  // A function of its own, so the same `apply` may pulse twice.
  const each = (opacity, duration) => {
    try {
      apply(opacity, duration);
    } catch (error) {
      console.warn('golf pulse:', error);
    }
  };
  shared.pulses.add(each);
  each(PULSE_OPACITIES[shared.step % 2], PULSE_MS);
  return () => {
    if (!shared.pulses.delete(each) || shared.pulses.size) return;
    clock.clearTimeout(shared.timer);
    if (pulsing.get(clock) === shared) pulsing.delete(clock);
  };
}
/** What the view says while the agent edits a model's files. */
export const EDITING_LABEL = 'Agent Editing Geometry';
/** The colour of that label and of the editing marks. */
export const EDITING_COLOUR = '#e8a317';
/** What a model's mark says for each state that is not current. */
export const STATE_TEXT = {
  editing: 'Editing',
  out_of_date: 'Out of date',
  maybe_out_of_date: 'May be out of date',
};

/** How a model's row says how many of its parts are in each state. */
export const PARTS_TEXT = {
  editing: 'being edited',
  out_of_date: 'out of date',
  maybe_out_of_date: 'may be out of date',
};
/** The most parts a record's `parts` may name; a record past it marks the whole model. */
export const MAX_PART_NODES = 100_000;

/** Whether `data` is a `model_state` record's data. */
export const isModelState = (data) =>
  typeof data?.model === 'string' && typeof data.state === 'string';

/** The latest record of each model that is not current, by model name, from a feed's state. */
export function modelStates(state) {
  const found = new Map();
  for (const record of state?.model_states ?? [])
    if (isModelState(record) && record.state !== 'current') found.set(record.model, record);
  return found;
}

/**
 * The mark of a saved model drawn with `fingerprint`: `editing`, `out_of_date`,
 * `maybe_out_of_date` or `null`. A record for another fingerprint marks nothing: the model shown
 * was saved after it.
 */
export function markFor(record, fingerprint) {
  if (!record || !(record.state in STATE_TEXT)) return null;
  if (record.fingerprint != null && fingerprint != null && record.fingerprint !== fingerprint)
    return null;
  return record.state;
}

/**
 * The parts `record` marks, as a map from node path (`/0`, `/1` and on) to `{ state, reason }`, or
 * `null` where the record marks the whole model: it has no `parts`, or they are not valid.
 */
export function partStates(record) {
  if (!Array.isArray(record?.parts)) return null;
  const found = new Map();
  for (const group of record.parts) {
    if (!(group?.state in STATE_TEXT) || !Array.isArray(group.nodes)) return null;
    const reason = typeof group.reason === 'string' ? group.reason : undefined;
    for (const run of group.nodes) {
      const [first, count] = Array.isArray(run) ? run : [];
      if (!Number.isInteger(first) || !Number.isInteger(count) || first < 0 || count < 0)
        return null;
      if (found.size + count > MAX_PART_NODES) return null;
      for (let node = first; node < first + count; node++)
        found.set(`/${node}`, { state: group.state, reason });
    }
  }
  return found;
}

/**
 * The marks of a model's row whose record names its parts: for each state, how many parts are in
 * it ("2 parts out of date"), the most urgent first.
 */
export function partCountMarks(parts) {
  const counts = new Map();
  for (const { state } of parts.values()) counts.set(state, (counts.get(state) ?? 0) + 1);
  return ['editing', 'out_of_date', 'maybe_out_of_date']
    .filter((state) => counts.has(state))
    .map((state) => {
      const n = counts.get(state);
      return { kind: state, text: `${n} part${n === 1 ? '' : 's'} ${PARTS_TEXT[state]}` };
    });
}

/**
 * The mark of `record`'s state, as the assembly tree and the history draw marks: `{ kind, text,
 * title }`, `kind` the state, and `title` why, then the files that make it so.
 */
export function stateMark(record) {
  const files = Array.isArray(record.files)
    ? record.files.filter((f) => typeof f === 'string')
    : [];
  const why = typeof record.reason === 'string' ? record.reason : '';
  const title = [why, ...files.filter((file) => !why.includes(file))].filter(Boolean).join('\n');
  return { kind: record.state, text: STATE_TEXT[record.state], ...(title ? { title } : {}) };
}

/**
 * The latest build or analysis that saved each model, by model name, from a feed's `activities`:
 * the id of the newest finished run without an error whose saved model (or entry) it is.
 */
export function latestRuns(activities) {
  const latest = new Map();
  for (const activity of activities ?? []) {
    if (!['build', 'analyse'].includes(activity?.tool)) continue;
    if (activity.finished == null || activity.error === true) continue;
    const named = activity.result?.artifact ?? activity.arguments?.entry;
    if (typeof named !== 'string' || !named) continue;
    const before = latest.get(named);
    if (
      !before ||
      activity.started > before.started ||
      (activity.started === before.started && activity.id > before.id)
    )
      latest.set(named, activity);
  }
  return new Map([...latest].map(([name, activity]) => [name, activity.id]));
}

/**
 * Styles saved models for their marks. `update(marks)` takes each target's `{ model, mark, parts }`
 * (the drawn `Model`, `markFor`'s mark and `partStates`' parts, `null` for the whole model); a
 * target missing from `marks` loses its marks. `own` and `restore` read and put back styles
 * (`ownStyles`, `restoreOwnStyles`); `still` says whether models must not pulse (reduced motion).
 */
export function createModelMarks({
  own = ownStyles,
  restore = restoreOwnStyles,
  clock = globalThis,
  still = reducedMotion,
} = {}) {
  /**
   * By target: `{ model, mark, key, looks, stop }`; `key` says which parts are in which state, and
   * each look is `{ styled, saved, set }`, `set` the styles set last on the model or part `styled`.
   */
  const applied = new Map();
  const partsKey = (parts) =>
    parts ? JSON.stringify([...parts].map(([path, { state }]) => [path, state])) : null;
  const style = (look, options) => {
    look.set = { ...look.set, ...options };
    delete look.set.duration;
    try {
      look.styled.style(options);
    } catch {
      /* The model was removed. */
    }
  };
  const remove = (target) => {
    const entry = applied.get(target);
    if (!entry) return;
    applied.delete(target);
    entry.stop?.();
    for (const look of entry.looks) {
      try {
        restore(look.saved, look.set);
      } catch {
        /* The model was removed. */
      }
    }
  };
  /** The model itself, or its parts, in each state. */
  const styledByState = (model, mark, parts) => {
    if (!parts) return new Map([[mark, [model]]]);
    const out = new Map();
    for (const [path, { state }] of parts) {
      let node;
      try {
        node = model.node(path);
      } catch {
        /* The model draws no such part. */
      }
      if (!node) continue;
      out.set(state, [...(out.get(state) ?? []), node]);
    }
    return out;
  };
  const add = (target, model, mark, parts) => {
    const entry = { model, mark, key: partsKey(parts), looks: [], stop: undefined };
    applied.set(target, entry);
    const byState = styledByState(model, mark, parts);
    for (const styled of byState.get('out_of_date') ?? []) {
      const look = {
        styled,
        saved: own(styled, ['opacity', 'depthMode', 'color']),
        set: undefined,
      };
      entry.looks.push(look);
      let color;
      try {
        color = styled.style()?.color;
      } catch {
        /* The model was removed. */
      }
      style(look, {
        opacity: OUT_OF_DATE_OPACITY,
        depthMode: OUT_OF_DATE_DEPTH,
        color: greyed(color),
      });
    }
    const editing = (byState.get('editing') ?? []).map((styled) => ({
      styled,
      saved: own(styled, ['opacity']),
      set: undefined,
    }));
    if (!editing.length) return;
    entry.looks.push(...editing);
    entry.stop = pulse(
      (opacity, duration) => {
        for (const look of editing) style(look, duration ? { opacity, duration } : { opacity });
      },
      { clock, still },
    );
  };
  return {
    update(marks) {
      for (const [target, entry] of [...applied]) {
        const next = marks.get(target);
        if (
          !next?.mark ||
          next.model !== entry.model ||
          next.mark !== entry.mark ||
          partsKey(next.parts) !== entry.key
        )
          remove(target);
      }
      for (const [target, { model, mark, parts }] of marks)
        if (mark && model && !applied.has(target)) add(target, model, mark, parts ?? null);
    },
    /** The marks applied, by target. */
    get marks() {
      return new Map([...applied].map(([target, entry]) => [target, entry.mark]));
    },
    clear() {
      for (const target of [...applied.keys()]) remove(target);
    },
  };
}

// The tree's and the history's marks of these states.
const STYLE = `
:is(.golf-viewer-ui .golf-assembly-mark, .golf-history-mark)[data-mark='editing'] { color: #3d2800; background: ${EDITING_COLOUR}; }
:is(.golf-viewer-ui .golf-assembly-mark, .golf-history-mark)[data-mark='out_of_date'] { color: #fff; background: #8a2d1e; }
`;

function addStyle() {
  if (typeof document === 'undefined' || document.querySelector('#golf-model-states-style')) return;
  const style = document.createElement('style');
  style.id = 'golf-model-states-style';
  style.textContent = STYLE;
  document.head.append(style);
}

/**
 * Shows which saved models in `feed` the agent is editing and which are out of date. Call
 * `attach(viewer)` once the viewer exists, `presented(catalog, visible, findModel)` after each
 * project refresh (as `openProjectViewer` gives it), and `dispose()` to remove the marks.
 * `treeMarks({ target, path })` gives the marks of saved model `target`'s row in the assembly tree,
 * or with `path` (`/0`, `/1` and on) those of its part's row, as `viewer.tree.setMarks` takes them,
 * and `historyMarks(row)` those of a history row; `onChange` is called when what they give may
 * have changed. `own` and `restore` are as `createModelMarks` takes them. `pause(target)` takes the look
 * off saved model `target` (`null` for none) while the view shows a render of it as its capture
 * drew it; its marks stay.
 */
export function createModelStates({
  feed,
  onChange = () => {},
  clock = globalThis.__liveClock ?? globalThis,
  own,
  restore,
}) {
  addStyle();
  const marks = createModelMarks({ clock, own, restore });
  let viewer;
  let visible = {};
  let findModel;
  let status = null;
  let stopped = false;
  /** The records of the models marked, by model name. */
  let shown = new Map();
  /** The latest run that saved each model, by model name, or `undefined` until it is read. */
  let latest;
  /** The model whose look is off while a render of it shows. */
  let paused = null;

  function draw() {
    if (stopped) return;
    const states = modelStates(feed.state);
    const next = new Map();
    const nextShown = new Map();
    for (const [target, fingerprint] of Object.entries(visible)) {
      const record = states.get(target);
      const mark = markFor(record, fingerprint);
      if (!mark) continue;
      if (target !== paused)
        next.set(target, {
          model: findModel?.(target, fingerprint),
          mark,
          parts: partStates(record),
        });
      nextShown.set(target, record);
    }
    marks.update(next);
    shown = nextShown;
    latest = undefined;
    const editing = [...states.values()].some((record) => record.state === 'editing');
    const label = editing ? EDITING_LABEL : null;
    if (viewer && label !== status) {
      status = label;
      try {
        viewer.showStatus?.(label, { color: EDITING_COLOUR });
      } catch {
        /* The viewer was disposed. */
      }
    }
    onChange();
  }

  const unsubscribe = feed.subscribe?.((_source, change) => {
    const type = change?.type;
    if (type === 'model_state' || type === 'snapshot' || type === 'generation') draw();
    else if (type === 'activity_finished') latest = undefined;
  });
  return {
    attach(next) {
      viewer = next;
      status = undefined;
      draw();
    },
    presented(_catalog, nextVisible, nextFind) {
      const same = JSON.stringify(nextVisible ?? {}) === JSON.stringify(visible);
      visible = nextVisible ?? {};
      findModel = nextFind;
      // The page reads its models every second: the same models need nothing drawn again.
      if (!same) draw();
    },
    pause(target) {
      const next = target ?? null;
      if (next === paused) return;
      paused = next;
      draw();
    },
    /**
     * The marks of a tree row, when its model is shown and not current: a part's row its part's
     * state, where the record names its parts; a model's row its state, or how many of its parts are
     * in each state.
     */
    treeMarks(item) {
      const record = item?.target ? shown.get(item.target) : undefined;
      if (!record) return [];
      const parts = partStates(record);
      if (item.path !== undefined) {
        // A record of the whole model marks its row only.
        const part = parts?.get(item.path);
        return part ? [stateMark(part)] : [];
      }
      return parts?.size ? partCountMarks(parts) : [stateMark(record)];
    },
    /** The mark of a history row: the state of the model it saved, on its latest run only. */
    historyMarks(row) {
      if (row?.kind !== 'run' || row.running || row.failed || !row.target) return [];
      const record = modelStates(feed.state).get(row.target);
      if (!record) return [];
      latest ??= latestRuns(feed.state?.activities);
      return latest.get(row.target) === row.id ? [stateMark(record)] : [];
    },
    dispose() {
      if (stopped) return;
      stopped = true;
      unsubscribe?.();
      marks.clear();
      try {
        if (status) viewer?.showStatus?.(null);
      } catch {
        /* The viewer was disposed. */
      }
    },
  };
}
