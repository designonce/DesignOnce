// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The same progress records and model files on the local server, a Site and an artifact.
const digestPattern = /^[a-f0-9]{64}$/;
// The types below follow golf_live's Activity records and its live state.
/**
 * @typedef {object} Activity A command golf ran.
 * @property {number} id
 * @property {string} tool
 * @property {number} started
 * @property {number | null} finished
 * @property {string | null} [phase] The step running now; null once it finishes.
 * @property {string | null} [about] The script's docstring, shown with the run.
 * @property {unknown} arguments
 * @property {unknown} result
 * @property {boolean} error
 * @property {object} presentation
 * @property {Array<{ target: string, state: string }>} [targets] A running build's targets, in
 *   build order.
 */
/**
 * @typedef {object} FeedState
 * @property {Record<string, unknown>[]} [exploration]
 * @property {Record<string, unknown>} [pose]
 * @property {Activity[]} activities
 * @property {Map<string, { value: unknown, version?: number }>} posts Keyed by name, or name:version.
 * @property {number} progress_id
 * @property {string | undefined} generation
 * @property {boolean} [viewer_connected]
 * @property {unknown} [agent]
 * @property {Record<string, string>} [project_files] Each project file's SHA-256, by path.
 * @property {number[]} [unavailable_models]
 * @property {Record<string, unknown>[]} [part_diffs]
 * @property {Record<string, unknown>[]} [part_diffs_done]
 */
/**
 * @typedef {object} FeedChange What a feed's listeners hear: a record's type, or a change of the feed's own.
 * @property {string} type
 * @property {Record<string, unknown>} [data]
 * @property {string} [source]
 * @property {unknown} [error]
 */

/** @returns {FeedState} */
const empty = () => ({
  activities: [],
  posts: new Map(),
  progress_id: 0,
  generation: undefined,
});
const postKey = (name, version) => (version == null ? name : `${name}:${version}`);
const copy = (value) => JSON.parse(JSON.stringify(value));
const sha256Of = async (bytes) =>
  Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256', bytes)))
    .map((byte) => byte.toString(16).padStart(2, '0'))
    .join('');
const checked = async (bytes, entry, label) => {
  if (bytes.length !== entry.bytes) throw new Error(`${label} size does not match.`);
  if ((await sha256Of(bytes)) !== entry.sha256) throw new Error(`${label} SHA-256 does not match.`);
  return bytes;
};

/** Whether `data` is a `part_shown` record's data the page can show. */
const isPartShown = (data) =>
  typeof data?.target === 'string' &&
  typeof data.part === 'string' &&
  Number.isSafeInteger(data.activity);

const PART_DIFF_CHANGES = new Set(['moved', 'changed', 'new', 'removed', 'failed']);
const MAX_PART_DIFF_USES = 4096;
const MAX_PART_DIFF_PLACEMENTS = 256;
const MAX_PART_DIFF_FILES = 512;

const isMatrix = (value) =>
  Array.isArray(value) && value.length === 16 && value.every(Number.isFinite);

const isPartDiffUses = (value) =>
  Array.isArray(value) &&
  value.length <= MAX_PART_DIFF_USES &&
  value.every(
    (pair) =>
      Array.isArray(pair) &&
      pair.length === 2 &&
      Number.isSafeInteger(pair[0]) &&
      pair[0] >= 0 &&
      Number.isSafeInteger(pair[1]) &&
      pair[1] >= 0,
  );

const isPartDiffFiles = (value) =>
  Array.isArray(value) &&
  value.length > 0 &&
  value.length <= MAX_PART_DIFF_FILES &&
  value.every(
    (pair) =>
      Array.isArray(pair) &&
      pair.length === 2 &&
      typeof pair[0] === 'string' &&
      digestPattern.test(pair[0]) &&
      Number.isSafeInteger(pair[1]) &&
      pair[1] >= 0,
  );

/** Whether `data` is a `part_diff` record's data the page can draw. */
const isPartDiff = (data) => {
  if (
    !data ||
    typeof data !== 'object' ||
    typeof data.target !== 'string' ||
    !data.target.length ||
    !Number.isSafeInteger(data.activity) ||
    data.activity < 0 ||
    typeof data.fingerprint !== 'string' ||
    !digestPattern.test(data.fingerprint) ||
    !PART_DIFF_CHANGES.has(data.change)
  )
    return false;
  if (data.old !== undefined && (typeof data.old !== 'string' || !digestPattern.test(data.old)))
    return false;
  if (data.new !== undefined && (typeof data.new !== 'string' || !digestPattern.test(data.new)))
    return false;
  if (data.change === 'new' && (data.old !== undefined || data.new === undefined)) return false;
  if (data.change === 'removed' && (data.old === undefined || data.new !== undefined)) return false;
  if (
    (data.change === 'moved' || data.change === 'changed') &&
    (data.old === undefined || data.new === undefined)
  )
    return false;
  if (data.uses !== undefined && !isPartDiffUses(data.uses)) return false;
  if (
    data.placements !== undefined &&
    (!Array.isArray(data.placements) ||
      data.placements.length > MAX_PART_DIFF_PLACEMENTS ||
      !data.placements.every(isMatrix))
  )
    return false;
  if (
    data.more !== undefined &&
    (data.placements === undefined || !Number.isSafeInteger(data.more) || data.more < 1)
  )
    return false;
  if (data.blob !== undefined || data.files !== undefined) {
    if (
      typeof data.blob !== 'string' ||
      !digestPattern.test(data.blob) ||
      !isPartDiffFiles(data.files) ||
      !data.files.some((pair) => pair[0] === data.blob)
    )
      return false;
  }
  return true;
};

/** Whether `data` is a `part_diff_done` record's data. */
const isPartDiffDone = (data) =>
  Boolean(data) &&
  typeof data === 'object' &&
  typeof data.target === 'string' &&
  data.target.length > 0 &&
  Number.isSafeInteger(data.activity) &&
  data.activity >= 0 &&
  typeof data.fingerprint === 'string' &&
  digestPattern.test(data.fingerprint) &&
  typeof data.cut === 'boolean';

