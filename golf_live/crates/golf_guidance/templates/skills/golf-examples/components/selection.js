// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

const bytes = (value) => new TextEncoder().encode(JSON.stringify(value)).length;
const PATH = 'golf_context/selection';
export const ARTIFACT_LIMITS = { entries: 64, bytes: 3072 };
export const OPEN_LIMITS = { entries: 4096, bytes: 1048576 };

export function readSelection(value) {
  if (value?.format !== 2) throw new Error('golf selection format 1 is no longer read; reload the page');
  return value;
}

function entries(picks, presenter) {
  const found = [];
  let unsupported = 0;
  const add = (instance, id) => {
    const identity = presenter.identify?.(instance.model);
    if (presenter.identify && (!identity || typeof instance.path !== 'string')) {
      unsupported++;
      return;
    }
    const part = instance.part?.name;
    if (typeof part !== 'string' || !part || bytes(part) > 1023 ||
        (instance.name !== part && (typeof instance.name !== 'string' || bytes(instance.name) > 1023)) ||
        (id !== undefined && (typeof id !== 'string' || bytes(id) > 1023))) {
      unsupported++;
      return;
    }
    found.push({ ...(identity && { ...identity, occurrence: instance.path }), part, ...(instance.name !== part ? { instance: instance.name } : {}),
      ...(id === undefined ? {} : { id }) });
  };
  for (const pick of picks) {
    const source = pick.instance?.model ?? pick.model ?? pick;
    if (!presenter.identify && (!presenter.model || source?.name !== presenter.model.name)) { unsupported++; continue; }
    if (Array.isArray(pick.ids) && pick.instance) {
      for (const id of pick.ids) {
        if (id.startsWith('Face')) add(pick.instance, id);
        else unsupported++;
      }
    } else {
      unsupported++;
    }
  }
  return { found, unsupported };
}

function referenceEntry(ref, presenter, models, references) {
  const data = ref.options;
  if (data.kind === 'line' && ![data.from, data.to].every((name) => {
    const point = references.find((item) => item.options.name === name && item.options.kind === 'point' &&
      item.model?.tokenValue === ref.model?.tokenValue);
    return point && referenceEntry(point, presenter, models, references);
  })) return null;
  const model = ref.model?.tokenValue && models.find((item) => !item.model &&
    item.tokenValue === ref.model.tokenValue && item.name === ref.model.name);
  if (!model || ref.removed || model.hidden || model.visible === false) return null;
  const identity = presenter.identify?.(model);
  if (presenter.identify && (!identity || (identity.artifact && presenter.current &&
      presenter.current(identity.artifact) !== identity.fingerprint))) return null;
  if (!presenter.identify && presenter.model?.tokenValue !== model.tokenValue) return null;
  const on = data.on;
  const instance = on && models.find((item) => item.model?.tokenValue === model.tokenValue &&
    item.path === on.path);
  if (on && (!instance || !/^Face\(\d+v\d+\)$/.test(on.id) ||
      !instance.faceIds?.includes(on.id) || instance.visible === false || instance.hidden)) return null;
  const part = instance?.part;
  const fields = { point: ['at', 'snap'], line: ['from', 'to'],
    axis: ['anchor', 'direction'], plane: ['origin', 'normal'] }[data.kind];
  if (!fields) return null;
  const entry = { ...(identity && { ...identity, ...(instance && { occurrence: instance.path }) }),
    kind: data.kind, name: data.name };
  for (const field of fields) {
    if (data[field] === undefined) continue;
    entry[field] = ['at', 'anchor', 'direction', 'origin', 'normal'].includes(field)
      ? Array.from(data[field]) : data[field];
  }
  if (on) entry.on = { part: (typeof part?.name === 'function' ? part.name() : part?.name) ?? instance.name,
    id: on.id, instance: instance.path };
  return entry;
}

