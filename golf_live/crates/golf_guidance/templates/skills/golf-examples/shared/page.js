// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// What the review and CAD spin pages share: the page frame, the viewer and its visuals,
// measurements, the database channel and the agent's wake-ups, the threads' records, downloads
// and the record. Each workflow's script builds its own side panels on top of this.

import {
  artifactChannel,
  cinemaReview,
  createViewer,
  localChannel,
  reviewHandles,
  formatMeasurementValue,
  measurementLabel,
  selectMeasurement,
} from './cinema.js';

const WAKE_KEY = 'agent-wake';
/** The least opacity at which a diff region's faces can be picked. */
const PICKABLE = 0.25;
const SELECTED = '#287da8';
const DIFF_COLOURS = {
  common: { r: 0.62, g: 0.68, b: 0.75 },
  added: { r: 0.18, g: 0.72, b: 0.26 },
  removed: { r: 0.86, g: 0.16, b: 0.14 },
};

/** The assembly tree's icons, drawn in the text colour. */
const TREE_ICONS = {
  assembly:
    '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M2 5l6-3 6 3-6 3zM2 8.2l6 3 6-3M2 11.4l6 3 6-3"/></svg>',
  part: '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M8 1.5l5.5 3v7L8 14.5l-5.5-3v-7zM2.5 4.5L8 7.5l5.5-3M8 7.5v7"/></svg>',
  shown:
    '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M1 8s2.6-4.5 7-4.5S15 8 15 8s-2.6 4.5-7 4.5S1 8 1 8z"/><circle cx="8" cy="8" r="2"/></svg>',
  hidden:
    '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M1 8s2.6-4.5 7-4.5S15 8 15 8s-2.6 4.5-7 4.5S1 8 1 8zM2 14L14 2"/></svg>',
  isolate:
    '<svg viewBox="0 0 16 16" aria-hidden="true"><circle cx="8" cy="8" r="5.5"/><circle cx="8" cy="8" r="1.6"/></svg>',
};
const DIFF_ROLES = [
  ['removed', 'Removed'],
  ['added', 'Added'],
  ['common', 'Both'],
];

/**
 * The assembly tree's rows for `instances` (each with `name`, `groups`, the outermost first, and
 * `body`): a row for each revision in `parts` (`before`, `after`) named by `label`, a row for the
 * diff's `regions` by role, then the other instances. Inside a row, the instances nest by their
 * groupRefs within their model in the order first shown, and copies of one body in one occurrence are one row with a
 * `count`. Each row has `name`, `kind` (`assembly` or `part`), `instances` (all under it) and,
 * for an assembly, `children`. With `together`, both revisions and every region of the diff are
 * one part row of that name instead, as drawings of one part.
 */
export function treeItems(instances, { parts = {}, regions = {}, label = (name) => name, together } = {}) {
  const used = new Set();
  if (together) {
    const names = new Set([parts.before, parts.after, ...Object.values(regions).flat()].filter(Boolean));
    const members = instances.filter((i) => names.has(i.name) || names.has(i.groups?.[0]));
    members.forEach((i) => used.add(i));
    const rest = treeItems(
      instances.filter((i) => !used.has(i)),
      { label },
    );
    return members.length ? [{ name: together, kind: 'part', count: 1, instances: members }, ...rest] : rest;
  }
  const leaf = (copies) => ({
    name: copies.length > 1 ? copies[0].name.replace(/_\d+$/, '') : copies[0].name,
    kind: 'part',
    count: copies.length,
    instances: copies,
  });
  const nest = (list, depth) => {
    const items = [];
    const byGroup = new Map();
    const byBody = new Map();
    for (const instance of list) {
      const group = instance.groups?.[depth];
      if (group !== undefined) {
        const ref = JSON.stringify([instance.model?.name ?? '', instance.groupRefs?.[depth] ?? group]);
        if (!byGroup.has(ref)) {
          byGroup.set(ref, []);
          items.push({ group, ref });
        }
        byGroup.get(ref).push(instance);
      } else if (instance.body !== undefined && byBody.has(JSON.stringify([instance.model?.name ?? '', instance.body]))) {
        byBody.get(JSON.stringify([instance.model?.name ?? '', instance.body])).push(instance);
      } else {
        const copies = [instance];
        if (instance.body !== undefined) byBody.set(JSON.stringify([instance.model?.name ?? '', instance.body]), copies);
        items.push({ copies });
      }
    }
    return items.map((item) =>
      item.group !== undefined
        ? assembly(item.group, nest(byGroup.get(item.ref), depth + 1), item.ref)
        : leaf(item.copies),
    );
  };
  const assembly = (name, children, ref) => ({
    name,
    ref,
    kind: 'assembly',
    instances: children.flatMap((c) => c.instances),
    children,
  });
  const rows = [];
  for (const name of [...new Set([parts.before, parts.after])].filter(Boolean)) {
    const members = instances.filter((i) => !used.has(i) && (i.name === name || i.groups?.[0] === name));
    members.forEach((i) => used.add(i));
    if (members.length === 1 && members[0].name === name) rows.push({ ...leaf(members), name: label(name) });
    else if (members.length) rows.push(assembly(label(name), nest(members, 1)));
  }
  const roles = DIFF_ROLES.map(([role, title]) => {
    const names = new Set(regions[role] ?? []);
    const members = instances.filter((i) => names.has(i.name));
    members.forEach((i) => used.add(i));
    return members.length
      ? assembly(
          title,
          members.map((i, n) => ({ ...leaf([i]), name: `${title} ${n + 1}` })),
        )
      : null;
  }).filter(Boolean);
  if (roles.length) rows.push(assembly('Diff', roles));
  rows.push(...nest(instances.filter((i) => !used.has(i)), 0));
  return rows;
}

/** A kernel field's name for people: `minimumDistance` is "Minimum Distance". */
export const fieldLabel = measurementLabel;

/** A measured value with at least three significant figures and at least two decimals. */
export const formatValue = formatMeasurementValue;

/** Enter runs `action` and Shift+Enter starts a new line, as in the message boxes. */
export const submitOnEnter = (box, action) =>
  box.addEventListener('keydown', (event) => {
    if (event.key === 'Enter' && !event.shiftKey && !event.isComposing && event.keyCode !== 229) {
      event.preventDefault();
      action();
    }
  });

/**
 * The browser storage key for `key` on the page whose data is `data`. Pages on one origin (one
 * ChatGPT Site holds every page of a project) share `localStorage`, so each key has the page's id
 * and its folder: a corrected page of the same run keeps the run's id in a folder of its own.
 */
export const storageKeyFor = (data, key) =>
  `golf:${data.id}:${location.pathname.replace(/index\.html$/, '')}:${key}`;

export function checkedProposal(proposal) {
  const checks = proposal?.checks;
  return Boolean(
    proposal?.run && checks?.pass === true && checks.geometry === true &&
    checks.interfaces === true && checks.read === true && checks.touchedFaces?.length &&
    typeof checks.evidence === 'string' && checks.evidence.trim(),
  );
}

/**
 * The page frame both workflows use, with the model loaded. `sections` is the markup of the
 * workflow's own side panels; each workflow lists its threads itself. With `tree`, the assembly
 * tree sits at the stage's top left.
 */