const partDiffHasNewer = (state, target, run) =>
  (state.part_diffs ?? []).some((item) => item.target === target && item.activity > run) ||
  (state.part_diffs_done ?? []).some((item) => item.target === target && item.activity > run);

const dropOlderPartDiffs = (state, target, run) => {
  if (state.part_diffs)
    state.part_diffs = state.part_diffs.filter(
      (item) => item.target !== target || item.activity >= run,
    );
  if (state.part_diffs_done)
    state.part_diffs_done = state.part_diffs_done.filter(
      (item) => item.target !== target || item.activity >= run,
    );
};

const clearBuiltTargets = (state, run, targets, artifact) => {
  const names = new Set();
  for (const entry of targets ?? []) {
    if (
      typeof entry?.target === 'string' &&
      (entry.state === 'building' || entry.state === 'built' || entry.state === 'failed')
    )
      names.add(entry.target);
  }
  if (typeof artifact === 'string') names.add(artifact);
  for (const target of names) dropOlderPartDiffs(state, target, run);
};

/** Whether `data` is a `model_state` record's data. */
const isModelState = (data) => typeof data?.model === 'string' && typeof data.state === 'string';

function snapshot(data, generation) {
  const state = { ...empty(), ...copy(data), generation: generation ?? data.generation };
  // The local server gives the latest part each running build or analysis showed.
  if (Array.isArray(data.parts_shown)) state.parts_shown = state.parts_shown.filter(isPartShown);
  else delete state.parts_shown;
  // The local server and a Site's snapshot give the latest state of each model not current.
  if (Array.isArray(data.model_states))
    state.model_states = state.model_states.filter(
      (item) => isModelState(item) && item.state !== 'current',
    );
  else delete state.model_states;
  // The local server, artifact checkpoint and Site snapshot give what golf live found each part of
  // each target's latest run changed and which targets finished comparing.
  if (Array.isArray(data.part_diffs)) state.part_diffs = data.part_diffs.filter(isPartDiff);
  else delete state.part_diffs;
  if (Array.isArray(data.part_diffs_done))
    state.part_diffs_done = data.part_diffs_done.filter(
      (item) => isPartDiffDone(item) && item.cut !== true,
    );
  else delete state.part_diffs_done;
  delete state.part_changes;
  state.posts = new Map();
  const posts = data.posts;
  if (Array.isArray(posts)) {
    for (const post of posts) applyPost(state, post);
  } else if (posts && typeof posts === 'object') {
    for (const [key, post] of Object.entries(posts)) state.posts.set(key, post);
  }
  return state;
}
function applyPost(state, data) {
  if (typeof data?.name !== 'string') return;
  const key = postKey(data.name, data.version);
  if (data.cleared === true) state.posts.delete(key);
  else
    state.posts.set(key, {
      value: data.value,
      ...(data.version == null ? {} : { version: data.version }),
    });
}
function apply(state, type, data) {
  const activity = (id) => state.activities.find((item) => item.id === id);
  switch (type) {
    case 'state_changed': {
      const next = snapshot(data, state.generation);
      Object.assign(state, next);
      state.pose = next.pose;
      state.exploration = [...(next.exploration ?? [])];
      break;
    }
    case 'activity_started':
    case 'activity_updated':
    case 'activity_finished': {
      const item = data.activity;
      if (!Number.isSafeInteger(item?.id)) return false;
      const index = state.activities.findIndex((old) => old.id === item.id);
      const next = item.finished ? { ...item, phase: null } : item;
      if (index < 0) state.activities.push(next);
      else state.activities[index] = next;
      if (item.finished) {
        const other = (shown) => shown.activity !== item.id;
        if (state.parts_shown) state.parts_shown = state.parts_shown.filter(other);
        if (state.queries) state.queries = state.queries.filter(other);
      }
      if (item.tool === 'build' || item.tool === 'analyse')
        clearBuiltTargets(state, item.id, item.targets, item.result?.artifact);
      break;
    }
    case 'activity_phase': {
      const item = activity(data.activity);
      if (!item) return false;
      if (!item.finished) item.phase = data.phase;
      break;
    }
    case 'activity_targets': {
      // Only the targets that changed; each replaces the one of the same name.
      const item = activity(data.activity);
      if (!item || !Array.isArray(data.targets)) return false;
      clearBuiltTargets(state, data.activity, data.targets, undefined);
      if (item.finished) break;
      item.targets ??= [];
      for (const target of data.targets) {
        const index = item.targets.findIndex((old) => old.target === target.target);
        if (index < 0) item.targets.push(target);
        else item.targets[index] = target;
      }
      break;
    }
    case 'exploration_history':
      if (!Array.isArray(data.exploration)) return false;
      state.exploration = [...data.exploration];
      break;
    case 'exploration': {
      state.exploration ??= [];
      const history = state.exploration;
      if (!history.some((event) => event.id === data.id)) history.push(data);
      while (history.length > 64) history.shift();
      break;
    }
    case 'content_posted':
      applyPost(state, data);
      break;
    case 'viewer_status':
      state.viewer_connected = data.viewer_connected;
      break;
    case 'part_shown': {
      // The latest of each part a build or analysis made while it runs. A later record for the same
      // part, or one that names it in `replaces`, replaces the earlier; the run's activity_finished
      // drops them all.
      if (!isPartShown(data)) return false;
      state.parts_shown ??= [];
      state.parts_shown = state.parts_shown.filter(
        (item) =>
          !(
            item.activity === data.activity &&
            item.target === data.target &&
            (item.part === data.part || item.part === data.replaces)
          ),
      );
      state.parts_shown.push(data);
      break;
    }
    case 'query': {
      // The latest geometry query of each running build or analysis; the run's activity_finished
      // drops it.
      if (
        typeof data.target !== 'string' ||
        !Number.isSafeInteger(data.activity) ||
        !Array.isArray(data.faces)
      )
        return false;
      state.queries ??= [];
      state.queries = state.queries.filter((item) => item.activity !== data.activity);
      state.queries.push(data);
      break;
    }
    case 'part_diff': {
      // What golf live found each part of a target's latest run changed: a record of a later run
      // of the target replaces those of earlier runs, and within a run the key is
      // (target, change, old, new).
      if (!isPartDiff(data)) return false;
      if (partDiffHasNewer(state, data.target, data.activity)) break;
      dropOlderPartDiffs(state, data.target, data.activity);
      const oldSha = data.old ?? null;
      const newSha = data.new ?? null;
      state.part_diffs = (state.part_diffs ?? []).filter(
        (item) =>
          !(
            item.target === data.target &&
            item.change === data.change &&
            (item.old ?? null) === oldSha &&
            (item.new ?? null) === newSha
          ),
      );
      state.part_diffs.push(data);
      break;
    }
    case 'part_diff_done': {
      // Comparison finished for a target. Events with `cut: true` (cancelled by a newer build)
      // are never kept as done state.
      if (!isPartDiffDone(data)) return false;
      if (data.cut === true) break;
      if (partDiffHasNewer(state, data.target, data.activity)) break;
      dropOlderPartDiffs(state, data.target, data.activity);
      state.part_diffs_done = (state.part_diffs_done ?? []).filter(
        (item) => item.target !== data.target,
      );
      state.part_diffs_done.push(data);
      break;
    }
    case 'model_state': {
      // The latest state of each saved model that is not current (golf-live watches the files
      // its build read); a current one is dropped.
      if (!isModelState(data)) return false;
      state.model_states = (state.model_states ?? []).filter((item) => item.model !== data.model);
      if (data.state !== 'current') state.model_states.push(data);
      break;
    }
    case 'validation_result':
    case 'warning':
    case 'failure':
      break;
    default:
      break; // A newer record type still occupies its progress id.
  }
  return true;
}

