// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

const bytes = (value) => new TextEncoder().encode(JSON.stringify(value)).length;
const PATH = 'golf_context/selection';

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
      for (const id of pick.ids) add(pick.instance, id);
    } else if (typeof pick.faces === 'function') {
      add(pick);
    } else if (typeof pick.traverse === 'function') {
      pick.traverse((node) => { if (typeof node.faces === 'function') add(node); });
    } else {
      unsupported++;
    }
  }
  return { found, unsupported };
}

function record(picks, feed, presenter) {
  const { found, unsupported } = entries(picks, presenter);
  const selection = [];
  const seen = new Set();
  let omitted = 0;
  const base = { generation: feed.state.generation, ...(presenter.identify ? {} : { version: presenter.version }),
    at: Date.now(), selection, omitted: 0, unsupported };
  if (!presenter.identify && (typeof base.generation !== 'string' ||
      !Number.isSafeInteger(base.version))) return null;
  if (base.generation != null && bytes(base.generation) > 1023) return null;
  for (const entry of found) {
    const key = JSON.stringify(entry);
    if (seen.has(key)) continue;
    seen.add(key);
    const candidate = [...selection, entry];
    // Reserve room for the final omitted count (including all remaining picks).
    if (selection.length === 64 || bytes({ ...base, selection: candidate, omitted: found.length }) > 3072) {
      omitted++;
    } else {
      selection.push(entry);
    }
  }
  return selection.length || unsupported || omitted ? { ...base, omitted } : null;
}

function copyLine(value) {
  if (value.selection.some((item) => item.artifact)) return JSON.stringify({ golf_selection: value });
  return `golf selection ${value.generation} v${value.version}: ${value.selection.map(
    (item) => `${item.instance ?? item.part}${item.instance ? ` (${item.part})` : ''}${item.id ? ` ${item.id}` : ''}`,
  ).join(', ')}${value.omitted ? `; ${value.omitted} omitted` : ''}${
    value.unsupported ? `; ${value.unsupported} unsupported` : ''}`;
}

// One share for each viewer: `loadViewer` starts it, and a page's own call adds its status and
// button to it rather than starting a second writer of the same record.
const shares = new WeakMap();

/**
 * Share only picks from the version currently shown by the presenter. A second call for the same
 * viewer returns the share already running, showing it in the new status and button if given.
 */
export function shareSelection({ feed, viewer, presenter, status, button }) {
  const running = shares.get(viewer);
  if (running) {
    running.show({ status, button });
    return running.handle;
  }
  let generation = feed.state.generation;
  let version = presenter.version;
  let model = presenter.model;
  let value = null;
  let room = null;
  let db = null;
  let disposed = false;
  let presenceOk = false;
  let dbOk = false;
  let availability;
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

  const label = () => {
    const list = value?.selection ?? [];
    const faces = list.filter((item) => item.id?.startsWith('Face')).length;
    return faces && faces === list.length && list.every((item) => item.part === list[0].part)
      ? `${faces} ${faces === 1 ? 'face' : 'faces'} on ${list[0].part}`
      : `${list.length} selected on ${list[0]?.part ?? 'the model'}`;
  };
  function display() {
    if (button) {
      button.hidden = !value?.selection.length || (room &&
        (availability !== 'available_if_opened' || !presenceOk));
      button.textContent = room ? 'Open in Claude' : 'Copy selection';
    }
    if (!status) return;
    const counts = [(value?.omitted ?? omitted) && `${value?.omitted ?? omitted} omitted`,
      (value?.unsupported ?? unsupported) && `${value?.unsupported ?? unsupported} unsupported`].filter(Boolean);
    const detail = counts.length ? ` (${counts.join(', ')})` : '';
    status.textContent = value?.selection.length
      ? `${label()}: ${room && presenceOk ? 'included with your next chat message' :
        !room ? 'copy and paste into chat' : dbOk ? 'saved for Claude Code' :
          'Selection not shared'}${detail}`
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
        if (next === null) await db.doc(PATH).delete();
        else await db.doc(PATH).set({ golf_selection: next });
        saved = next;
        dbOk = next !== null && next === value;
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
    presenceOk = false;
    dbOk = next !== null && saved === next;
    display();
    presencePending = next;
    void drainPresence();
    schedule(next, immediate);
  }
  function clear() {
    clearTimeout(timer);
    pending = undefined;
    unsupported = 0;
    omitted = 0;
    publish(null, true);
  }
  function check() {
    if (disposed) return;
    if (generation !== feed.state.generation || version !== presenter.version ||
        model !== presenter.model) {
      generation = feed.state.generation;
      version = presenter.version;
      model = presenter.model;
      clear();
    } else if (presenter.current && value) {
      const selection = value.selection.filter((item) => presenter.current(item.artifact) === item.fingerprint);
      if (selection.length !== value.selection.length) {
        publish(selection.length ? { ...value, at: Date.now(), selection } : null, true);
      }
    }
  }
  const stop = feed.subscribe((_feed, change) => {
    check();
    if (change?.type === 'error') clear();
  });
  const stopSelection = viewer.on('selectionchange', () => {
    check();
    const next = record(viewer.selection, feed, presenter);
    unsupported = next?.unsupported ?? 0;
    omitted = next?.omitted ?? 0;
    const shared = next?.selection.length ? next : null;
    if (JSON.stringify({ ...shared, at: 0 }) !== JSON.stringify({ ...value, at: 0 })) publish(shared);
    else display();
  });
  const stopChange = viewer.on('change', () => check());
  const stopError = viewer.on('error', () => clear());
  const watch = setInterval(check, 100);
  const click = async () => {
    if (!value?.selection.length) return;
    if (room) {
      if (availability !== 'available_if_opened' || !presenceOk) return;
      try { await room.sendToClaudeSession({ label: label() }); } catch { display(); }
    } else {
      try { await navigator.clipboard.writeText(copyLine(value)); } catch { display(); }
    }
  };
  button?.addEventListener('click', click);
  display();
  const show = (elements) => {
    if (elements.status) status = elements.status;
    if (elements.button && elements.button !== button) {
      button?.removeEventListener('click', click);
      button = elements.button;
      button.addEventListener('click', click);
      if (room && !disposed) {
        void room.canSendToClaudeSession().then((next) => {
          availability = next;
          if (!disposed) display();
        }, () => {});
      }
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
          if (!disposed && button) availability = await room.canSendToClaudeSession();
        }
      } catch { presenceOk = false; }
      if (!disposed) display();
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
      stop(); stopSelection(); stopChange(); stopError();
      clearInterval(watch);
      button?.removeEventListener('click', click);
      clear();
      disposed = true;
    },
  };
  shares.set(viewer, { handle, show });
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