export function record(viewer, feed, presenter, limits = feed.host === 'artifact' ? ARTIFACT_LIMITS : OPEN_LIMITS, stale = new Set()) {
  const groups = viewer.selectionGroups ?? [{ colour: 'orange', selection: viewer.selection ?? [] }];
  const references = viewer.references ?? [];
  const models = [];
  for (const model of viewer.models ?? []) {
    models.push(model);
    model.traverse?.((instance) => models.push(instance));
  }
  const output = [];
  let unsupported = 0;
  let omitted = 0;
  const base = { format: 2, generation: feed.state.generation, version: presenter.version,
    at: Date.now(), groups: output, omitted: 0, unsupported: 0 };
  if (base.generation != null && bytes(base.generation) > 1023) return null;
  if (!presenter.identify && (typeof base.generation !== 'string' ||
      !Number.isSafeInteger(base.version))) return null;
  const colours = ['orange', 'green', 'blue'];
  const candidates = [];
  for (const colour of colours) {
    const picks = groups.find((group) => group.colour === colour)?.selection ?? [];
    const { found, unsupported: skipped } = entries(picks, presenter);
    unsupported += skipped;
    const seen = new Set();
    for (const face of found) {
      if (face.artifact && presenter.current && presenter.current(face.artifact) !== face.fingerprint) continue;
      if (stale.has(JSON.stringify([colour, face.artifact, face.occurrence, face.part, face.instance, face.id]))) continue;
      const key = JSON.stringify(face);
      if (!seen.has(key)) { candidates.push({ colour, kind: 'faces', entry: face }); seen.add(key); }
    }
    for (const ref of references.filter((item) => item.options.group === colour)) {
      const entry = referenceEntry(ref, presenter, models, references);
      if (entry) candidates.push({ colour, kind: 'references', entry });
      else unsupported++;
    }
  }
  if (!candidates.length && !unsupported) return null;
  let size = bytes({ ...base, omitted: candidates.length, unsupported });
  let accepted = 0;
  for (const { colour, kind, entry } of candidates) {
    let group = output.find((item) => item.colour === colour);
    const newGroup = !group;
    if (!group) group = { colour, faces: [], references: [] };
    const extra = bytes(entry) + (group[kind].length ? 1 : 0) +
      (newGroup ? bytes(group) + (output.length ? 1 : 0) : 0);
    if (accepted >= limits.entries || size + extra > limits.bytes) {
      omitted++;
    } else {
      if (newGroup) output.push(group);
      group[kind].push(entry);
      size += extra;
      accepted++;
    }
  }
  return output.length || unsupported || omitted ? { ...base, omitted, unsupported } : null;
}

export function copyLine(value) {
  readSelection(value);
  const lines = value.groups.map((group) => {
    const faces = group.faces.map((item) => `${item.instance ?? item.part} ${item.id}`).join(', ');
    const kinds = ['point', 'line', 'axis', 'plane'].map((kind) => {
      const refs = group.references.filter((item) => item.kind === kind);
      return refs.length ? `${kind}${refs.length === 1 ? '' : 's'} ${refs.map((item) =>
        kind === 'point' ? `(${item.at.join(',')})` : kind === 'line' ? `${item.from}–${item.to}` : item.name).join(', ')}` : '';
    }).filter(Boolean);
    return `${group.colour}: ${[faces, ...kinds].filter(Boolean).join('; ')}`;
  });
  const summary = `${lines.join('\n')}${value.omitted ? `; ${value.omitted} omitted` : ''}${
    value.unsupported ? `; ${value.unsupported} unsupported` : ''}`;
  return `${summary}\n${JSON.stringify({ golf_selection: value })}`;
}

/** Whether `data` is within `sendToClaudeSession`'s bounds: 4 KiB of JSON, 64 entries a level. */
function sendable(data) {
  const within = (item, depth) => {
    if (depth > 8) return false;
    if (Array.isArray(item)) return item.length <= 64 && item.every((entry) => within(entry, depth + 1));
    if (item && typeof item === 'object') {
      const values = Object.values(item);
      return values.length <= 64 && values.every((entry) => within(entry, depth + 1));
    }
    return true;
  };
  return new TextEncoder().encode(JSON.stringify(data)).length <= 4000 && within(data, 1);
}

/**
 * The selection as one attachment for the chat: its summary and, when it fits, its record.
 * Undefined when even the summary is too large to send.
 */
export function selectionAttachment(value, label) {
  readSelection(value);
  const summary = copyLine(value).split('\n').slice(0, -1).join('\n');
  return [{ label, selection: summary, golf_selection: value }, { label, selection: summary }]
    .find(sendable);
}