/**
 * Where golf-live's local server gives the transfer file of a part a running build showed, by the
 * SHA-256 of its bytes, relative to the page: its store of posted files.
 */
export const partBlobPath = (sha256) => `files/${sha256}`;

async function jsonIfOk(url) {
  try {
    const response = await fetch(url, { headers: { Accept: 'application/json' } });
    if (
      !response.ok ||
      (response.headers?.get?.('content-type') &&
        !response.headers.get('content-type').includes('json'))
    )
      return null;
    return await response.json();
  } catch {
    return null;
  }
}
async function siteAsset(url, expectedDigest, signal, progress) {
  let response;
  try {
    response = await fetch(url, { signal });
  } catch (error) {
    throw new UnavailableSiteAsset(error.message, { cause: error });
  }
  if (!response.ok) {
    const message = `Model asset ${url} returned HTTP ${response.status}.`;
    if ([404, 408, 425, 429].includes(response.status) || response.status >= 500)
      throw new UnavailableSiteAsset(message);
    throw new Error(message);
  }
  let bytes;
  try {
    bytes = new Uint8Array(await response.arrayBuffer());
  } catch (error) {
    throw new UnavailableSiteAsset(error.message, { cause: error });
  }
  if (expectedDigest) {
    const actual = Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256', bytes)))
      .map((byte) => byte.toString(16).padStart(2, '0'))
      .join('');
    if (actual !== expectedDigest) throw new Error('Model asset SHA-256 does not match.');
  }
  if (signal?.aborted) throw new Error('Geometry load cancelled');
  progress?.();
  return bytes;
}
export class UnavailableSiteAsset extends Error {}

async function artifactAsset(entry, label = 'Model', signal, progress) {
  if (!entry)
    throw new Error(
      `This ${label.toLowerCase()} is not available: its blob registration is missing.`,
    );
  if (!digestPattern.test(entry.sha256) || !Number.isSafeInteger(entry.bytes) || entry.bytes < 0)
    throw new Error(
      `This ${label.toLowerCase()} is not available: its asset has no valid checksum.`,
    );
  if (entry.pieces !== undefined || entry.assets !== undefined) {
    if (
      !Array.isArray(entry.pieces) ||
      !Array.isArray(entry.assets) ||
      !entry.pieces.length ||
      entry.pieces.length !== entry.assets.length
    )
      throw new Error(`${label} piece is missing.`);
    const chunks = [];
    for (let i = 0; i < entry.pieces.length; i++) {
      const piece = entry.pieces[i];
      if (
        !piece ||
        !digestPattern.test(piece.sha256) ||
        !Number.isSafeInteger(piece.bytes) ||
        piece.bytes < 0
      )
        throw new Error(`${label} piece ${i + 1} has no valid checksum.`);
      if (signal?.aborted) throw new Error('Geometry load cancelled');
      chunks.push(await artifactPiece(entry.assets[i], piece, `${label} piece ${i + 1}`, signal));
      if (signal?.aborted) throw new Error('Geometry load cancelled');
      progress?.();
    }
    const bytes = new Uint8Array(chunks.reduce((size, chunk) => size + chunk.length, 0));
    let offset = 0;
    for (const chunk of chunks) {
      bytes.set(chunk, offset);
      offset += chunk.length;
    }
    return checked(bytes, entry, `${label} asset`);
  }
  if (signal?.aborted) throw new Error('Geometry load cancelled');
  const bytes = await artifactPiece(entry.asset, entry, `${label} asset`, signal);
  if (signal?.aborted) throw new Error('Geometry load cancelled');
  progress?.();
  return bytes;
}

async function artifactPiece(asset, entry, label, signal) {
  if (typeof asset !== 'string' || !asset || asset.startsWith('@upload:'))
    throw new Error(`${label} is not available: its asset was not uploaded.`);
  const response = await fetch(`/_blob/${encodeURIComponent(asset)}`, { signal });
  if (response.status === 404) throw new Error(`${label} is missing (HTTP 404).`);
  if (!response.ok) throw new Error(`${label} returned HTTP ${response.status}.`);
  const binary = atob((await response.text()).replace(/\s/g, ''));
  return checked(
    Uint8Array.from(binary, (char) => char.charCodeAt(0)),
    entry,
    label,
  );
}

