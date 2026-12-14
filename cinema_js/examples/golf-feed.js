// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The same progress records and model files on the local server, a Site and an artifact.
const digestPattern = /^[a-f0-9]{64}$/;
// The types below follow golf_live's Thread, Activity, Question and PageEvent records.
/**
 * @typedef {object} Activity A tool call in a thread.
 * @property {number} id
 * @property {string} tool
 * @property {number} started
 * @property {number | null} finished
 * @property {string | null} [phase] The step running now; null once it finishes.
 * @property {unknown} arguments
 * @property {unknown} result
 * @property {boolean} error
 * @property {object} presentation
 */
/**
 * @typedef {string | { label: string, presentation: object }} QuestionOption An answer to offer:
 * text, or a label with a view to show.
 */
/**
 * @typedef {object} Question A question the agent asked in a thread.
 * @property {string | null} [title]
 * @property {string} text
 * @property {QuestionOption[]} [options]
 * @property {string | null} [answer]
 */
/**
 * @typedef {object} Thread
 * @property {number} id
 * @property {string | null} [title]
 * @property {string} message
 * @property {number} started
 * @property {number | null} [closed]
 * @property {Question[]} questions
 * @property {Activity[]} activity
 */
/**
 * @typedef {object} PageEvent Something the user did on the page for the agent.
 * @property {string} id
 * @property {string} kind
 * @property {string} text
 * @property {number} [thread]
 */
/**
 * @typedef {object} FeedState
 * @property {Thread[]} threads
 * @property {PageEvent[]} events
 * @property {number | null} current_version
 * @property {Array<{ version: number }>} versions
 * @property {Map<string, { value: unknown, version?: number }>} posts Keyed by name, or name:version.
 * @property {number} progress_id
 * @property {string | undefined} generation
 * @property {boolean} [viewer_connected]
 * @property {unknown} [agent]
 * @property {Record<string, string>} [project_files] Each project file's SHA-256, by path.
 * @property {number[]} [unavailable_models]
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
  threads: [],
  events: [],
  current_version: null,
  versions: [],
  posts: new Map(),
  progress_id: 0,
  generation: undefined,
});
const postKey = (name, version) => (version == null ? name : `${name}:${version}`);
const copy = (value) => JSON.parse(JSON.stringify(value));
const sha256 = async (bytes) =>
  Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256', bytes)))
    .map((byte) => byte.toString(16).padStart(2, '0'))
    .join('');
const checked = async (bytes, entry, label) => {
  if (bytes.length !== entry.bytes) throw new Error(`${label} size does not match.`);
  if ((await sha256(bytes)) !== entry.sha256) throw new Error(`${label} SHA-256 does not match.`);
  return bytes;
};

function snapshot(data, generation) {
  const state = { ...empty(), ...copy(data), generation: generation ?? data.generation };
  state.versions = Array.isArray(data.versions) ? copy(data.versions) : [];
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
  const thread = () => state.threads.find((item) => item.id === data.thread);
  const replace = (items, item) => {
    const index = items.findIndex((old) => old.id === item.id);
    if (index < 0) items.push(item);
    else items[index] = item;
  };
  switch (type) {
    case 'state_changed': {
      const next = snapshot(data, state.generation);
      Object.assign(state, next);
      break;
    }
    case 'thread_opened':
    case 'thread_updated':
    case 'thread_closed':
      replace(state.threads, data);
      break;
    case 'note_added':
    case 'activity_started':
    case 'activity_updated':
    case 'activity_finished': {
      const target = thread();
      if (!target) return false;
      replace(
        target.activity,
        data.activity.finished ? { ...data.activity, phase: null } : data.activity,
      );
      break;
    }
    case 'activity_phase': {
      const activity = thread()?.activity.find((item) => item.id === data.activity);
      if (!activity) return false;
      if (!activity.finished) activity.phase = data.phase;
      break;
    }
    case 'question_answered': {
      const question = thread()?.questions[data.question];
      if (!question) return false;
      question.answer = data.answer;
      break;
    }
    case 'agent_event_changed':
      replace(state.events, data);
      break;
    case 'agent_status':
      if (data.agent) state.agent = data.agent;
      break;
    case 'version_changed':
      state.current_version = data.version;
      state.versions ??= [];
      state.versions = state.versions.filter((item) => item.version !== data.version);
      state.versions.push(data);
      break;
    case 'content_posted':
      applyPost(state, data);
      break;
    case 'viewer_status':
      state.viewer_connected = data.viewer_connected;
      break;
    case 'validation_result':
    case 'warning':
    case 'failure':
      break;
    default:
      break; // A newer record type still occupies its progress id.
  }
  return true;
}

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
async function siteAsset(url, expectedDigest) {
  let response;
  try {
    response = await fetch(url);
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
  return bytes;
}
export class UnavailableSiteAsset extends Error {}

async function artifactAsset(entry, label = 'Model', signal) {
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
      chunks.push(await artifactPiece(entry.assets[i], piece, `${label} piece ${i + 1}`, signal));
    }
    const bytes = new Uint8Array(chunks.reduce((size, chunk) => size + chunk.length, 0));
    let offset = 0;
    for (const chunk of chunks) {
      bytes.set(chunk, offset);
      offset += chunk.length;
    }
    return checked(bytes, entry, `${label} asset`);
  }
  return artifactPiece(entry.asset, entry, `${label} asset`, signal);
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
  notify(change) {
    if (!this.silent) for (const listener of this.listeners) listener(this, change);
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
    this.blobs.files.clear();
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
  async projectGeometry(path) {
    if (this.host === 'site') {
      const digest = this.state.project_files?.[path];
      if (!digestPattern.test(digest)) throw new Error('Missing Site geometry registration');
      return siteAsset(this.url(`api/blobs/${digest}`), digest);
    }
    return artifactAsset(this.blobs.project.get(path), 'Project geometry');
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
    if (!Array.isArray(data?.threads)) return;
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
    this.notify({ type: 'snapshot' });
    this.statusTo('not-live', false, data.made ?? data.snapshot_made_at);
  }
  async sitePoll() {
    const displayed = this.state;
    this.sitePending ??= empty();
    this.state = this.sitePending;
    this.silent = Boolean(this.siteSaved);
    try {
      for (let page = 0; page < 20; page++) {
        const query = this.cursor ? `after=${this.cursor}` : 'from=latest_snapshot';
        const payload = await jsonIfOk(this.url(`api/events?${query}`));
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
    const docs = snapshotValue.docs
      .map((doc) => ({ id: doc.id, ...copy(doc.data()) }))
      .filter((doc) => typeof doc.order === 'string' && typeof doc.generation === 'string')
      .sort((a, b) => a.order.localeCompare(b.order));
    const newest = docs.at(-1);
    if (!newest || this.closed) return;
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
    )
      this.resetGeneration(this.state.generation);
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
      if (Array.isArray(data?.threads)) {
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