export async function openPage(
  root,
  data,
  { workflow, sections, layout = 'side', keepDiff = false, tree = false },
) {
  // A page of one model, or of parts with no revisions, names none.
  data.parts ??= {};
  let disposed = false;
  const stageOnly = layout === 'stage';
  root.innerHTML = stageOnly
    ? `<header><h1></h1><p class="eyebrow"></p></header>
    <div id="status" role="status"></div>
    <div id="workspace" class="stage-only" style="visibility:hidden"><div id="stage"></div></div>
    <pre id="record" hidden></pre>`
    : `<header><h1></h1><p class="eyebrow"></p></header>
    <div id="status" role="status"></div>
    <div id="workspace" style="visibility:hidden"><div id="stage"></div><aside>
    ${sections}
    </aside></div><nav><button id="record-toggle">Record</button><button id="download-record">Download record</button><span id="downloads"></span></nav>
    <pre id="record" hidden></pre>`;
  const el = (id) => root.querySelector(`#${id}`);
  root.dataset.layout = layout;
  root.dataset.workflow = workflow;
  root.querySelector('h1').textContent = data.title;
  root.querySelector('header .eyebrow').textContent =
    workflow === 'spin' ? 'CAD spin' : 'Design review';
  document.title = data.title;
  const status = (value = '', error = false) => {
    if (disposed) return;
    el('status').textContent = value;
    el('status').className = error ? 'error' : 'muted';
  };
  /** A button whose action's error goes to `report`: the page status, or a card's own line. */
  const button = (parent, label, action, report = status) => {
    const b = document.createElement('button');
    b.textContent = label;
    b.addEventListener('click', async () => {
      const was = b.disabled;
      b.disabled = true;
      try {
        await action();
      } catch (error) {
        report(error.message ?? String(error), true);
      } finally {
        b.disabled = was;
      }
    });
    parent.append(b);
    return b;
  };
  const text = (parent, value, tag = 'p') => {
    const node = document.createElement(tag);
    node.textContent = value;
    parent.append(node);
    return node;
  };
  const hint = (parent, value) => {
    text(parent, value).className = 'hint';
  };

  const storageKey = storageKeyFor(data, `${workflow}:${data.fingerprint}`);
  let kept;
  try {
    kept = JSON.parse(localStorage.getItem(storageKey) ?? '{}');
  } catch {
    kept = {};
  }
  const record = Array.isArray(kept) ? kept : Array.isArray(kept?.events) ? kept.events : [];
  const unsent = Array.isArray(kept?.waiting) ? kept.waiting : [];
  const saveRecord = () => {
    if (!disposed) el('record').textContent = JSON.stringify(
      { review: data.id, fingerprint: data.fingerprint, workflow, events: record, waiting: unsent }, null, 2,
    );
    try {
      localStorage.setItem(storageKey, JSON.stringify({ events: record, waiting: unsent }));
      return true;
    } catch {
      status('Record is kept for this visit only; download it before leaving.', true);
      return false;
    }
  };
  const log = (type, value) => {
    record.push({ at: new Date().toISOString(), type, ...value });
    saveRecord();
  };

  const handles = await reviewHandles();
  const onArtifact = Boolean(globalThis.claude);
  // Every answer, message and request is kept in the artifact's database, and the reviewing agent
  // answers by writing thread entries with `by: "claude"`. One comment thread for the whole page
  // wakes the agent: each wake-up names what changed, and asks the host's automatic replier, where
  // there is one, for a single full stop.
  const wakeText = (key, threadText) => {
    const entry = /^Thread: (\S+) #(\d+)$/.exec(threadText.split('\n')[0]);
    const where = entry
      ? `threads/${entry[1]}/entries/${entry[2].padStart(3, '0')}`
      : key.startsWith('answer-')
        ? `answers/${key.slice('answer-'.length)}`
        : key.startsWith('proposal-')
          ? `requests/${key.slice('proposal-'.length)}`
          : key === 'answers-ready'
            ? threadText
            : `an update (${key})`;
    return `Reply with "." only. Changed: ${where}`;
  };
  // An artifact published without the `comments` capability is a snapshot: answers and messages are
  // kept in its database, and each message is copied for the reader to paste into the chat.
  const waking = onArtifact && Boolean(handles.comments);
  const base = !onArtifact
    ? localChannel({ key: storageKey })
    : waking
      ? artifactChannel(handles)
      : { ...artifactChannel(handles), delivery: 'copy', notify: localChannel({ key: storageKey }).notify };
  let notices = Promise.resolve();
  // A send to Claude goes through only from the reader's own recent click or key press. One that
  // came too late, after a call to Claude for instance, waits on a button in the header that sends
  // every such notice again; the caller's status points to it.
  const sendNotice = (notice) => base.notify(notice.thread, root.querySelector('header h1'), notice.text);
  const offerSend = () => {
    if (disposed || !unsent.length || root.querySelector('#send-again')) return;
    const again = document.createElement('button');
    again.id = 'send-again';
    again.type = 'button';
    again.textContent = 'Send to Claude';
    again.addEventListener('click', async () => {
      again.disabled = true;
      let failed;
      for (const notice of [...unsent]) {
        const result = await sendNotice(notice).catch((error) => ({ status: error.message ?? String(error), sent: false }));
        if (result.sent) {
          unsent.splice(unsent.indexOf(notice), 1);
          root.dispatchEvent(new CustomEvent('golf-notice-sent', { detail: notice }));
        } else failed ??= result;
      }
      const saved = saveRecord();
      if (unsent.length) again.disabled = false;
      else again.remove();
      status((failed ? failed.status : 'Sent to Claude.') + (saved ? '' : ' Waiting notices are kept for this visit only.'), Boolean(failed) || !saved);
    });
    root.querySelector('header').append(again);
  };
  const channel = waking
    ? {
        ...base,
        notify: (key, _anchor, threadText) => {
          const notice = { key, thread: WAKE_KEY, text: wakeText(key, threadText), message: threadText };
          const sent = notices.then(() => sendNotice(notice))
            .catch((error) => ({ sent: false, status: error.message ?? String(error), code: error.code }))
            .then((result) => {
              if (result.sent) return result;
              unsent.push(notice);
              const saved = saveRecord();
              offerSend();
              return { ...result, status: saved
                ? `${result.status} Press Send to Claude at the top of the page to retry.`
                : 'Not sent. This notice is kept for this visit only; press Send to Claude before leaving.' };
            });
          notices = sent.catch(() => {});
          return sent;
        },
      }
    : base;
  if (waking) offerSend();
  /** The channel for a thread whose messages do not wake the agent. */
  const quiet = { ...channel, notify: async () => ({ status: '', sent: false }) };

  // An artifact's sandbox ignores `<a download>`; its `downloads` capability asks the viewer instead.
  let downloads = null;
  if (onArtifact) {
    try {
      downloads = await globalThis.claude.use('downloads');
    } catch {
      /* downloads remain unavailable on this host */
    }
  }
  const offer = async (filename, blob) => {
    if (downloads) {
      await downloads.save({ filename, data: blob });
      status(`Saved ${filename}.`);
      return;
    }
    if (onArtifact)
      throw new Error('Enable the downloads capability to save files from this artifact.');
    const a = document.createElement('a');
    a.href = URL.createObjectURL(blob);
    a.download = filename;
    a.click();
    setTimeout(() => URL.revokeObjectURL(a.href), 1000);
  };
  const recordText = () =>
    JSON.stringify({ review: data.id, fingerprint: data.fingerprint, workflow, events: record, waiting: unsent }, null, 2);
  const downloadRecord = () =>
    offer(`${data.id}-${workflow}-record.json`, new Blob([recordText()], { type: 'application/json' }));
  // The page holds STEP files as text (`before.step.txt`), a type every host serves, and saves
  // them back under their own extension.
  const downloadStep = async (revision) => {
    const file = data.downloads?.[revision];
    if (!file) throw new Error(`No ${revision} STEP on this page`);
    const response = await fetch(file);
    if (!response.ok) throw new Error(`STEP ${revision}: ${response.status}`);
    await offer(`${data.id}-${revision}.step`, new Blob([await response.arrayBuffer()], { type: 'application/step' }));
  };
  if (!stageOnly) {
    el('record-toggle').addEventListener('click', () => {
      el('record').hidden = !el('record').hidden;
    });
    el('download-record').addEventListener('click', () =>
      downloadRecord().catch((error) => status(error.message ?? String(error), true)),
    );
    for (const revision of Object.keys(data.downloads ?? {}))
      button(el('downloads'), `Download ${revision} STEP`, () => downloadStep(revision));
  }

  // The viewer's parts list would list every region of the diff as a part; the slider replaces it.
  const viewer = createViewer(el('stage'), { theme: 'auto', partsList: false, spin: false });
  const model = await viewer.load(data.model);
  // The review widgets take the page's report tokens and theme through this.
  const review = cinemaReview(viewer, el('stage'));
  const instances = [];
  // Redraws the assembly tree's eyes once a view, a reset or a slider changes what is drawn.
  let refreshTree = () => {};
  const visit = (nodes) => {
    for (const node of nodes) {
      if (node.faceIds) instances.push(node);
      else visit(node.children);
    }
  };
  visit(model.children);
  const byName = new Map();
  for (const instance of instances) byName.set(instance.name, [...(byName.get(instance.name) ?? []), instance]);
  /** The one instance, or else node, of that name. */
  const part = (name) => {
    const found = byName.get(name) ?? model.findAll(name);
    if (found.length !== 1)
      throw new Error(`Expected one part named ${name}, found ${found.length}`);
    return found[0];
  };
  const selection = (name, ids) => {
    const instance = part(name);
    for (const id of ids)
      if (!instance.faceIds.includes(id))
        throw new Error(`Stale face ${id} in ${name}; rebuild the page for this run`);
    return instance.faces(ids);
  };
  const byPath = new Map(instances.map((instance) => [instance.path, instance]));
  /**
   * The part face under the pointer: the nearest face of a part showing, where a diff region counts
   * only at `PICKABLE` opacity or more. A face already lit counts however faint, hidden included. A
   * hit on a region maps to the revision face it lies on, or else the later revision's face on the
   * same ray, so pointing always lands on a real face.
   */
  const pointAt = (event) => {
    if (disposed) return null;
    const hits = viewer.pickAt({ clientX: event.clientX, clientY: event.clientY }).filter((h) => h.kind === 'face');
    const where = (h) => (Array.isArray(h.point) ? h.point : h.point?.toArray?.() ?? null);
    for (const h of hits) {
      const instance = byPath.get(h.instance);
      if (!instance) continue;
      const name = instance.name;
      const role = regionRole.get(name);
      if (!role || name === data.parts.before || name === data.parts.after) {
        const found = { part: name, face: h.id, point: where(h) };
        if (instance.visible || isLit(found)) return found;
        continue;
      }
      const owner = owners.get(`${name}|${h.id}`);
      if (owner && isLit(owner)) return { ...owner, point: where(h), via: name };
      if (!instance.visible || (!referenced.has(name) && regionOpacity(role) < PICKABLE)) continue;
      if (owner) return { ...owner, point: where(h), via: name };
      const under = hits.find((x) => x.instance === part(data.parts.after).path);
      return under ? { part: data.parts.after, face: under.id, point: where(under), via: name } : null;
    }
    return null;
  };
  /**
   * Click a face to light it (again to drop it; empty space clears); right-click, or a long press of
   * about 550 ms on touch, calls `onComment` with the face. A press that moves more than 4 px is the
   * viewer's orbit or pan, so a right-drag still pans. The context menu is suppressed on the canvas only.
   */
  const measuring = () =>
    el('stage').querySelector('[aria-label="Measure surfaces"]')?.getAttribute('aria-pressed') === 'true';
  const enablePointing = ({ onComment }) => {
    const canvas = el('stage').querySelector('canvas');
    if (!canvas) return () => undefined;
    let down = null;
    let timer = null;
    const far = (e) => down && Math.hypot(e.clientX - down.x, e.clientY - down.y) > 4;
    const onMenu = (e) => e.preventDefault();
    const onDown = (e) => {
      down = { x: e.clientX, y: e.clientY, button: e.button, moved: false, long: false };
      clearTimeout(timer);
      if (e.pointerType === 'touch') {
        const at = { clientX: e.clientX, clientY: e.clientY };
        timer = setTimeout(() => {
          if (!down || down.moved) return;
          down.long = true;
          const p = pointAt(at);
          if (p) onComment(p, at);
        }, 550);
      }
    };
    const onMove = (e) => {
      if (far(e)) {
        down.moved = true;
        clearTimeout(timer);
      }
    };
    const onUp = (e) => {
      clearTimeout(timer);
      const d = down;
      if (d && far(e)) d.moved = true;
      down = null;
      if (!d || d.long || d.moved || picking || root.dataset.picking) return;
      const p = pointAt(e);
      if (d.button === 2) {
        if (p) onComment(p, e);
        return;
      }
      // While the ruler is on, a click picks its surfaces, by its own rules and colours.
      if (d.button !== 0 || measuring()) return;
      if (!p) pointing.clear();
      else pointing.toggle(p);
    };
    canvas.addEventListener('contextmenu', onMenu);
    canvas.addEventListener('pointerdown', onDown);
    canvas.addEventListener('pointermove', onMove);
    canvas.addEventListener('pointerup', onUp);
    return () => {
      clearTimeout(timer);
      down = null;
      canvas.removeEventListener('contextmenu', onMenu);
      canvas.removeEventListener('pointerdown', onDown);
      canvas.removeEventListener('pointermove', onMove);
      canvas.removeEventListener('pointerup', onUp);
    };
  };
  // The diff's region solids are drawn in place of the revisions, so a face is the same surface on
  // both: `data.diff.faces` (from the run) gives the revision faces each region face lies on, which
  // for a mesh diff can be several faces of one surface. A style on a revision's face goes on its
  // region faces too, and a click on a region face points at a revision face, the later revision's
  // where it lies on both.
  const twins = new Map();
  const owners = new Map();
  // With `keepDiff` and the run's face map, the diff stays on screen under the slider's control and
  // every view styles its faces on the regions; without the map a view shows the revision instead.
  const diffAlways = keepDiff && Object.keys(data.diff?.faces ?? {}).length > 0;
  const regionRole = new Map(
    Object.entries(data.diff?.regions ?? {}).flatMap(([role, names]) => names.map((name) => [name, role])),
  );
  /** A region's opacity as the slider draws it, and none while the diff is not shown. */
  const regionOpacity = (role) =>
    !diffShown ? 0 : role === 'removed' ? 1 - revision : role === 'added' ? revision : both;
  /** Faces lit by the view or by pointing, as `part|face`. */
  const lit = new Set();
  const isLit = (p) => lit.has(`${p.part}|${p.face}`) || pointed.has(pointKey(p));
  for (const [region, faces] of Object.entries(data.diff?.faces ?? {}))
    for (const [regionFace, on] of Object.entries(faces))
      for (const [name, faces] of Object.entries(on))
        for (const face of faces) {
          const key = `${name}|${face}`;
          twins.set(key, [...(twins.get(key) ?? []), [region, regionFace]]);
          if (!owners.has(`${region}|${regionFace}`) || (name === data.parts.after && owners.get(`${region}|${regionFace}`).part !== name))
            owners.set(`${region}|${regionFace}`, { part: name, face });
        }
  /**
   * Styles faces of a revision and the same surfaces on the diff's regions. A thread's faces show
   * on the regions at their own opacity, full unless the style says otherwise, whatever the sliders
   * do to the rest of the region. While the diff shows, a face with a twin on a region is styled
   * there alone: drawn on the revision too, the two drawings of one surface fight. Returns each
   * selection with its style and whether it is such a revision face.
   */
  const styleFaces = (name, ids, style) => {
    const twinned = ids.filter((id) => twins.has(`${name}|${id}`));
    const alone = ids.filter((id) => !twins.has(`${name}|${id}`));
    const pairs = [];
    if (alone.length) pairs.push([selection(name, alone), style, false]);
    if (twinned.length) pairs.push([selection(name, twinned), style, true]);
    const onRegion = { ...style, visible: true, opacity: style.opacity ?? 1 };
    for (const id of twinned)
      for (const [region, regionFace] of twins.get(`${name}|${id}`))
        pairs.push([selection(region, [regionFace]), onRegion, false]);
    for (const pair of pairs) applyStyle(pair);
    return pairs;
  };
  const applyStyle = ([s, style, twinned]) => s.style(twinned && diffShown ? null : style);
  /** A face's geometry from the run (kind, radius, area), for Claude; never shown as an id. */
  const faceInfo = (name, face) => ({ part: name, face, ...(data.faceInfo?.[name]?.[face] ?? {}) });
  const revisions = [data.parts.before, data.parts.after].filter(
    (name, i, all) => name && all.indexOf(name) === i,
  );
  /** What the page calls each revision: the data's `labels`, or Rev A and Rev B. */
  const labels = { before: data.labels?.before || 'Rev A', after: data.labels?.after || 'Rev B' };
  const partLabel = (name) =>
    name === data.parts.after && name !== data.parts.before
      ? labels.after
      : name === data.parts.before && name !== data.parts.after
        ? labels.before
        : name;

  let note = null;
  const styled = [];
  // Drawn lines and labels (edge and axis visuals), in the viewer's own overlay layer.
  const OVERLAY = 'visual';
  const overlay = (items) => viewer.setOverlay(OVERLAY, items?.length ? items : null);
  const paint = (name, ids, style) => {
    const pairs = ids.length ? styleFaces(name, ids, style) : [[part(name), style]];
    for (const id of ids) lit.add(`${name}|${id}`);
    if (!ids.length) part(name).style(style);
    styled.push(...pairs);
    if (pointed.size && !batching) paintPointed();
  };
  // While true, `paint` leaves repainting the pointed faces to its caller, which paints many.
  let batching = false;

  // Pointing: faces the reader lights by clicking, drawn in their own colour on top of whatever the
  // view has coloured, and handed to the workflow to send with the next reply. Face ids stay in the
  // data; nothing here writes one into text.
  const POINT_COLOUR = '#facc15';
  const pointed = new Map();
  const pointKey = (p) => `${p.part}|${p.face}`;
  let pointStyled = [];
  let repainting = false;
  const pointListeners = new Set();
  /** Repaints "pointed face, otherwise the view's own colour". Guarded: a repaint never re-enters. */
  const paintPointed = () => {
    if (repainting) return;
    repainting = true;
    try {
      for (const s of pointStyled.splice(0)) s.style(null);
      for (const pair of styled) applyStyle(pair);
      for (const p of pointed.values())
        for (const [s] of styleFaces(p.part, [p.face], { color: POINT_COLOUR, opacity: 1, visible: true }))
          pointStyled.push(s);
    } finally {
      repainting = false;
    }
    const list = [...pointed.values()];
    for (const f of pointListeners) f(list);
  };
  const pointing = {
    colour: POINT_COLOUR,
    list: () => [...pointed.values()].map(({ part: name, face }) => ({ part: name, face })),
    has: (p) => pointed.has(pointKey(p)),
    toggle(p) {
      if (pointed.has(pointKey(p))) pointed.delete(pointKey(p));
      else pointed.set(pointKey(p), { part: p.part, face: p.face });
      log('point', { part: p.part, face: p.face, on: pointed.has(pointKey(p)) });
      paintPointed();
    },
    only(...faces) {
      pointed.clear();
      for (const p of faces) pointed.set(pointKey(p), { part: p.part, face: p.face });
      paintPointed();
    },
    clear() {
      if (!pointed.size) return;
      pointed.clear();
      log('point-clear', {});
      paintPointed();
    },
    onChange(f) {
      pointListeners.add(f);
      return () => pointListeners.delete(f);
    },
  };
  /** Clears the visuals: the note, styles, section, and every part but the later revision. */
  const resetView = ({ keepNote = false } = {}) => {
    if (!keepNote) {
      note?.dispose();
      note = null;
    }
    for (const [s] of styled.splice(0)) s.style(null);
    lit.clear();
    referenced.clear();
    viewer.setSection(null);
    overlay(null);
    for (const instance of instances)
      instance.style({ visible: instance.name === data.parts.after, opacity: 1 });
    diffShown = false;
    if (diffAlways) showDiff({ fit: false });
    if (pointed.size) paintPointed();
    refreshTree();
  };
  const diffRegions = () => data.diff?.regions ?? {};
  // Rev A to Rev B over the diff: the material both revisions share stays solid, the removed
  // regions fade out and the added regions fade in as the slider moves from Rev A to Rev B.
  let revision = 0.5;
  // The opacity of what both revisions have, from its own slider: half, so changes inside show.
  let both = 0.5;
  // Diff regions a view is about, drawn whole whatever the sliders say.
  const referenced = new Set();
  let diffShown = false;
  const fade = () => {
    if (!diffShown) return;
    const set = (role, opacity) => {
      for (const name of diffRegions()[role] ?? [])
        part(name).style(referenced.has(name) ? { visible: true, opacity: 1 } : { visible: opacity > 0.02, opacity });
    };
    set('common', both);
    set('removed', 1 - revision);
    set('added', revision);
    refreshTree();
  };
  const showDiff = ({ fit = true } = {}) => {
    if (!data.diff?.regions) throw new Error('No golf diff is included for this view');
    for (const instance of instances) instance.visible = false;
    batching = true;
    try {
      for (const [role, color] of Object.entries(DIFF_COLOURS))
        for (const name of diffRegions()[role] ?? []) paint(name, [], { color });
    } finally {
      batching = false;
    }
    diffShown = true;
    // Faces lit before the diff showed move off the revisions onto the regions.
    paintPointed();
    addSlider();
    fade();
    const boxes = Object.values(diffRegions())
      .flat()
      .map((name) => part(name).bounds());
    if (fit && boxes.length)
      viewer.camera.fit({
        bounds: () => ({
          min: [0, 1, 2].map((axis) => Math.min(...boxes.map((box) => box.min[axis]))),
          max: [0, 1, 2].map((axis) => Math.max(...boxes.map((box) => box.max[axis]))),
        }),
      });
  };
  const addSlider = () => {
    if (el('revbar')) return;
    const bar = document.createElement('div');
    bar.id = 'revbar';
    const range = (value, label) => {
      const input = Object.assign(document.createElement('input'), { type: 'range', min: 0, max: 1, step: 0.05, value });
      input.setAttribute('aria-label', label);
      return input;
    };
    const swatch = (role, label) => {
      const item = document.createElement('span');
      item.className = 'revkey-item';
      const sw = document.createElement('i');
      const c = DIFF_COLOURS[role];
      sw.style.background = `rgb(${c.r * 255} ${c.g * 255} ${c.b * 255})`;
      item.append(sw, label);
      return item;
    };
    const slider = range(revision, `${labels.before} to ${labels.after}`);
    const revisionRange = document.createElement('label');
    revisionRange.className = 'revrange';
    const name = (text) => Object.assign(document.createElement('span'), { className: 'revname', textContent: text, title: text });
    revisionRange.append(name(labels.before), slider, name(labels.after));
    // What the first revision alone has on its side of the slider, the second's on the other.
    if (keepDiff) bar.append(swatch('removed', 'removed'), revisionRange, swatch('added', 'added'));
    else bar.append(revisionRange);
    const bothSlider = range(both, 'Opacity of what both revisions have');
    const common = document.createElement('label');
    common.className = 'revrange revboth';
    common.append(swatch('common', 'both'), bothSlider);
    bar.append(common);
    el('stage').append(bar);
    bothSlider.addEventListener('input', () => {
      both = Number(bothSlider.value);
      if (!diffShown) showDiff({ fit: false });
      fade();
    });
    bothSlider.addEventListener('change', () => log('diff-both', { opacity: both }));
    // Moving the slider shows the diff over whatever the current item shows, keeping its card.
    slider.addEventListener('input', () => {
      revision = Number(slider.value);
      // The diff replaces the revisions; the faces lit on them stay lit on the regions.
      if (!diffShown) showDiff({ fit: false });
      fade();
    });
    slider.addEventListener('change', () => log('diff-slider', { revision }));
  };
  if (data.diff?.regions) addSlider();

  // ---- the assembly tree, top left ---------------------------------------------------------------
  // Each row lights its parts' visibility with its eye, isolates them, or fits the view to them;
  // what it hides stays hidden whatever the views and the slider show.
  let isolated = null;
  const addTree = () => {
    const box = document.createElement('section');
    box.className = 'parts-tree';
    box.setAttribute('aria-label', 'Assembly tree');
    const head = document.createElement('button');
    head.type = 'button';
    head.className = 'parts-tree-head';
    head.textContent = 'Parts';
    const list = document.createElement('ul');
    list.setAttribute('role', 'tree');
    const showAll = document.createElement('button');
    showAll.type = 'button';
    showAll.className = 'parts-tree-all';
    showAll.textContent = 'Back to the view';
    box.append(head, list, showAll);
    el('stage').append(box);
    // The revisions and the diff are drawings of one part, so one row.
    // A clash's regions follow the two bodies it lies between, so they are not rows of their own.
    // The run lists every clash it showed; the sweep and the clash visuals say what each is between.
    const between = new Map((data.clashes ?? []).map((c) => [c.name, []]));
    for (const e of data.sweep?.entries ?? []) if (e.clash) between.set(e.clash, e.between ?? []);
    for (const item of [...(data.pool ?? []), ...(data.findings ?? []), ...(data.questions ?? [])])
      if (item.visual?.kind === 'clash') between.set(item.visual.name, item.visual.between ?? []);
    const clashRegions = (name) => instances.filter((i) => i.groups?.[0] === name);
    const inClash = new Set([...between.keys()].flatMap(clashRegions));
    // A clash shows while either body it lies between does; one between no known bodies always does.
    const followBodies = () => {
      for (const [name, bodies] of between) {
        const followed = bodies.flatMap((body) => byName.get(body) ?? []);
        const hidden = bodies.length > 0 && followed.every((body) => body.hidden);
        for (const region of clashRegions(name)) region.hidden = hidden;
      }
    };
    const items = treeItems(instances.filter((i) => !inClash.has(i)), {
      parts: data.parts,
      regions: data.diff?.regions,
      label: partLabel,
      together: data.partName || data.title?.split(':')[0] || 'Part',
    });
    const everything = items.flatMap((item) => item.instances);
    const open = new Set(items.filter((item) => (item.children?.length ?? 0) <= 12));
    const setOpen = (on) => {
      head.setAttribute('aria-expanded', String(on));
      list.hidden = !on;
    };
    setOpen(el('stage').clientWidth >= 700);
    head.addEventListener('click', () => setOpen(list.hidden));
    const draw = () => {
      followBodies();
      list.replaceChildren(...items.map((item) => row(item)));
      showAll.hidden = !everything.some((i) => i.hidden || i.shown);
    };
    const icon = (name) => {
      const span = document.createElement('span');
      span.className = 'parts-tree-icon';
      span.innerHTML = TREE_ICONS[name];
      return span;
    };
    const tool = (name, labelText, pressed, action) => {
      const b = document.createElement('button');
      b.type = 'button';
      b.className = 'parts-tree-tool';
      b.setAttribute('aria-label', labelText);
      b.title = labelText;
      b.setAttribute('aria-pressed', String(pressed));
      b.innerHTML = TREE_ICONS[name];
      b.addEventListener('click', (event) => {
        event.stopPropagation();
        action();
        draw();
      });
      return b;
    };
    const row = (item) => {
      const key = item.ref ?? JSON.stringify(item.instances.map((i) => [i.model?.name ?? '', i.path]));
      const li = document.createElement('li');
      li.setAttribute('role', 'treeitem');
      const line = document.createElement('div');
      line.className = 'parts-tree-row';
      if (item.ref) line.dataset.groupRef = item.ref;
      // What the row shows is what is drawn now, whether a view or the user hid it.
      const hidden = !item.instances.some((i) => i.visible);
      line.dataset.hidden = String(hidden);
      const toggle = document.createElement('button');
      toggle.type = 'button';
      toggle.className = 'parts-tree-toggle';
      if (item.children?.length) {
        const expanded = open.has(item);
        li.setAttribute('aria-expanded', String(expanded));
        toggle.textContent = expanded ? '▾' : '▸';
        toggle.setAttribute('aria-label', `${expanded ? 'Collapse' : 'Expand'} ${item.name}`);
        toggle.addEventListener('click', () => {
          if (open.has(item)) open.delete(item);
          else open.add(item);
          draw();
        });
      } else toggle.disabled = true;
      const name = document.createElement('button');
      name.type = 'button';
      name.className = 'parts-tree-name';
      name.textContent = item.name;
      if (item.count > 1) {
        const count = document.createElement('span');
        count.className = 'parts-tree-count';
        count.textContent = `×${item.count}`;
        name.append(count);
      }
      name.title = `Fit the view to ${item.name}`;
      name.addEventListener('click', () => {
        const boxes = item.instances.filter((i) => !i.hidden).map((i) => i.bounds());
        if (boxes.length)
          viewer.camera.fit({
            bounds: () => ({
              min: [0, 1, 2].map((axis) => Math.min(...boxes.map((b) => b.min[axis]))),
              max: [0, 1, 2].map((axis) => Math.max(...boxes.map((b) => b.max[axis]))),
            }),
          });
        for (const current of list.querySelectorAll('[aria-current]')) current.removeAttribute('aria-current');
        line.setAttribute('aria-current', 'true');
        log('tree-select', { name: item.name });
      });
      line.append(
        toggle,
        icon(item.kind),
        name,
        tool(hidden ? 'hidden' : 'shown', `${hidden ? 'Show' : 'Hide'} ${item.name}`, hidden, () => {
          if (hidden) reveal(item.instances);
          else for (const i of item.instances) Object.assign(i, { hidden: true, shown: false });
          isolated = null;
        }),
        tool('isolate', `Isolate ${item.name}`, isolated === key, () => {
          isolated = isolated === key ? null : key;
          const kept = new Set(item.instances);
          for (const i of everything) i.hidden = isolated ? !kept.has(i) : false;
          if (isolated) reveal(item.instances);
        }),
      );
      li.append(line);
      if (item.children?.length && open.has(item)) {
        const inner = document.createElement('ul');
        inner.setAttribute('role', 'group');
        inner.append(...item.children.map((child) => row(child)));
        li.append(inner);
      }
      return li;
    };
    showAll.addEventListener('click', () => {
      for (const i of everything) Object.assign(i, { hidden: false, shown: false });
      isolated = null;
      draw();
    });
    refreshTree = draw;
    draw();
  };
  /** Draws `parts` again: no longer hidden, and shown over their view where it hides them all. */
  const reveal = (parts) => {
    for (const i of parts) i.hidden = false;
    if (!parts.some((i) => i.visible)) for (const i of parts) i.shown = true;
  };
  if (tree) addTree();
  const refreshModel = () => {
    instances.length = 0;
    byName.clear();
    byPath.clear();
    if (viewer.models.some((current) => current.name === model.name)) visit(model.children);
    for (const instance of instances) {
      byName.set(instance.name, [...(byName.get(instance.name) ?? []), instance]);
      byPath.set(instance.path, instance);
    }
    if (tree) {
      root.querySelector('.parts-tree')?.remove();
      refreshTree = () => {};
      if (instances.length) addTree();
    }
  };
  const stopModel = viewer.on('change', refreshModel);
  const stopLost = viewer.on('error', refreshModel);
  const setRevision = (value) => {
    revision = value;
    const slider = el('revbar')?.querySelector('input');
    if (slider) slider.value = value;
    fade();
  };
  /** What the diff found, with the exact volume change beside a mesh method's totals. */
  const diffSummary = () => {
    const d = data.diff;
    if (!d) return [];
    const count = (role) => diffRegions()[role]?.length ?? 0;
    const lines = [
      `${d.method === 'exact' ? 'Exact' : 'Mesh'} diff: removed ${count('removed')}, added ${count('added')}, common ${count('common')} regions.`,
    ];
    if (d.volumes)
      lines.push(
        `Exact volume change: ${formatValue(d.volumes.net)} mm³ (${formatValue(d.volumes.before)} to ${formatValue(d.volumes.after)} mm³).`,
      );
    if (d.method === 'mesh') {
      lines.push(
        d.deviation === undefined
          ? 'Mesh regions are approximate.'
          : `Mesh regions are approximate: deviation ${formatValue(d.deviation)} mm, ${d.ignored} shallow regions ignored.`,
      );
      if (d.volumes && d.meshNet !== undefined && Math.abs(d.meshNet - d.volumes.net) > 0.05 * Math.abs(d.volumes.net))
        lines.push(
          `The mesh regions' net change, ${formatValue(d.meshNet)} mm³, differs from the exact change by more than 5%; use the exact figure for totals.`,
        );
    }
    return lines;
  };
  /**
   * The overlay of an `edge` visual (its `paths`, polylines in the part's frame) or an `axis` visual
   * (its `axes`, each `from` and `to`), drawn in front of the model with a halo, each with a label.
   */
  const drawn = (item, v) => {
    // The parts sit where the run placed them, so the run's points are already in the model frame.
    const at = (p) => [Number(p[0]), Number(p[1]), Number(p[2])];
    const items = [];
    const label = (points, text, color) => {
      if (!text) return;
      const mid = points[Math.floor(points.length / 2)];
      items.push({ type: 'label', position: mid, text, style: { color }, className: 'overlay-label spin-label' });
    };
    if (v.kind === 'edge') {
      const color = v.color ?? '#d9342b';
      for (const path of v.paths ?? []) {
        const points = path.map(at);
        items.push({ type: 'line', points, style: { color, width: 4, depth: 'front', halo: { color: '#ffffff', width: 2 } } });
        for (const end of [points[0], points.at(-1)])
          items.push({ type: 'point', position: end, diameter: 7, style: { color, depth: 'front' } });
      }
      if (v.paths?.length) label(v.paths[0].map(at), v.label, color);
    } else {
      for (const axis of v.axes ?? []) {
        const color = axis.color ?? v.color ?? '#c97b2a';
        const points = [at(axis.from), at(axis.to)];
        items.push({ type: 'line', points, style: { color, width: 2.5, depth: 'front', dash: [3, 2], halo: { color: '#ffffff', width: 1.5 } } });
        if (axis.label) items.push({ type: 'label', position: points[1], text: axis.label, style: { color }, className: 'overlay-label spin-label' });
      }
    }
    return items;
  };
  /**
   * A `volume` visual: each region it names, of the diff (`delta/added[0]`) or a clash
   * (`clash[0]`), lit whole in the selection colour over the sliders, the diff kept around it; the
   * view fits them.
   */
  const showVolume = (v) => {
    if (data.diff?.regions && !diffShown) showDiff({ fit: false });
    for (const name of v.regions) {
      referenced.add(name);
      paint(name, [], { color: SELECTED, visible: true, opacity: 1 });
    }
    fade();
    const boxes = v.regions.map((name) => part(name).bounds());
    viewer.camera.fit({
      bounds: () => ({
        min: [0, 1, 2].map((axis) => Math.min(...boxes.map((b) => b.min[axis]))),
        max: [0, 1, 2].map((axis) => Math.max(...boxes.map((b) => b.max[axis]))),
      }),
    });
  };
  /**
   * A `clash` visual: the regions `show(clash, name)` drew, solid, with the parts it is `between`
   * seen through and the diff put away until the slider moves; the view fits the regions.
   */
  const showClash = (v) => {
    const regions = instances.filter((i) => i.groups?.[0] === v.name);
    if (!regions.length) throw new Error(`No clash named ${v.name} in this run`);
    for (const name of Object.values(diffRegions()).flat()) part(name).visible = false;
    diffShown = false;
    paintPointed();
    for (const name of v.between ?? []) part(name).style({ visible: true, opacity: 0.25 });
    for (const region of regions) region.style({ visible: true, opacity: 1 });
    const boxes = regions.map((r) => r.bounds());
    viewer.camera.fit({
      bounds: () => ({
        min: [0, 1, 2].map((axis) => Math.min(...boxes.map((b) => b.min[axis]))),
        max: [0, 1, 2].map((axis) => Math.max(...boxes.map((b) => b.max[axis]))),
      }),
    });
  };
  /**
   * Draws `item`'s visual. A measurement's value appears in `target` (an element the caller
   * places), from the run's precomputed value at once where the data has one, then from the
   * viewer's own measurement. `live()` is false once a newer view has started, so a slow
   * measurement never changes a later view.
   */
  const show = async (item, options = {}) => {
    try {
      return await drawView(item, options);
    } finally {
      refreshTree();
    }
  };
  const drawView = async (item, { live, target } = {}) => {
    const instance = part(item.part),
      ids = item.faces ?? [],
      v = item.visual ?? { kind: 'light' };
    // With `keepDiff`, a question about the whole part keeps the diff, and the camera where it is.
    if (v.kind === 'light' && !ids.length && data.diff?.regions && keepDiff) {
      showDiff({ fit: false });
      log('view', { item: item.id, part: item.part, faces: ids, visual: v });
      return;
    }
    if (!diffAlways) instance.style({ visible: true, opacity: ids.length ? 0.15 : 1 });
    // A view about one diff region draws it whole, over the sliders; a diff view is about them all.
    if (v.kind !== 'diff' && Object.values(diffRegions()).flat().includes(item.part)) {
      referenced.add(item.part);
      fade();
    }
    if (ids.length) paint(item.part, ids, { color: SELECTED, opacity: 1 });
    viewer.camera.fit(instance);
    if (v.kind === 'volume') {
      showVolume(v);
      log('view', { item: item.id, part: item.part, faces: ids, visual: v });
      return;
    }
    if (v.kind === 'clash') {
      showClash(v);
      log('view', { item: item.id, part: item.part, faces: ids, visual: v });
      return;
    }
    if (v.kind === 'edge' || v.kind === 'axis') {
      overlay(drawn(item, v));
      log('view', { item: item.id, part: item.part, faces: ids, visual: { ...v, paths: undefined, axes: undefined } });
      if (v.measure) await measure(item, v.measure, target, live ?? (() => true));
      return;
    }
    if (v.kind === 'ghost')
      paint(v.part, v.faces ?? [], { visible: true, opacity: 0.25, color: '#b55252' });
    else if (v.kind === 'diff') {
      showDiff();
      log('diff', { item: item.id, ...data.diff });
    } else if (v.kind === 'section') viewer.setSection(v.plane);
    else if (v.kind === 'thickness')
      paint(item.part, ids, { thickness: { min: v.min, max: v.max }, opacity: 1 });
    else if (v.kind === 'group') {
      for (const group of v.groups)
        paint(item.part, group.faces, { color: group.color, opacity: 1 });
    } else if (v.kind === 'measure') {
      log('view', { item: item.id, part: item.part, faces: ids, visual: v });
      await measure(item, v, target, live ?? (() => true));
      return;
    } else if (v.kind !== 'light') throw new Error(`Unsupported visual action: ${v.kind}`);
    // A diff view is a view too: the session history and the coverage count it as opened.
    log('view', { item: item.id, part: item.part, faces: ids, visual: v });
  };
  const measure = async (item, v, target, live) => {
    if (v.faces.length < 1 || v.faces.length > 2)
      throw new Error('A measurement needs one or two named faces');
    const on = v.part ?? item.part;
    const label = (value, unit, from) => {
      target.replaceChildren();
      const shown = document.createElement('div');
      shown.className = 'measure';
      shown.textContent = formatValue(value);
      shown.append(' ', Object.assign(document.createElement('small'), { textContent: unit }));
      target.append(shown);
      if (from) text(target, from).className = 'note';
    };
    if (Number.isFinite(v.value)) label(v.value, v.unit ?? 'mm', 'From the run; checking here…');
    else text(target, 'Measuring…').className = 'note';
    paint(on, v.faces, { color: SELECTED, opacity: 1, visible: true });
    let measured;
    try {
      const result = await viewer.inspect(
        selection(on, [v.faces[0]]),
        v.faces.length === 2 ? selection(on, [v.faces[1]]) : undefined,
      );
      if (!live()) return;
      measured = selectMeasurement(result.report, v.faces.length, v.field);
    } catch (error) {
      if (!live()) return;
      if (Number.isFinite(v.value)) {
        label(v.value, v.unit ?? 'mm', `From the run. This page could not measure it: ${error.message ?? error}`);
        return;
      }
      throw error;
    }
    if (!live()) return;
    label(measured.value, measured.unit);
    log('measurement', {
      item: item.id,
      field: v.field,
      value: measured.value,
      unit: measured.unit,
      status: measured.status,
      error: measured.error,
      faces: v.faces,
      run: v.value,
    });
  };

  // Threads: each is `threads/<id>` (what it is about and where it is pinned) with its messages
  // at `threads/<id>/entries/<n>`. Review items, spin turns, the reader's own threads and the
  // agent's threads are all listed. A resolved thread with a later message is open again.
  const threadDocs = new Map();
  const lastEntries = new Map();
  const entryStops = new Map();
  /** How many threads' messages the page follows live, under the host's 64 live queries. */
  const FOLLOWED_THREADS = 40;
  let me = '';
  void channel
    .me()
    .then((id) => {
      me = id;
    })
    .catch(() => undefined);
  const seenKey = `${storageKey}:seen`;
  let seen = {};
  try {
    seen = JSON.parse(localStorage.getItem(seenKey) ?? '{}') ?? {};
  } catch {
    seen = {};
  }
  const markSeen = (id) => {
    const last = lastEntries.get(id);
    if (!last) return;
    seen[id] = last.at;
    try {
      localStorage.setItem(seenKey, JSON.stringify(seen));
    } catch {
      /* kept for this visit only */
    }
  };
  const localThreads = `${storageKey}:threads`;
  const threadSubs = new Set();
  const readLocal = () => {
    try {
      return JSON.parse(localStorage.getItem(localThreads) ?? '{}') ?? {};
    } catch {
      return {};
    }
  };
  // Thread documents: the database on an artifact, this browser otherwise.
  const threadStore = handles.db
    ? {
        watch: (next, failed) =>
          handles.db.collection('threads').onSnapshot(
            (s) =>
              next(
                s.docs
                  .filter((d) => d.exists)
                  .map((d) => ({ ...d.data(), id: d.id }))
                  .filter((t) => t.anchor),
              ),
            (error) => failed(error),
          ),
        // The host's `update` refuses a document that does not exist yet, so a new one is `set`.
        merge: async (id, patch) => {
          const doc = handles.db.doc(`threads/${id}`);
          const old = await doc.get().catch(() => null);
          if (old?.exists && doc.update) await doc.update(patch);
          else await doc.set({ ...(old?.exists ? old.data() : {}), ...patch });
        },
      }
    : {
        watch: (next) => {
          threadSubs.add(next);
          queueMicrotask(() =>
            next(Object.entries(readLocal()).map(([id, t]) => ({ ...t, id }))),
          );
          return () => threadSubs.delete(next);
        },
        merge: async (id, patch) => {
          const all = readLocal();
          all[id] = { ...(all[id] ?? {}), ...patch };
          try {
            localStorage.setItem(localThreads, JSON.stringify(all));
          } catch {
            /* kept for this visit only */
          }
          const list = Object.entries(all).map(([key, t]) => ({ ...t, id: key }));
          for (const f of threadSubs) f(list);
        },
      };
  const isResolved = (t) => {
    if (!t.resolvedAt) return false;
    const last = lastEntries.get(t.id);
    return !(last && last.at > t.resolvedAt);
  };
  const facePairs = (t) => t.faces ?? (t.anchor ? [{ part: t.anchor.part, face: t.anchor.face }] : []);
  const titleOf = (t) =>
    t.title ||
    `New thread · ${partLabel(t.anchor?.part ?? '')} ${t.anchor?.face ?? ''}`.trim();
  const ordered = () =>
    [...threadDocs.values()].sort((a, b) => (a.openedAt ?? '').localeCompare(b.openedAt ?? ''));
  let opened = null; // the thread whose card or item is showing
  let onListChange = () => {};
  const unread = (t) => {
    const last = lastEntries.get(t.id);
    return last?.by === 'claude' && last.at > (seen[t.id] ?? '') && opened !== t.id;
  };
  const where = (t) =>
    facePairs(t)
      .map((f) => `${partLabel(f.part)} ${f.face}`)
      .join(', ');
  const lastLine = (t) => {
    const last = lastEntries.get(t.id);
    if (!last) return 'No messages yet';
    const who = last.by === 'claude' ? 'Claude' : last.by === me ? 'You' : 'Someone';
    return `${who}: ${last.text.slice(0, 60)}`;
  };
  // The workflow draws its own list of threads when they change.
  const drawThreads = () => onListChange();
  // Resolves once the first list of threads has arrived, so a page can resume from it.
  let threadsLoaded;
  const threadsReady = new Promise((resolve) => {
    threadsLoaded = resolve;
  });
  const stopThreads = threadStore.watch((list) => {
    threadsLoaded();
    threadDocs.clear();
    for (const t of list) threadDocs.set(t.id, t);
    // The host allows 64 live queries a view, so the messages of the newest threads are followed
    // and the rest are let go.
    const followed = new Set(
      [...list]
        .sort((p, q) => String(q.openedAt ?? '').localeCompare(String(p.openedAt ?? '')))
        .slice(0, FOLLOWED_THREADS)
        .map((t) => t.id),
    );
    for (const [id, stop] of entryStops)
      if (!followed.has(id)) {
        stop();
        entryStops.delete(id);
        // Its last message would go stale, and with it whether it has a new reply.
        lastEntries.delete(id);
      }
    for (const id of followed)
      if (!entryStops.has(id) && !channel.unavailable)
        entryStops.set(
          id,
          channel.entries(
            id,
            (entries) => {
              const last = entries.at(-1);
              if (last) lastEntries.set(id, last);
              if (opened === id) markSeen(id);
              drawThreads();
            },
            (error) => status(`A thread's messages could not be read: ${error?.code ?? error?.message ?? error}`, true),
          ),
        );
    drawThreads();
  }, (error) => {
    threadsLoaded();
    status(`The threads could not be read: ${error?.message ?? error}`, true);
  });
  /** Records a thread, or changes what is recorded about it. */
  const saveThread = async (id, patch) => {
    const known = threadDocs.get(id);
    const value = known ? patch : { openedAt: new Date().toISOString(), openedBy: me, ...patch };
    threadDocs.set(id, { ...(known ?? {}), ...value, id });
    drawThreads();
    await threadStore.merge(id, value);
  };
  // Picking a surface: the next click on a face of either revision, or null on Esc. `trigger`, the
  // button that started it, reads Cancel meanwhile.
  let picking = null;
  const pickFace = (trigger) =>
    new Promise((resolve) => {
      picking?.(null);
      root.dataset.picking = 'true';
      const label = trigger?.textContent;
      if (trigger) trigger.textContent = 'Cancel';
      status('Click a surface for the new thread, on the revision the slider is nearer. Esc cancels.');
      // Faces are picked on the revision the slider is nearer, shown whole.
      const on = revision < 0.5 && data.parts.before ? data.parts.before : data.parts.after;
      resetView({ keepNote: true });
      for (const name of revisions) part(name).visible = name === on;
      const done = (value) => {
        off();
        removeEventListener('keydown', onKey);
        picking = null;
        delete root.dataset.picking;
        if (trigger) trigger.textContent = label;
        status();
        resolve(value);
      };
      const onKey = (event) => {
        if (event.key === 'Escape') done(null);
      };
      addEventListener('keydown', onKey);
      const off = viewer.on('pick', (event) => {
        // The nearest face of a revision showing; where both share a surface, the later revision's.
        const later = part(data.parts.after).path;
        const showing = revisions.filter((name) => part(name).visible).map((name) => part(name).path);
        const hit = event.hits
          .filter((h) => h.kind === 'face' && showing.includes(h.instance))
          .sort((a, b) => a.depth - b.depth || (b.instance === later) - (a.instance === later))[0];
        if (!hit) {
          status('Click a face of the part. Esc cancels.');
          return;
        }
        const name = revisions.find((n) => part(n).path === hit.instance);
        done({ part: name, face: hit.id, point: hit.point.toArray() });
      });
      picking = done;
    });
  /** The reader's new thread on a face they pick: its id, or null when they cancel. */
  const startThread = async (trigger) => {
    if (picking) {
      picking(null);
      return null;
    }
    const picked = await pickFace(trigger);
    if (!picked) return null;
    const id = `t-${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
    await saveThread(id, {
      kind: 'reader',
      title: null,
      titleBy: null,
      anchor: picked,
      faces: [{ part: picked.part, face: picked.face }],
    });
    log('thread-new', { thread: id, ...picked });
    return id;
  };

  return {
    el,
    status,
    button,
    text,
    hint,
    log,
    record,
    waitingNotices: unsent,
    handles,
    onArtifact,
    channel,
    quiet,
    viewer,
    model,
    review,
    instances,
    part,
    selection,
    revisions,
    labels,
    partLabel,
    paint,
    resetView,
    showDiff,
    overlay,
    pointing,
    pointAt,
    enablePointing,
    faceInfo,
    setRevision,
    get revision() {
      return revision;
    },
    downloadRecord,
    downloadStep,
    recordText,
    diffSummary,
    show,
    threads: {
      ready: threadsReady,
      docs: threadDocs,
      ordered,
      lastEntries,
      save: saveThread,
      start: startThread,
      pickFace,
      isResolved,
      titleOf,
      facePairs,
      where,
      lastLine,
      unread,
      get me() {
        return me;
      },
      get opened() {
        return opened;
      },
      set opened(id) {
        opened = id;
        if (id) markSeen(id);
        drawThreads();
      },
      set onListChange(f) {
        onListChange = f;
      },
    },
    get note() {
      return note;
    },
    set note(value) {
      note = value;
    },
    dispose() {
      if (disposed) return;
      disposed = true;
      picking?.(null);
      note?.dispose();
      note = null;
      stopModel();
      stopLost();
      stopThreads();
      for (const stop of entryStops.values()) stop();
      viewer.dispose();
    },
  };
}

// A small, feed-backed example. The older openPage above still reads prepared offline bundles.
// The agent posts new content instead of publishing the page again.
export async function openPostedPage(root, workflow, { feed: suppliedFeed, componentsBase = './components/' } = {}) {
  if (!['review', 'spin'].includes(workflow)) throw new Error(`Unknown page: ${workflow}`);
  const ownFeed = !suppliedFeed;
  const feed = suppliedFeed ?? await (await import('./golf-feed.js')).openFeed();
  const element = (tag, text, className) => {
    const result = document.createElement(tag);
    if (text != null) result.textContent = text;
    if (className) result.className = className;
    return result;
  };
  const heading = element('h1', workflow === 'review' ? 'Review' : 'CAD spin');
  const status = element('p', 'Connecting…');
  status.setAttribute('role', 'status');
  const hosted = feed.host !== 'local';
  const intro = element('p', hosted
    ? 'New findings appear here. Reply in the main chat.'
    : 'New findings and questions appear here. Reply in the main chat.');
  const stage = element('div', null, 'stage');
  const selectionControls = element('div', null, 'selection-controls');
  const selectionStatus = element('p', 'Selection not shared');
  selectionStatus.setAttribute('role', 'status');
  const selectionButton = element('button');
  selectionButton.type = 'button';
  selectionButton.hidden = true;
  selectionControls.append(selectionStatus, selectionButton);
  selectionControls.hidden = !hosted;
  const modelMessage = element('p', 'Waiting for a model');
  modelMessage.setAttribute('role', 'status');
  const sections = (workflow === 'review'
    ? hosted ? ['findings', 'verdict'] : ['questions', 'findings', 'verdict']
    : ['items', 'findings', 'coverage'])
    .map((name) => {
      const list = element('ul');
      const section = element('section');
      section.append(element('h2', name[0].toUpperCase() + name.slice(1)), list);
      return { name, section, list };
    });
  root.classList.add('posted-page');
  root.replaceChildren(heading, status, intro, stage, selectionControls, modelMessage,
    ...sections.map(({ section }) => section));

  const component = (name) => new URL(name, new URL(componentsBase, import.meta.url)).href;
  const { openProjectViewer } = await import(component('viewer.js'));
  const { shareSelection, runtimeAcknowledgement } = await import(component('selection.js'));
  let viewer, selection, disposed = false;
  const stopViewer = openProjectViewer(stage, feed, {
    acknowledge: runtimeAcknowledgement(feed),
    selection(current, identity) {
      viewer = current;
      if (hosted) {
        selection = shareSelection({
          feed, viewer, presenter: identity, status: selectionStatus, button: selectionButton,
        });
      }
      return selection;
    },
    presented(catalog, visible) {
      const total = Object.keys(catalog.models).length;
      const count = Object.keys(visible).length;
      modelMessage.hidden = total > 0 && count === total;
      modelMessage.textContent = total ? `${count} of ${total} models displayed` : 'Waiting for a model';
    },
  });
  const text = (value) => {
    if (value == null) return '';
    if (typeof value !== 'object') return String(value);
    if (Array.isArray(value)) return value.map(text).join(', ');
    return [value.title ?? value.label ?? value.kind, value.text ?? value.sentence ?? value.settle]
      .filter((part) => part != null).map(text).join(' — ') || JSON.stringify(value);
  };
  function render() {
    const { kind, missing, snapshotMadeAt } = feed.status;
    status.textContent = missing ? 'Missing update · waiting for a full send'
      : kind === 'signed-out' || kind === 'not-live'
        ? `Not live${snapshotMadeAt ? ` · snapshot ${new Date(snapshotMadeAt).toLocaleString()}` : ''} · sign in for updates`
        : kind === 'catching-up' ? 'Catching up…' : kind === 'live' ? 'Live' : 'Connecting…';
    for (const { name, list } of sections) {
      const post = feed.state.posts.get(`${workflow}.${name}`) ?? feed.state.posts.get(name);
      const value = post?.value;
      const items = Array.isArray(value) ? value : value == null ? [] : [value];
      list.replaceChildren(...items.map((item) => element('li', text(item))));
    }
  }
  const unsubscribe = feed.subscribe(render);
  render();
  return {
    feed,
    get viewer() { return viewer; },
    get selection() { return selection; },
    dispose() {
      if (disposed) return;
      disposed = true;
      unsubscribe();
      stopViewer();
      if (ownFeed) feed.close();
    },
  };
}