class Feed {
  constructor(host, base) {
    this.host = host;
    this.base = base;
    this.state = empty();
    /** @type {{ kind: string, missing: boolean, snapshotMadeAt?: number }} */
    this.status = { kind: 'connecting', missing: false };
    this.listeners = new Set();
    this.blobs = { models: new Map(), extras: new Map(), files: new Map(), project: new Map() };
    this.packs = new Map();
    this.partCache = new Map();
    this.packFetches = new Map();
    this.catalogIndexParts = new Map();
    this.fileLoads = new Set();
    this.closed = false;
    this.cursor = 0;
    this.docs = new Map();
    this.records = new Set();
    this.progress = 0;
    this.queue = Promise.resolve();
    this.clock = globalThis.__liveClock ?? {
      setTimeout: (callback, delay) => setTimeout(callback, delay),
      clearTimeout: (timer) => clearTimeout(timer),
    };
  }
  url(path) {
    return new URL(path, this.base).href;
  }
  /** @param {(feed: Feed, change: FeedChange) => void} listener */
  subscribe(listener) {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }
  /**
   * Tells the listeners of a change. While the feed catches up on records from before the page
   * opened, each change but `status` has `replay: true`, so pages show their outcome without
   * playing them again; the `status` change after it says the feed has caught up.
   */
  notify(change) {
    if (this.silent) return;
    const marked =
      this.replaying && change.type !== 'status' ? { ...change, replay: true } : change;
    for (const listener of this.listeners) listener(this, marked);
  }
  statusTo(kind, missing = this.status.missing, snapshotMadeAt = this.status.snapshotMadeAt) {
    if (this.closed) return;
    this.status = { kind, missing, ...(snapshotMadeAt == null ? {} : { snapshotMadeAt }) };
    this.notify({ type: 'status' });
  }
  register(data) {
    if (data.kind === 'project_geometry') {
      this.blobs.project.set(data.path, data);
      this.notify({ type: 'blob_registered', data });
      return;
    }
    if (data.kind === 'pack') {
      if (
        !digestPattern.test(data.sha256) ||
        !Number.isSafeInteger(data.bytes) ||
        data.bytes < 0 ||
        !Array.isArray(data.members)
      ) {
        return;
      }
      const existing = this.packs.get(data.sha256);
      const members = existing ? existing.members : new Map();
      const pack = { ...(existing ?? {}), ...data, members };
      for (const row of data.members) {
        if (
          !Array.isArray(row) ||
          row.length !== 3 ||
          !digestPattern.test(row[0]) ||
          !Number.isSafeInteger(row[1]) ||
          row[1] < 0 ||
          !Number.isSafeInteger(row[2]) ||
          row[2] < 0 ||
          row[1] + row[2] > data.bytes
        ) {
          continue;
        }
        const [sha256, offset, length] = row;
        members.set(sha256, { sha256, offset, length });
        this.blobs.files.set(sha256, {
          kind: 'pack_member',
          sha256,
          bytes: length,
          pack,
          offset,
          length,
        });
      }
      this.packs.set(data.sha256, pack);
      this.notify({ type: 'blob_registered', data });
      return;
    }
    const map =
      data.kind === 'model'
        ? this.blobs.models
        : data.kind === 'extras'
          ? this.blobs.extras
          : data.kind === 'file'
            ? this.blobs.files
            : null;
    const key =
      data.kind === 'model' ? data.version : data.kind === 'file' ? data.sha256 : data.result;
    if (map && key != null) {
      map.set(String(key), data);
      this.notify({ type: 'blob_registered', data });
    }
  }
  apply(record, progress) {
    if (record?.schema !== 1 || !record.data || typeof record.data !== 'object') return false;
    if (record.type === 'blob_registered') {
      this.register(record.data);
      return true;
    }
    if (record.type === 'record_omitted') {
      this.statusTo(this.status.kind, true);
      if (Number.isSafeInteger(progress)) this.progress = Math.max(this.progress, progress);
      return true;
    }
    if (record.type !== 'state_changed' && Number.isSafeInteger(progress)) {
      if (progress <= this.progress) return true;
      if (progress > this.progress + 1) this.statusTo(this.status.kind, true);
    }
    const { progress_id: _progress, blobs: _blobs, ...data } = record.data;
    if (!apply(this.state, record.type, data)) return false;
    if (record.type === 'state_changed') this.status.missing = data.truncated === true;
    // A checkpoint replaces progress state, not file assets registered in this generation.
    if (Number.isSafeInteger(progress)) this.progress = progress;
    this.state.progress_id = this.progress;
    this.notify({ type: record.type, data });
    return true;
  }
  cancelFileLoads() {
    for (const controller of this.fileLoads) controller.abort();
    this.fileLoads.clear();
    for (const state of this.packFetches.values()) {
      state.controller.abort(new Error('Geometry load cancelled'));
    }
    this.packFetches.clear();
    this.blobs.files.clear();
    this.packs.clear();
  }
  /** Records the part SHAs referenced by a loaded model index at `path`, for cache retention. */
  rememberIndexParts(path, shas) {
    if (typeof path !== 'string') return;
    this.catalogIndexParts.set(path, new Set(shas));
  }
  /**
   * Drops cached part bytes that are not in the current generation's `blobs.files`, not in an
   * index loaded earlier that is still in the catalog, and not listed in `keep` (SHAs used by a
   * model still shown).
   */
  prunePartCache(keep = [], catalog = null) {
    const retained = new Set(keep);
    for (const sha of this.blobs.files.keys()) retained.add(sha);
    for (const item of this.state.parts_shown ?? []) {
      if (digestPattern.test(item?.blob)) retained.add(item.blob);
    }
    for (const item of this.state.part_diffs ?? []) {
      if (digestPattern.test(item?.blob)) retained.add(item.blob);
      if (Array.isArray(item?.files)) {
        for (const pair of item.files) {
          if (Array.isArray(pair) && digestPattern.test(pair[0])) retained.add(pair[0]);
        }
      }
    }
    const catalogPaths = new Set();
    // The local page and a saved Site read their catalog themselves and pass it; on an artifact
    // and a live Site the catalog is in the feed state.
    const activeCatalog = catalog ?? this.state.catalog;
    if (activeCatalog) {
      for (const model of Object.values(activeCatalog.models ?? {})) {
        if (typeof model?.geometry === 'string') catalogPaths.add(model.geometry);
      }
      for (const report of Object.values(activeCatalog.reports ?? {})) {
        for (const overlay of Object.values(report?.overlays ?? {})) {
          if (typeof overlay?.geometry === 'string') catalogPaths.add(overlay.geometry);
        }
      }
    }
    for (const path of catalogPaths) {
      const projectEntry = this.blobs.project.get(path);
      if (projectEntry?.sha256) retained.add(projectEntry.sha256);
      const siteDigest = this.state.project_files?.[path];
      if (siteDigest) retained.add(siteDigest);
      const known = this.catalogIndexParts.get(path);
      if (known) for (const sha of known) retained.add(sha);
    }
    for (const path of [...this.catalogIndexParts.keys()]) {
      if (!catalogPaths.has(path)) this.catalogIndexParts.delete(path);
    }
    for (const sha of [...this.partCache.keys()]) {
      if (!retained.has(sha)) this.partCache.delete(sha);
    }
  }
  /**
   * Fetches and decodes one artifact pack once across concurrent callers, verifying the pack
   * SHA-256 and each registered member's SHA-256 and caching every registered member.
   */
  async fetchPack(pack, signal, progress) {
    if (signal?.aborted) throw new Error('Geometry load cancelled');
    let state = this.packFetches.get(pack.sha256);
    if (!state) {
      const controller = new AbortController();
      const progressListeners = new Set();
      state = { controller, callers: 0, progressListeners, promise: null };
      this.packFetches.set(pack.sha256, state);
      state.promise = (async () => {
        try {
          const packBytes = await artifactAsset(pack, 'Part pack', controller.signal, () => {
            for (const listener of state.progressListeners) listener();
          });
          // Slice into tight per-member buffers so the full pack buffer can be collected.
          for (const member of pack.members.values()) {
            const slice = packBytes.slice(member.offset, member.offset + member.length);
            await checked(
              slice,
              { bytes: member.length, sha256: member.sha256 },
              `Part ${member.sha256}`,
            );
            this.partCache.set(member.sha256, slice);
          }
        } finally {
          if (this.packFetches.get(pack.sha256) === state) {
            this.packFetches.delete(pack.sha256);
          }
        }
      })();
      state.promise.catch(() => {});
    }
    state.callers += 1;
    const onProgress = progress ? () => progress() : null;
    if (onProgress) state.progressListeners.add(onProgress);
    let done = false;
    const finish = (abortIfEmpty) => {
      if (done) return;
      done = true;
      if (onProgress) state.progressListeners.delete(onProgress);
      state.callers -= 1;
      if (abortIfEmpty && state.callers === 0) {
        if (this.packFetches.get(pack.sha256) === state) {
          this.packFetches.delete(pack.sha256);
        }
        state.controller.abort(new Error('Geometry load cancelled'));
      }
    };
    if (!signal) {
      try {
        await state.promise;
      } finally {
        finish(false);
      }
      return;
    }
    return await new Promise((resolve, reject) => {
      const onAbort = () => {
        finish(true);
        reject(new Error('Geometry load cancelled'));
      };
      if (signal.aborted) {
        onAbort();
        return;
      }
      signal.addEventListener('abort', onAbort, { once: true });
      state.promise.then(
        () => {
          signal.removeEventListener('abort', onAbort);
          finish(false);
          if (signal.aborted) reject(new Error('Geometry load cancelled'));
          else resolve();
        },
        (error) => {
          signal.removeEventListener('abort', onAbort);
          finish(false);
          reject(signal.aborted ? new Error('Geometry load cancelled') : error);
        },
      );
    });
  }
  async file(name, version) {
    const key = postKey(name, version);
    const ref = this.state.posts.get(key)?.value?.file;
    if (!ref) throw new Error(`File post ${key} is missing or has no file value.`);
    if (!digestPattern.test(ref.sha256) || !Number.isSafeInteger(ref.bytes) || ref.bytes < 0)
      throw new Error(`File post ${key} has no valid checksum.`);
    const entry = this.blobs.files.get(ref.sha256);
    if (this.host === 'artifact' && !entry) throw new Error(`File blob ${ref.sha256} is missing.`);
    if (this.host === 'site' && this.siteSaved && !entry)
      throw new Error(`File blob ${ref.sha256} is missing from the Site snapshot.`);
    const controller = new AbortController();
    this.fileLoads.add(controller);
    try {
      let bytes;
      if (this.host === 'artifact') bytes = await artifactAsset(entry, 'File', controller.signal);
      else {
        const path =
          this.host === 'local'
            ? `files/${ref.sha256}`
            : this.siteSaved
              ? entry.path
              : `api/blobs/${ref.sha256}`;
        if (this.siteSaved && path !== `files/${ref.sha256}`)
          throw new Error(`File blob ${ref.sha256} has no valid path.`);
        const url =
          this.host === 'site' && this.siteSaved
            ? new URL(path, this.resourceBase)
            : this.url(path);
        const response = await fetch(url, { signal: controller.signal });
        if (!response.ok)
          throw new Error(`File blob ${ref.sha256} returned HTTP ${response.status}.`);
        bytes = new Uint8Array(await response.arrayBuffer());
      }
      if (controller.signal.aborted)
        throw new Error(`File load ${key} cancelled by a new generation.`);
      await checked(bytes, ref, `File ${key}`);
      if (controller.signal.aborted)
        throw new Error(`File load ${key} cancelled by a new generation.`);
      return bytes;
    } finally {
      this.fileLoads.delete(controller);
    }
  }
  async projectGeometry(path, signal, progress) {
    if (this.host === 'site') {
      const digest = this.state.project_files?.[path];
      if (!this.siteSaved && !digestPattern.test(digest))
        throw new Error('Missing Site geometry registration');
      const expected = digestPattern.test(digest) ? digest : undefined;
      if (expected) {
        const cached = this.partCache.get(expected);
        if (cached) {
          if (signal?.aborted) throw new Error('Geometry load cancelled');
          progress?.();
          return cached;
        }
      }
      const bytes = await siteAsset(
        this.siteSaved
          ? new URL(path.replace(/^\//, ''), this.resourceBase)
          : this.url(`api/blobs/${expected}`),
        expected,
        signal,
        progress,
      );
      if (expected) this.partCache.set(expected, bytes);
      return bytes;
    }
    const entry = this.blobs.project.get(path);
    if (!entry)
      throw new Error('This project geometry is not available: its blob registration is missing.');
    if (entry.asset === undefined && entry.assets === undefined && entry.pieces === undefined) {
      if (
        !digestPattern.test(entry.sha256) ||
        !Number.isSafeInteger(entry.bytes) ||
        entry.bytes < 0
      )
        throw new Error('This project geometry is not available: its asset has no valid checksum.');
      const bytes = await this.partBlob(entry.sha256, { signal, progress });
      return checked(bytes, entry, 'Project geometry');
    }
    return artifactAsset(entry, 'Project geometry', signal, progress);
  }
  /**
   * One content-addressed part or index file by SHA-256: from `blobs.files` (whole asset or pack
   * member) on an artifact, `api/blobs/<sha>` on a live Site, or `files/<sha>` on a local server
   * or saved Site.
   */
  async partBlob(sha256, options = {}) {
    const { signal, progress } = options ?? {};
    if (!digestPattern.test(sha256)) throw new Error('Part blob has no valid SHA-256.');
    if (signal?.aborted) throw new Error('Geometry load cancelled');
    const cached = this.partCache.get(sha256);
    if (cached) {
      progress?.();
      return cached;
    }
    if (this.host === 'artifact') {
      const entry = this.blobs.files.get(sha256);
      if (!entry) throw new Error(`Part blob ${sha256} is missing.`);
      if (entry.pack) {
        await this.fetchPack(entry.pack, signal, progress);
        const bytes = this.partCache.get(sha256);
        if (!bytes) throw new Error(`Part blob ${sha256} is missing from pack.`);
        return bytes;
      }
      const bytes = await artifactAsset(entry, 'Part', signal, progress);
      this.partCache.set(sha256, bytes);
      return bytes;
    }
    if (this.host === 'site') {
      const bytes = await siteAsset(
        this.siteSaved
          ? new URL(partBlobPath(sha256), this.resourceBase)
          : this.url(`api/blobs/${sha256}`),
        sha256,
        signal,
        progress,
      );
      this.partCache.set(sha256, bytes);
      return bytes;
    }
    const response = await fetch(this.url(partBlobPath(sha256)), { signal });
    if (!response.ok) throw new Error(`Part blob returned HTTP ${response.status}.`);
    const bytes = new Uint8Array(await response.arrayBuffer());
    if (signal?.aborted) throw new Error('Geometry load cancelled');
    if ((await sha256Of(bytes)) !== sha256) throw new Error('Part blob SHA-256 does not match.');
    progress?.();
    this.partCache.set(sha256, bytes);
    return bytes;
  }
  async model(version) {
    return this.bytes('models', String(version), `models/${version}.golf-transfer`);
  }
  async extras(result) {
    return this.bytes('extras', String(result), `analyses/${result}/extras.golf-transfer`);
  }
  async bytes(kind, key, path) {
    if (
      kind === 'models' &&
      this.host === 'site' &&
      this.state.unavailable_models?.includes(Number(key))
    )
      throw new Error(
        `Version ${key} has no published native model. Its activity is available in the log.`,
      );
    const entry = this.blobs[kind].get(key);
    if (this.host === 'artifact') return artifactAsset(entry);
    if (this.host === 'site')
      return siteAsset(this.url(entry?.digest ? `api/blobs/${entry.digest}` : path), entry?.digest);
    const response = await fetch(this.url(path));
    if (!response.ok) throw new Error(`Model asset returned HTTP ${response.status}.`);
    return new Uint8Array(await response.arrayBuffer());
  }
  async local() {
    const refresh = async () => {
      const response = await fetch(this.url('state'));
      if (!response.ok) throw new Error(`Viewer connection failed: HTTP ${response.status}`);
      if (this.closed) return;
      const next = snapshot(await response.json());
      if (this.state.generation !== undefined && next.generation !== this.state.generation)
        this.cancelFileLoads();
      this.state = next;
      this.progress = this.state.progress_id ?? 0;
      this.notify({ type: 'snapshot' });
    };
    const connect = () => {
      if (this.closed) return;
      this.stream?.close();
      const source = new EventSource(this.url(`events?after=${this.progress}`));
      this.stream = source;
      source.onopen = () => {
        if (this.stream !== source) return;
        this.clock.clearTimeout(this.timer);
        this.timer = null;
        this.statusTo('live', false);
      };
      const recover = () => {
        if (this.stream !== source || this.closed) return;
        source.close();
        this.stream = null;
        this.statusTo('catching-up', true);
        refresh()
          .then(connect)
          .catch(() => {
            if (!this.closed) this.timer = this.clock.setTimeout(recoverLater, 5000);
          });
      };
      const recoverLater = () =>
        refresh()
          .then(connect)
          .catch(() => {
            if (!this.closed) this.timer = this.clock.setTimeout(recoverLater, 5000);
          });
      source.addEventListener('reset', recover);
      source.addEventListener('pose', (message) => {
        if (this.stream === source) this.pose(JSON.parse(message.data));
      });
      source.addEventListener('progress', (message) => {
        if (this.stream !== source) return;
        try {
          const record = JSON.parse(message.data);
          if (record.type === 'viewer_status' && record.id == null && record.schema == null) {
            this.state.viewer_connected = record.data.viewer_connected;
            this.notify({ type: 'viewer_status', data: record.data });
            return;
          }
          if (record.schema !== 1 || !Number.isSafeInteger(record.id)) {
            recover();
            return;
          }
          if (record.id <= this.progress) return;
          if (record.id !== this.progress + 1 || !this.apply(record, record.id)) {
            recover();
            return;
          }
        } catch {
          recover();
        }
      });
      source.onerror = () => {
        if (this.stream === source && !this.timer) {
          this.statusTo('catching-up', true);
          this.timer = this.clock.setTimeout(async () => {
            this.timer = null;
            if (this.closed) return;
            try {
              await refresh();
              this.statusTo('live', false);
            } catch {
              /* Retry below. */
            }
            connect();
          }, 5000);
        }
      };
    };
    await refresh();
    connect();
  }
  siteBlobs(data) {
    const files = Array.isArray(data)
      ? data
      : Array.isArray(data?.files)
        ? data.files
        : Object.values(data?.files ?? {});
    for (const entry of files)
      if (entry?.kind === 'file' && digestPattern.test(entry.sha256)) this.register(entry);
    for (const kind of ['models', 'extras'])
      for (const [key, digest] of Object.entries(data?.[kind] ?? {}))
        if (typeof digest === 'string' && digestPattern.test(digest))
          this.register({
            kind: kind === 'models' ? 'model' : 'extras',
            [kind === 'models' ? 'version' : 'result']: key,
            digest,
          });
  }
  async siteSnapshot() {
    const data = await jsonIfOk(new URL('state.json', this.resourceBase));
    if (!Array.isArray(data?.activities)) return;
    if (
      this.state.generation === data.generation &&
      this.state.progress_id >= (data.progress_id ?? 0)
    ) {
      // A Site reset cleared the registrations; restore them even for the same snapshot.
      if (this.siteSaved) this.siteBlobs(data.blobs);
      return;
    }
    if (this.state.generation !== undefined && data.generation !== this.state.generation)
      this.cancelFileLoads();
    this.siteSaved = snapshot(data);
    this.siteSavedBlobs = data.blobs;
    this.siteSavedProgress = data.progress_id ?? 0;
    this.state = this.siteSaved;
    this.siteBlobs(data.blobs);
    // A saved snapshot is history, as the records read since it are.
    this.replaying = true;
    try {
      this.notify({ type: 'snapshot' });
    } finally {
      this.replaying = false;
    }
    this.statusTo('not-live', false, data.made ?? data.snapshot_made_at);
  }
  pose(data) {
    if (
      !data ||
      data.counter <= (this.state.pose?.counter ?? 0) ||
      data.after < (this.state.exploration?.at(-1)?.id ?? 0)
    )
      return;
    this.state.pose = data;
    this.notify({ type: 'pose', data });
  }
  async sitePoll() {
    const displayed = this.state;
    this.sitePending ??= empty();
    this.state = this.sitePending;
    this.silent = Boolean(this.siteSaved);
    // A poll with no cursor reads the records since the latest snapshot: history, not news.
    this.replaying = !this.cursor;
    try {
      for (let page = 0; page < 20; page++) {
        const query = this.cursor ? `after=${this.cursor}` : 'from=latest_snapshot';
        // `page=1` tells the Site's Worker a page is open, so golf live sends a build's parts.
        const payload = await jsonIfOk(this.url(`api/events?${query}&page=1&pose=1`));
        if (!Array.isArray(payload?.events)) return false;
        for (const record of payload.events) {
          if (
            !Number.isSafeInteger(record.cursor) ||
            record.cursor <= this.cursor ||
            (this.cursor && record.cursor !== this.cursor + 1)
          ) {
            this.siteReset();
            return false;
          }
          const run = /^([^:]+):/.exec(record.id)?.[1];
          if (run && run !== this.siteGeneration) {
            if (this.siteGeneration) {
              this.state = this.sitePending = empty();
              this.progress = 0;
              this.cancelFileLoads();
              this.blobs = {
                models: new Map(),
                extras: new Map(),
                files: new Map(),
                project: new Map(),
              };
              this.siteSaved = null;
              this.siteSavedBlobs = null;
              this.silent = false;
              this.notify({ type: 'generation' });
            }
            this.siteGeneration = run;
            this.state.generation = run;
          }
          let data = record.data;
          if (data?.event_data_sha256) {
            if (!digestPattern.test(data.event_data_sha256)) return false;
            const bytes = await siteAsset(
              this.url(`api/blobs/${data.event_data_sha256}`),
              data.event_data_sha256,
            );
            data = JSON.parse(new TextDecoder().decode(bytes));
          }
          const event = { ...record, data };
          if (event.type === 'blob_registered') {
            if (data.kind === 'model') {
              const missing = new Set(this.state.unavailable_models ?? []);
              if (data.unavailable) missing.add(data.version);
              else if (digestPattern.test(data.digest)) missing.delete(data.version);
              this.state.unavailable_models = [...missing];
            }
            if (!this.apply(event)) return false;
          } else {
            const progress = data.progress_id ?? Number(/:p:(\d+)$/.exec(record.id)?.[1]);
            if (
              record.type !== 'state_changed' &&
              Number.isSafeInteger(progress) &&
              progress > this.progress + 1
            ) {
              this.siteReset();
              return false;
            }
            if (!this.apply(event, Number.isSafeInteger(progress) ? progress : undefined)) {
              this.siteReset();
              return false;
            }
            this.siteBlobs(data.blobs);
          }
          this.cursor = record.cursor;
        }
        if (
          !payload.has_more &&
          payload.pose?.generation &&
          payload.pose.generation === this.siteGeneration
        )
          this.pose(payload.pose.data);
        if (!payload.has_more || !payload.events.length) break;
      }
      this.sitePending = this.state;
      if (
        this.siteSaved &&
        !this.sitePending.catalog &&
        (!this.cursor || this.progress < this.siteSavedProgress)
      ) {
        this.state = displayed;
        this.silent = false;
        return true;
      }
      if (this.siteSaved) {
        this.siteSaved = null;
        this.siteSavedBlobs = null;
        this.silent = false;
        this.notify({ type: 'snapshot' });
      }
      if (this.cursor && (this.progress || this.sitePending.catalog)) this.statusTo('live');
      return true;
    } finally {
      this.silent = false;
      this.replaying = false;
      if (this.siteSaved) this.state = this.siteSaved;
    }
  }
  siteReset() {
    this.cursor = 0;
    this.progress = 0;
    this.state = this.siteSaved ?? empty();
    this.cancelFileLoads();
    this.blobs = { models: new Map(), extras: new Map(), files: new Map(), project: new Map() };
    if (this.siteSaved) this.siteBlobs(this.siteSavedBlobs);
    this.sitePending = empty();
    this.silent = false;
    if (!this.siteSaved) this.notify({ type: 'generation' });
    this.statusTo('catching-up', true);
  }
  async site() {
    await this.siteSnapshot();
    const loop = async () => {
      if (this.closed) return;
      let ok = false;
      try {
        ok = await this.sitePoll();
      } catch {
        /* Retry this cursor. */
      }
      if (!ok) {
        this.statusTo('catching-up', true);
        await this.siteSnapshot();
      }
      if (!this.closed) this.timer = this.clock.setTimeout(loop, ok ? 2000 : 10000);
    };
    await loop();
  }
  resetGeneration(name) {
    this.state = empty();
    this.state.generation = name;
    this.progress = 0;
    this.cancelFileLoads();
    this.blobs = { models: new Map(), extras: new Map(), files: new Map(), project: new Map() };
    this.docs.clear();
    this.records.clear();
    this.appliedOrder = undefined;
    this.notify({ type: 'generation' });
    this.statusTo('catching-up', false);
  }
  async artifactDocuments(snapshotValue) {
    try {
      await this.applyDocuments(snapshotValue);
    } finally {
      this.replaying = false;
    }
  }
  async applyDocuments(snapshotValue) {
    const docs = snapshotValue.docs
      .map((doc) => ({ id: doc.id, ...copy(doc.data()) }))
      .filter((doc) => typeof doc.order === 'string' && typeof doc.generation === 'string')
      .sort((a, b) => a.order.localeCompare(b.order));
    const newest = docs.at(-1);
    if (!newest || this.closed) return;
    // The documents there when the page opens are history, as are those applied again after a
    // reset; documents sent later are news.
    this.replaying = this.order === undefined;
    if (this.order === undefined || newest.order > this.order) {
      if (newest.generation !== this.state.generation) {
        this.previous =
          this.state.generation !== undefined ||
          docs.some((doc) => doc.generation !== newest.generation);
        this.resetGeneration(newest.generation);
      }
      this.order = newest.order;
    }
    const active = docs.filter((doc) => doc.generation === this.state.generation);
    if (
      this.appliedOrder !== undefined &&
      active.some((doc) => !this.docs.has(doc.id) && doc.order < this.appliedOrder)
    ) {
      this.resetGeneration(this.state.generation);
      this.replaying = true;
    }
    for (const doc of active) {
      if (!Array.isArray(doc.records)) continue;
      const fingerprint = JSON.stringify(doc);
      if (this.docs.get(doc.id) === fingerprint) continue;
      if (this.docs.has(doc.id)) {
        for (const record of doc.records)
          if (record?.schema === 1 && record.type === 'blob_registered') this.register(record.data);
        this.docs.set(doc.id, fingerprint);
        continue;
      }
      for (const record of doc.records) {
        if (
          record?.schema !== 1 ||
          !record.data ||
          typeof record.id !== 'string' ||
          (record.type !== 'blob_registered' && this.records.has(record.id))
        )
          continue;
        let event = record;
        if (record.type === 'state_changed' && record.data.catalog_file) {
          const digest = record.data.catalog_file;
          try {
            if (digest !== record.data.catalog_id)
              throw new Error('Catalog fingerprint differs from its file');
            const bytes = await artifactAsset(this.blobs.files.get(digest), 'Project catalog');
            event = {
              ...record,
              data: { ...record.data, catalog: JSON.parse(new TextDecoder().decode(bytes)) },
            };
          } catch (error) {
            throw Object.assign(new Error(`Project catalog: ${error.message}`, { cause: error }), {
              catalogFailure: true,
            });
          }
        }
        this.apply(event, record.data.progress_id);
        this.records.add(record.id);
      }
      this.docs.set(doc.id, fingerprint);
      this.appliedOrder = doc.order;
    }
    this.statusTo('live');
  }
  async artifact() {
    let db;
    try {
      db = await globalThis.claude?.use('db');
    } catch {
      /* No database for this viewer. */
    }
    if (this.closed) return;
    if (!db) {
      const data = await jsonIfOk(this.url('state.json'));
      if (Array.isArray(data?.activities)) {
        this.state = snapshot(data);
        this.notify({ type: 'snapshot' });
      }
      this.statusTo('signed-out', false, data?.made ?? data?.snapshot_made_at);
      return;
    }
    this.unsubscribe = db
      .collection('golf_sends')
      .orderBy('order')
      .onSnapshot(
        (value) => {
          this.queue = this.queue
            .then(() => this.artifactDocuments(value))
            .catch((error) =>
              this.notify({
                type: 'error',
                source: error.catalogFailure ? 'catalog' : 'storage',
                error,
              }),
            );
        },
        (error) => this.notify({ type: 'error', source: 'storage', error }),
      );
  }
  close() {
    this.closed = true;
    this.cancelFileLoads();
    this.partCache.clear();
    this.catalogIndexParts.clear();
    this.stream?.close();
    this.clock.clearTimeout(this.timer);
    if (typeof this.unsubscribe === 'function') this.unsubscribe();
    this.listeners.clear();
  }
}

/** Opens the record feed. `base` names the endpoint folder, not the importing page's folder. */
export async function openFeed(options = {}) {
  const moduleUrl = new URL(import.meta.url);
  let host = options.host ?? document?.documentElement?.dataset?.liveMode;
  if (!host && globalThis.claude?.use) host = 'artifact';
  if (!host) {
    const state = await jsonIfOk(new URL('state.json', moduleUrl));
    host = state?.golf_host;
    if (!host) host = (await jsonIfOk(new URL('golf-host.json', moduleUrl)))?.golf_host;
  }
  host ??= 'local';
  // The Site serves its API from its root, even if the importing page lives in a subfolder.
  const defaultBase = host === 'site' ? new URL('/', moduleUrl) : new URL('.', moduleUrl);
  const base = new URL(options.base ?? defaultBase, moduleUrl);
  const feed = new Feed(host, base);
  // The packaged Site viewer lives in viewer/ beside the exported golf/ directory.
  const resources =
    host === 'site' && moduleUrl.pathname.endsWith('/viewer/golf-feed.js') ? '../' : './';
  feed.resourceBase = new URL(options.resourceBase ?? options.base ?? resources, moduleUrl);
  if (host === 'local') await feed.local();
  else if (host === 'artifact') await feed.artifact();
  else if (host === 'site') await feed.site();
  else throw new Error(`Unknown golf feed host: ${host}`);
  return feed;
}