// One share for each viewer: `loadViewer` starts it, and a page's own call adds its status and
// button to it rather than starting a second writer of the same record.
const shares = new WeakMap();
const liveShares = new Set();
let activeShare = null;
const editable = (target) => target?.closest?.('input, textarea, select, [contenteditable]');
function copyOwner(target) {
  for (const share of liveShares) {
    if (share.viewer.element?.contains?.(target) || share.status?.parentElement?.contains?.(target))
      return share;
  }
  return activeShare;
}
function pageCopy(event) {
  if (event.repeat || editable(event.target) || editable(globalThis.document?.activeElement) ||
      globalThis.window?.getSelection?.()?.isCollapsed === false) return;
  const owner = copyOwner(event.target);
  if (!owner || owner.viewer.element?.querySelector?.('canvas')?.contains?.(event.target)) return;
  if (owner.viewer.dispatchCopy?.({ type: 'keydown', key: event.key, code: event.code ?? '',
    shiftKey: !!event.shiftKey, ctrlKey: !!event.ctrlKey, altKey: !!event.altKey,
    metaKey: !!event.metaKey, repeat: !!event.repeat })) event.preventDefault();
}
function pageOwner(event) {
  for (const share of liveShares) {
    if (share.viewer.element?.contains?.(event.target) || share.status?.parentElement?.contains?.(event.target)) {
      activeShare = share;
      return;
    }
  }
}
const destinations = new Map();
function claim(destination) {
  if (!destination) return null;
  const state = destinations.get(destination) ?? { owner: null, tail: Promise.resolve() };
  const owner = {};
  state.owner = owner;
  destinations.set(destination, state);
  return { state, owner };
}
function writeIfOwner(claimed, write) {
  if (!claimed) return Promise.resolve(false);
  const { state, owner } = claimed;
  const result = state.tail.then(async () => {
    if (state.owner !== owner) return false;
    await write();
    return true;
  });
  state.tail = result.catch(() => {});
  return result;
}

/**
 * Share only picks from the version currently shown by the presenter. A second call for the same
 * viewer returns the share already running, showing it in the new status if given.
 */
export function shareSelection({ feed, viewer, presenter, status }) {
  const running = shares.get(viewer);
  if (running) {
    running.show({ status });
    return running.handle;
  }
  let generation = feed.state.generation;
  let version = presenter.version;
  let model = presenter.model;
  let visibilityRevision = 0;
  let awaitingModel = false;
  let value = null;
  let room = null;
  let db = null;
  let disposed = false;
  let presenceOk = false;
  let dbOk = false;
  let availability;
  let copyStatus = '';
  let hint;
  const macos = /Mac|iPhone|iPad|iPod/.test(globalThis.navigator?.platform ?? '');
  const copyLabel = () => {
    const entries = viewer.bindings?.effectiveBindings;
    if (!entries) return `${macos ? 'Cmd' : 'Ctrl'} + C`;
    const binding = entries.find((entry) => entry.device === 'keyboard' &&
      entry.command.action === 'copySelection' && (entry.platform === undefined ||
        entry.platform === 'all' || entry.platform === (macos ? 'macos' : 'other')));
    if (!binding) return null;
    const keys = ['ctrl', 'meta', 'shift', 'alt'].filter(key => binding.modifiers?.[key] === true)
      .map(key => ({ ctrl: 'Ctrl', meta: 'Cmd', shift: 'Shift', alt: 'Alt' })[key]);
    return [...keys, binding.key === ' ' ? 'Space' : binding.key?.toUpperCase()].join(' + ');
  };
  let revision = 0;
  let presencePending;
  let presenceWriting = false;
  let timer;
  let pending;
  let writing = false;
  let saved;
  let inFlight;
  let unsupported = 0;
  let omitted = 0;
  let postPending;
  let postTimer;
  let posting = false;
  let lastPost = 0;
  const stale = new Set();
  const postURL = feed.host === 'local' ? feed.url('event') : feed.host === 'site' ? '/api/selection' : null;
  const dbClaim = claim(globalThis.claude?.use ? 'artifact:selection' : null);
  const postClaim = claim(postURL && `post:${postURL}`);
  async function drainPost() {
    if (posting || postPending === undefined || (disposed && postPending !== null)) return;
    if (feed.host === 'site' && feed.status?.kind !== 'live') { postPending = undefined; return; }
    const delay = disposed ? 0 : Math.max(0, 250 - (Date.now() - lastPost));
    if (delay) { postTimer = setTimeout(() => void drainPost(), delay); return; }
    posting = true;
    const next = postPending;
    postPending = undefined;
    lastPost = Date.now();
    try {
      await writeIfOwner(postClaim, () => fetch(postURL, { method: 'POST', headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(feed.host === 'local' ? { action: 'selection', value: next } : next) }));
    } catch { /* Copy remains available when posting fails. */ }
    posting = false;
    if (postPending !== undefined) void drainPost();
  }
  function post(next) {
    if (!postURL || (feed.host === 'site' && feed.status?.kind !== 'live')) return;
    postPending = next;
    void drainPost();
  }

  const label = () => {
    const list = value?.groups.flatMap((group) => group.faces) ?? [];
    const faces = list.filter((item) => item.id?.startsWith('Face')).length;
    if (!list.length) {
      const count = value?.groups.reduce((total, group) => total + group.references.length, 0) ?? 0;
      return `${count} ${count === 1 ? 'reference' : 'references'} on the model`;
    }
    return faces && faces === list.length && list.every((item) => item.part === list[0].part)
      ? `${faces} ${faces === 1 ? 'face' : 'faces'} on ${list[0].part}`
      : `${list.length} selected on ${list[0]?.part ?? 'the model'}`;
  };
  function display() {
    const keys = value ? copyLabel() : null;
    if (keys && !hint) hint = viewer.addHint?.({ keys, text: 'Copy selection', highlight: true });
    if (keys && hint) hint.set?.({ keys });
    if (!keys) { hint?.remove(); hint = undefined; }
    if (sendButton) sendButton.hidden = !value || availability !== 'available_if_opened' || !presenceOk;
    if (!status) return;
    const counts = [(value?.omitted ?? omitted) && `${value?.omitted ?? omitted} omitted`,
      (value?.unsupported ?? unsupported) && `${value?.unsupported ?? unsupported} unsupported`].filter(Boolean);
    const detail = counts.length ? ` (${counts.join(', ')})` : '';
    status.textContent = value
      ? `${label()}: ${room && presenceOk ? 'included with your next chat message' :
        !room ? 'copy and paste into chat' : dbOk ? 'saved for Claude Code' :
          'Selection not shared'}${detail}${copyStatus}`
      : `Selection not shared${detail}`;
  }
  async function drain() {
    if (writing || !db) return;
    writing = true;
    while (pending !== undefined) {
      const next = pending;
      pending = undefined;
      inFlight = next;
      try {
        const written = await writeIfOwner(dbClaim, () => next === null
          ? db.doc(PATH).delete() : db.doc(PATH).set({ golf_selection: next }));
        if (written) {
          saved = next;
          dbOk = next !== null && next === value;
        }
      } catch {
        dbOk = false;
      }
      if (!disposed) display();
    }
    inFlight = undefined;
    writing = false;
  }
  function schedule(next, immediate = false) {
    if (!db) return;
    clearTimeout(timer);
    if (next === null || JSON.stringify(next) !== JSON.stringify(saved) ||
        (writing && JSON.stringify(next) !== JSON.stringify(inFlight))) {
      pending = next;
      if (immediate) void drain();
      else timer = setTimeout(() => void drain(), 150);
    }
  }
  async function drainPresence() {
    if (presenceWriting || !room) return;
    presenceWriting = true;
    while (presencePending !== undefined) {
      const next = presencePending;
      const current = revision;
      presencePending = undefined;
      try {
        await room.presence({ golf_selection: next });
        if (current === revision && !disposed) { presenceOk = next !== null; display(); }
      } catch {
        if (current === revision && !disposed) { presenceOk = false; display(); }
      }
    }
    presenceWriting = false;
  }
  function publish(next, immediate = false) {
    ++revision;
    value = next;
    copyStatus = '';
    presenceOk = false;
    dbOk = next !== null && saved === next;
    display();
    presencePending = next;
    void drainPresence();
    schedule(next, immediate);
    post(next);
  }
  function clear() {
    clearTimeout(timer);
    pending = undefined;
    unsupported = 0;
    omitted = 0;
    publish(null, true);
  }
  function refresh(immediate = false) {
    const next = awaitingModel ? null : record(viewer, feed, presenter, undefined, stale);
    unsupported = next?.unsupported ?? (viewer.selectionGroups ?? [{ selection: viewer.selection ?? [] }])
      .reduce((count, group) => count + entries(group.selection, presenter).unsupported, 0);
    omitted = next?.omitted ?? 0;
    if (JSON.stringify({ ...next, at: 0 }) !== JSON.stringify({ ...value, at: 0 })) publish(next, immediate);
    else display();
  }
  function faceKey(colour, face) {
    return JSON.stringify([colour, face.artifact, face.occurrence, face.part, face.instance, face.id]);
  }
  function dropStale(all = false) {
    for (const group of value?.groups ?? []) {
      for (const face of group.faces) {
        if (all || (face.artifact && presenter.current && presenter.current(face.artifact) !== face.fingerprint))
          stale.add(faceKey(group.colour, face));
      }
    }
  }
  function check() {
    if (disposed) return;
    if (generation !== feed.state.generation || version !== presenter.version ||
        model !== presenter.model) {
      const changedGeneration = generation !== feed.state.generation;
      if (changedGeneration) {
        dropStale(true);
        awaitingModel = version === presenter.version && model === presenter.model;
      } else if (awaitingModel && (version !== presenter.version || model !== presenter.model)) {
        awaitingModel = false;
      }
      generation = feed.state.generation;
      version = presenter.version;
      model = presenter.model;
      dropStale();
      refresh(true);
    } else if (presenter.current && value?.groups.some((group) => group.faces.some((item) => item.artifact &&
        presenter.current(item.artifact) !== item.fingerprint))) {
      dropStale();
      refresh(true);
    }
  }
  let sendButton;
  const stop = feed.subscribe((_feed, change) => {
    check();
    if (change?.type === 'error') clear();
    if (change?.type === 'status' && feed.host === 'site' && feed.status?.kind === 'live')
      post(value);
  });
  const stopSelection = viewer.on('selectionchange', () => { check(); refresh(); });
  const stopPick = viewer.on('pick', ({ hits }) => {
    check();
    for (const hit of hits) {
      if (!hit.id?.startsWith('Face')) continue;
      const source = (viewer.models ?? []).find((item) => item.name === hit.model);
      let instance;
      source?.traverse?.((item) => { if (item.path === hit.instance && item.part) instance = item; });
      if (!instance) continue;
      for (const face of entries([{ instance, ids: [hit.id] }], presenter).found)
        stale.delete(faceKey(viewer.selectionGroup ?? 'orange', face));
    }
  });
  const stopReferences = viewer.on('referencechange', () => { check(); refresh(); });
  const stopVisibility = viewer.on('modelvisibilitychange', ({ revision: next }) => {
    if (next > visibilityRevision) { visibilityRevision = next; check(); refresh(); }
  });
  const stopChange = viewer.on('change', () => check());
  const stopError = viewer.on('error', () => clear());
  const watch = setInterval(check, 100);
  const copy = async () => {
    if (!value) return;
    try {
      await navigator.clipboard.writeText(copyLine(value));
      copyStatus = '; copied to clipboard';
    } catch { copyStatus = '; could not copy selection'; }
    if (!disposed) display();
  };
  const stopCopy = viewer.onAction?.('copySelection', () => {
    if (!value || disposed) return false;
    // Start the chat attachment during the key press, before an await.
    const attachment = room && availability === 'available' && selectionAttachment(value, label());
    if (attachment) {
      room.sendToClaudeSession(attachment).then(() => {
        copyStatus = '; added to your chat';
        if (!disposed) display();
      }, () => { void copy(); });
    } else void copy();
    return true;
  });
  const shareOwner = { viewer, status };
  if (!liveShares.size) {
    globalThis.document?.addEventListener('keydown', pageCopy);
    globalThis.document?.addEventListener('focusin', pageOwner);
    globalThis.document?.addEventListener('pointerdown', pageOwner);
  }
  liveShares.add(shareOwner);
  activeShare = shareOwner;
  const send = async () => {
    if (!value || availability !== 'available_if_opened' || !presenceOk) return;
    try { await room.sendToClaudeSession({ label: label() }); } catch { display(); }
  };
  function addSendButton() {
    if (sendButton || !status?.parentNode || !room) return;
    sendButton = status.ownerDocument.createElement('button');
    sendButton.type = 'button';
    sendButton.textContent = 'Open in Claude';
    status.after(sendButton);
    sendButton.addEventListener('click', send);
    display();
  };
  display();
  const show = (elements) => {
    if (elements.status) status = elements.status;
    if (room && !disposed && elements.status) {
      void room.canSendToClaudeSession().then((next) => {
        availability = next;
        if (!disposed) { addSendButton(); display(); }
      }, () => {});
    }
    display();
  };
  if (globalThis.claude?.use) {
    void (async () => {
      try {
        room = await globalThis.claude.use('room');
        if (room) {
          // A close during capability acquisition must still remove the old presence.
          if (presencePending === undefined) presencePending = value;
          void drainPresence();
          if (!disposed) availability = await room.canSendToClaudeSession();
        }
      } catch { presenceOk = false; }
      if (!disposed) { addSendButton(); display(); }
    })();
    void (async () => {
      try {
        const user = await globalThis.claude.use('user');
        if ((await user?.isOwner()) === true) db = await globalThis.claude.use('db');
        if (db) schedule(disposed ? null : value, true);
      } catch { dbOk = false; }
      if (!disposed) display();
    })();
  }
  const handle = {
    clear,
    dispose() {
      if (disposed) return;
      if (shares.get(viewer)?.handle === handle) shares.delete(viewer);
      stop(); stopSelection(); stopPick(); stopReferences?.(); stopVisibility(); stopChange(); stopError();
      clearInterval(watch);
      clearTimeout(postTimer);
      postPending = undefined;
      stopCopy?.();
      liveShares.delete(shareOwner);
      if (activeShare === shareOwner) activeShare = liveShares.values().next().value ?? null;
      if (!liveShares.size) {
        globalThis.document?.removeEventListener('keydown', pageCopy);
        globalThis.document?.removeEventListener('focusin', pageOwner);
        globalThis.document?.removeEventListener('pointerdown', pageOwner);
      }
      hint?.remove();
      sendButton?.removeEventListener('click', send);
      sendButton?.remove();
      clear();
      disposed = true;
      clearTimeout(postTimer);
      void drainPost();
    },
  };
  shares.set(viewer, { handle, show: (elements) => { show(elements); shareOwner.status = elements.status ?? shareOwner.status; } });
  return handle;
}

/** Record model visibility in the artifact owner’s runtime document. */
export function runtimeAcknowledgement(feed) {
  const db = feed.host === 'artifact' && globalThis.claude?.use ? globalThis.claude.use('db') : null;
  // Each result is tied to the generation and the version actually presented.
  let acknowledged = null;
  let failed = null;
  let writing = false;
  let desired = null;
  const noPermission = (error) =>
    /permission.denied|permission denied|no write permission|forbidden|unauthorized/i.test(
      `${error?.code ?? ''} ${error?.message ?? error}`,
    );
  const same = (a, b) => a?.generation === b?.generation && a?.version === b?.version &&
    a?.catalog === b?.catalog && JSON.stringify(a?.models) === JSON.stringify(b?.models);
  async function bounded(promise) {
    let timer;
    try {
      return await Promise.race([
        promise,
        new Promise((_, reject) => {
          timer = setTimeout(() => reject(new Error('Stage acknowledgement timed out')), 2000);
        }),
      ]);
    } finally {
      clearTimeout(timer);
    }
  }
  function acknowledge(version, catalog, models, expectedCount) {
    if (!db) return;
    desired = { generation: feed.state.generation ?? null, version, catalog, models, expectedCount };
    if (writing || same(acknowledged, desired) || same(failed, desired)) return;
    void writeResult();
  }
  async function writeResult() {
    writing = true;
    const result = desired;
    try {
      for (let attempt = 0; attempt < 3; attempt++) {
        if (!same(result, desired)) break;
        try {
          const database = await bounded(db);
          if (!database) throw new Error('No write permission');
          if (!same(result, desired)) break;
          const count = result.models ? Object.keys(result.models).length : null;
          const loaded = count === null ? result.version != null : count > 0;
          const partial = count !== null && count < result.expectedCount;
          await bounded(
            database.doc('golf_context/runtime').set({
              golf_runtime: {
                loaded,
                status: partial ? 'partial' : loaded ? 'model_shown' : 'ready_no_model',
                at: Date.now(),
                generation: result.generation,
                ...(result.catalog ? { catalog_id: result.catalog, models: result.models } : { version: result.version }),
              },
            }),
          );
          acknowledged = result;
          break;
        } catch (error) {
          if (noPermission(error)) {
            failed = result;
            console.warn('Stage acknowledgement: no write permission', error);
            break;
          }
          if (attempt === 2) {
            failed = result;
            console.error('Stage acknowledgement write failed', error);
          } else await new Promise((resolve) => setTimeout(resolve, 150 * 2 ** attempt));
        }
      }
    } finally {
      writing = false;
      if (!same(result, desired) && !same(acknowledged, desired) && !same(failed, desired))
        void writeResult();
    }
  }
  return acknowledge;
}
