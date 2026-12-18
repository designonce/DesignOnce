// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

const bytes = (value) => new TextEncoder().encode(JSON.stringify(value)).length;
const PATH = 'golf_context/selection';
export const ARTIFACT_LIMITS = { entries: 256, bytes: 3072 };
export const OPEN_LIMITS = { entries: 4096, bytes: 1048576 };

function validSection(section) {
  if (!section || Object.keys(section).sort().join(',') !== 'by,name,on,plane' ||
      typeof section.name !== 'string' || !section.name || section.name.startsWith('__') ||
      new TextEncoder().encode(section.name).length > 64 || typeof section.on !== 'boolean' ||
      (section.name === 'user' ? section.by !== 'user' : section.by !== 'agent' || !section.on) ||
      !Array.isArray(section.plane) || section.plane.length !== 4 ||
      !section.plane.every((n) => typeof n === 'number' && Number.isFinite(n))) return false;
  const [x, y, z] = section.plane;
  return Math.abs(x * x + y * y + z * z - 1) <= 1e-12;
}

const object = (value) => value !== null && typeof value === 'object' && !Array.isArray(value);
const text = (value) => typeof value === 'string' && value.length > 0;
const uint = (value) => Number.isSafeInteger(value) && value >= 0;
function validTarget(value) {
  if (!object(value) || Object.keys(value).some((key) =>
    !['artifact', 'report', 'overlay', 'fingerprint', 'model', 'occurrence', 'part', 'instance'].includes(key))) return false;
  const artifact = text(value.artifact);
  const overlay = text(value.report) && text(value.overlay);
  return text(value.fingerprint) && text(value.model) && artifact !== overlay &&
    (artifact ? !('report' in value) && !('overlay' in value) : !('artifact' in value)) &&
    ['occurrence', 'part', 'instance'].every((key) => !(key in value) || text(value[key]));
}
function validReference(value) {
  if (!object(value) || !text(value.name) || ('on' in value && (!object(value.on) ||
      !['part', 'id', 'instance'].every((key) => text(value.on[key]))))) return false;
  const vector = (key) => Array.isArray(value[key]) && value[key].length === 3 &&
    value[key].every((n) => typeof n === 'number' && Number.isFinite(n));
  switch (value.kind) {
    case 'point': return vector('at');
    case 'line': return text(value.from) && text(value.to);
    case 'axis': return vector('anchor') && vector('direction');
    case 'plane': return vector('origin') && vector('normal');
    default: return false;
  }
}
function validRevision(value) {
  return object(value) && Object.keys(value).every((key) =>
    ['report', 'from', 'to', 'fraction', 'faceSharing'].includes(key)) &&
    text(value.report) && text(value.from) && text(value.to) &&
    Number.isFinite(value.fraction) && value.fraction >= 0 && value.fraction <= 1 &&
    (value.from === value.to ? value.fraction === 0 : value.fraction > 0 && value.fraction < 1) &&
    (!('faceSharing' in value) || value.faceSharing === 'unsupported');
}
function validEntity(face, pick) {
  if (pick.selection === undefined) return pick.scope === 'local' || (pick.scope === undefined && !pick.id.includes('#'));
  const s = pick.selection;
  const ref = r => r == null || (object(r) && text(r.root) && Array.isArray(r.path) && r.path.every(text));
  return pick.scope === undefined && object(s) && s.schema === 'golf.selection.v1' && text(face.artifact) &&
    s.model === face.artifact && s.fingerprint === face.fingerprint && s.id === pick.id &&
    text(s.definition) && ref(s.occurrence) && ref(s.assembly_occurrence) &&
    Object.keys(s).every(key => ['schema','model','fingerprint','definition','id','occurrence','assembly_occurrence'].includes(key));
}

function validRecord(value) {
  if (!object(value) || Object.keys(value).sort().join(',') !==
      'at,format,generation,groups,omitted,revisions,sections,tree,unsupported,version' ||
      !text(value.generation) || !(value.version === null || uint(value.version)) ||
      !uint(value.at) || !uint(value.omitted) || !uint(value.unsupported) ||
      !Array.isArray(value.groups) || value.groups.length > 3 || !object(value.tree) ||
      Object.keys(value.tree).sort().join(',') !== 'hidden,selected' ||
      !(value.tree.selected === null || validTarget(value.tree.selected)) ||
      !Array.isArray(value.tree.hidden) || !value.tree.hidden.every(validTarget) ||
      !(value.revisions === null || validRevision(value.revisions)) ||
      !Array.isArray(value.sections) || value.sections.length > 8 || !value.sections.every(validSection) ||
      new Set(value.sections.map((s) => s.name)).size !== value.sections.length) return false;
  const colours = new Set();
  let count = value.sections.length + Number(value.tree.selected !== null) +
    value.tree.hidden.length + Number(value.revisions !== null);
  for (const group of value.groups) {
    if (!object(group) || !['orange', 'green', 'blue'].includes(group.colour) || colours.has(group.colour) ||
        !Array.isArray(group.entities) || !Array.isArray(group.references) || !group.references.every(validReference)) return false;
    colours.add(group.colour);
    count += group.references.length;
    for (const face of group.entities) {
      if (!object(face) || Object.keys(face).some((key) =>
          !['artifact', 'fingerprint', 'occurrence', 'part', 'ids'].includes(key)) || !text(face.part) ||
          ['fingerprint', 'occurrence'].some((key) => (key in face) !== ('artifact' in face)) ||
          ('artifact' in face && !['artifact', 'fingerprint', 'occurrence'].every((key) => text(face[key]))) ||
          !Array.isArray(face.ids) || !face.ids.length || !face.ids.every((pick) => object(pick) &&
            Object.keys(pick).every((key) => ['id', 'instance','selection','scope'].includes(key)) && text(pick.id) &&
            validEntity(face,pick) &&
            (!('instance' in pick) || text(pick.instance)))) return false;
      count += face.ids.length;
    }
  }
  return count <= OPEN_LIMITS.entries && bytes(value) <= OPEN_LIMITS.bytes;
}

export function readSelection(value) {
  if (value?.format !== 6)
    throw new Error('golf selection requires format 6; reload the page to replace an older selection');
  if (!validRecord(value)) throw new Error('selection requires a valid format 6 record or null');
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
    const ids = instance.model.owner?.transferSelections?.(instance.model.name);
    const selection = id?.includes('#') && ids?.selection(instance.path,ids.record(instance.path,id));
    // The outer path and instance label are Cinema display metadata. Only the
    // loaded model can compare them to the saved occurrence's persistent IDs.
    if (selection) {
      try {
        if (identity?.artifact !== selection.model || identity?.fingerprint !== selection.fingerprint ||
            instance.model.resolveSelection(selection).instance.path !== instance.path) {
          unsupported++;
          return;
        }
      } catch {
        unsupported++;
        return;
      }
    }
    found.push({ ...(selection ? {selection} : id?.includes('#') ? {scope:'local'} : {}), ...(identity && { ...identity, occurrence: instance.path }), part, ...(instance.name !== part ? { instance: instance.name } : {}),
      ...(id === undefined ? {} : { id }) });
  };
  for (const pick of picks) {
    const source = pick.instance?.model ?? pick.model ?? pick;
    if (!presenter.identify && (!presenter.model || source?.name !== presenter.model.name)) { unsupported++; continue; }
    if (Array.isArray(pick.ids) && pick.instance) {
      for (const id of pick.ids) {
        if (id.startsWith('Face') || /^(Edge|Vertex|Mark|Thread|Body)#/.test(id)) add(pick.instance, id);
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
  if (on && (!instance || !/^Face(?:\(\d+v\d+\)|#\d+@[0-9a-f]{48}\.[0-9a-f]{16})$/.test(on.id) ||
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

function treeTarget(target, presenter) {
  if (!target || typeof target.model !== 'string' || !target.model) return null;
  const identity = presenter.identifyTree?.(target.model);
  if (!identity || !presenter.currentTree?.(target, identity)) return null;
  if (target.group != null) return null;
  if (target.path != null && (typeof target.path !== 'string' || !target.path)) return null;
  return { ...identity, model: target.model,
    ...(target.path != null && { occurrence: target.path }),
    ...presenter.treeLabels?.(target),
  };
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
  const tree = { selected: null, hidden: [] };
  const sections = [];
  const base = { format: 6, generation: feed.state.generation ?? null, version: presenter.version ?? null,
    at: Date.now(), groups: output, tree,
    revisions: /** @type {{ report: string, from: string, to: string, fraction: number } | null} */ (null),
    sections, omitted: 0, unsupported: 0 };
  if (!text(base.generation) || bytes(base.generation) > 1023 ||
      !(base.version === null || uint(base.version))) return null;
  const colours = ['orange', 'green', 'blue'];
  const candidates = [];
  const treeState = viewer.tree?.state;
  const treeCandidates = [];
  if (treeState?.selected) treeCandidates.push({ kind: 'selected', target: treeState.selected });
  for (const target of treeState?.hidden ?? []) treeCandidates.push({ kind: 'hidden', target });
  const revision = presenter.revisions;
  if (revision && typeof revision.report === 'string' && revision.report &&
      typeof revision.from === 'string' && revision.from &&
      typeof revision.to === 'string' && revision.to &&
      Number.isFinite(revision.fraction) && revision.fraction >= 0 && revision.fraction <= 1 &&
      (revision.from === revision.to ? revision.fraction === 0 :
        revision.fraction > 0 && revision.fraction < 1)) {
    treeCandidates.splice(treeState?.selected ? 1 : 0, 0, { kind: 'revisions', entry: revision });
  }
  for (const colour of colours) {
    const picks = groups.find((group) => group.colour === colour)?.selection ?? [];
    const { found, unsupported: skipped } = entries(picks, presenter);
    unsupported += skipped;
    const seen = new Set();
    for (const face of found) {
      if (face.artifact && presenter.current && presenter.current(face.artifact) !== face.fingerprint) continue;
      if (stale.has(JSON.stringify([colour, face.artifact, face.occurrence, face.part, face.instance, face.id]))) continue;
      const key = JSON.stringify(face);
      if (!seen.has(key)) { candidates.push({ colour, kind: 'entities', entry: face }); seen.add(key); }
    }
    for (const ref of references.filter((item) => item.options.group === colour)) {
      const entry = referenceEntry(ref, presenter, models, references);
      if (entry) candidates.push({ colour, kind: 'references', entry });
      else unsupported++;
    }
  }
  const resolvedTree = treeCandidates.map((candidate) =>
    candidate.kind === 'revisions' ? candidate : { ...candidate, entry: treeTarget(candidate.target, presenter) });
  unsupported += resolvedTree.filter(({ kind, entry }) => kind !== 'revisions' && !entry).length;
  const sectionCandidates = [];
  const names = new Set();
  const user = viewer.userSectionState;
  const addSection = (entry) => {
    if (!validSection(entry) || names.has(entry.name)) { unsupported++; return; }
    names.add(entry.name);
    sectionCandidates.push(entry);
  };
  if (user) addSection({ name: 'user', plane: Array.from(user.plane), by: 'user', on: user.on });
  for (const section of presenter.sections ?? [])
    addSection({ name: section.name, plane: Array.from(section.plane), by: 'agent', on: true });
  if (!candidates.length && !resolvedTree.length && !sectionCandidates.length && !unsupported) return null;
  let accepted = 0;
  const reservedOmitted = candidates.length + treeCandidates.length + sectionCandidates.length;
  const fitsBytes = (next, nextUnsupported = unsupported) => bytes({ ...base, ...next,
    omitted: reservedOmitted, unsupported: nextUnsupported }) <= limits.bytes;
  const fits = (next, nextUnsupported = unsupported) => accepted < limits.entries && fitsBytes(next, nextUnsupported);
  if (!fitsBytes({})) return null;
  // Sections have first claim on both limits; never publish a partial remembered user plane.
  for (const entry of sectionCandidates) {
    if (sections.length < 8 && fits({ sections: [...sections, entry] })) {
      sections.push(entry);
      accepted++;
    } else if (entry.name === 'user') return null;
    else omitted++;
  }
  for (const { kind, entry, entry: revisionEntry } of resolvedTree) {
    if (kind === 'revisions') {
      const extra = revisionEntry.faceSharing === 'unsupported' ? 1 : 0;
      if (fits({ revisions: revisionEntry }, unsupported + extra)) {
        base.revisions = revisionEntry;
        accepted++;
        unsupported += extra;
      } else omitted++;
      continue;
    }
    if (!entry) continue;
    const nextTree = kind === 'selected' ? { ...tree, selected: entry } :
      { ...tree, hidden: [...tree.hidden, entry] };
    if (fits({ tree: nextTree })) { tree.selected = nextTree.selected; tree.hidden = nextTree.hidden; accepted++; }
    else omitted++;
  }
  for (const { colour, kind, entry } of candidates) {
    let group = output.find((item) => item.colour === colour);
    const newGroup = !group;
    if (!group) group = { colour, entities: [], references: [] };
    if (kind === 'entities') {
      const { id, instance, selection, scope, ...identity } = entry;
      const same = (face) => JSON.stringify(Object.fromEntries(Object.entries(face).filter(([key]) => key !== 'ids'))) === JSON.stringify(identity);
      const index = group.entities.findIndex(same);
      const pick = { id, ...(selection && {selection}), ...(scope && {scope}), ...(instance !== undefined && { instance }) };
      const faces = index < 0 ? [...group.entities, { ...identity, ids: [pick] }] :
        group.entities.map((face, i) => i === index ? { ...face, ids: [...face.ids, pick] } : face);
      const next = newGroup ? [...output, { ...group, entities: faces }] :
        output.map((item) => item === group ? { ...group, entities: faces } : item);
      if (!fits({ groups: next })) omitted++;
      else { if (newGroup) output.push(group); group.entities = faces; accepted++; }
    } else {
      const next = newGroup ? [...output, { ...group, references: [entry] }] :
        output.map((item) => item === group ? { ...group, references: [...group.references, entry] } : item);
      if (!fits({ groups: next })) omitted++;
      else { if (newGroup) output.push(group); group.references.push(entry); accepted++; }
    }
  }
  return sections.length || output.length || tree.selected || tree.hidden.length || base.revisions || unsupported || omitted
    ? { ...base, omitted, unsupported } : null;
}

export function copyLine(value) {
  readSelection(value);
  const lines = value.groups.map((group) => {
    const faces = group.entities.flatMap((set) => set.ids.map((item) => `${item.instance ?? set.part} ${item.id}`)).join(', ');
    const kinds = ['point', 'line', 'axis', 'plane'].map((kind) => {
      const refs = group.references.filter((item) => item.kind === kind);
      return refs.length ? `${kind}${refs.length === 1 ? '' : 's'} ${refs.map((item) =>
        kind === 'point' ? `(${item.at.join(',')})` : kind === 'line' ? `${item.from}–${item.to}` : item.name).join(', ')}` : '';
    }).filter(Boolean);
    return `${group.colour}: ${[faces, ...kinds].filter(Boolean).join('; ')}`;
  });
  const describe = (target) => {
    const origin = target.artifact ?? `${target.report} / ${target.overlay}`;
    const name = target.instance ?? target.part ?? target.model;
    return `${origin} / ${name}${target.occurrence ? ` (${target.part ?? name}, occurrence ${target.occurrence})` : ''}`;
  };
  if (value.tree?.selected) lines.push(`Tree selection: ${describe(value.tree.selected)}`);
  for (const target of value.tree?.hidden ?? []) lines.push(`Hidden: ${describe(target)}`);
  if (value.revisions) {
    const { report, from, to, fraction, faceSharing } = value.revisions;
    lines.push(from === to ? `Revision: ${report} / ${from} (stop)` :
      `Revision: ${report} / ${from} → ${to} · ${Math.round(fraction * 100)}%`);
    if (faceSharing === 'unsupported') lines.push('Revision stop face sharing unsupported (source absent from catalog)');
  }
  for (const section of value.sections)
    lines.push(`Section ${JSON.stringify(section.name)} (${section.by}, ${section.on ? 'on' : 'off'}): [${section.plane.join(',')}]`);
  const summary = `${lines.join('\n')}${value.omitted ? `; ${value.omitted} omitted` : ''}${
    value.unsupported ? `; ${value.unsupported} unsupported` : ''}`;
  // A single saved pick already has everything inspect --id needs. Keep the envelope
  // when it carries additional context (sections, references, hidden parts or other picks).
  const [group] = value.groups;
  const set = group?.entities[0];
  const pick = set?.ids[0];
  if (pick?.selection && value.groups.length === 1 && group.entities.length === 1 &&
      set.ids.length === 1 && !group.references.length && !value.sections.length &&
      !value.tree.selected && !value.tree.hidden.length && !value.revisions &&
      !value.omitted && !value.unsupported)
    return `${group.colour}: ${pick.instance ?? set.part}\n${JSON.stringify(pick.selection)}`;
  return `${summary}\n${JSON.stringify({ golf_selection: value })}`;
}

/** Whether `data` is within `sendToClaudeSession`'s bounds: 4 KiB of JSON, 64 entries a level. */
function sendable(data) {
  const within = (item, depth) => {
    if (depth > 9) return false;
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
 * @param {{ feed: object, viewer: object, presenter: object, status?: object }} share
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
  let sentSiteSelection = false;
  let postTimer;
  let posting = false;
  let lastPost = 0;
  const stale = new Set();
  const postURL = feed.host === 'local' ? feed.url('event') : feed.host === 'site' ? '/api/selection' : null;
  const dbClaim = claim(globalThis.claude?.use ? 'artifact:selection' : null);
  const postClaim = claim(postURL && `post:${postURL}`);
  async function drainPost() {
    if (posting || postPending === undefined || (disposed && postPending !== null)) return;
    if (feed.host === 'site' && feed.status?.kind !== 'live') return;
    const delay = disposed ? 0 : Math.max(0, 250 - (Date.now() - lastPost));
    if (delay) { postTimer = setTimeout(() => void drainPost(), delay); return; }
    posting = true;
    const next = postPending;
    postPending = undefined;
    lastPost = Date.now();
    if (feed.host === 'site') sentSiteSelection = next !== null;
    try {
      await writeIfOwner(postClaim, () => fetch(postURL, { method: 'POST', headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(feed.host === 'local' ? { action: 'selection', value: next } : next) }));
    } catch { /* Copy remains available when posting fails. */ }
    posting = false;
    if (postPending !== undefined) void drainPost();
  }
  function post(next) {
    if (!postURL) return;
    // The latest local edit waits for Live. Never clear a selection this tab did not send.
    postPending = feed.host === 'site' && next === null && !sentSiteSelection ? undefined : next;
    void drainPost();
  }

  const label = () => {
    const list = value?.groups.flatMap((group) => group.entities.flatMap((set) => set.ids.map((pick) => ({ ...pick, part: pick.instance ?? set.part })))) ?? [];
    const faces = list.filter((item) => item.id?.startsWith('Face')).length;
    if (!list.length) {
      const count = value?.groups.reduce((total, group) => total + group.references.length, 0) ?? 0;
      if (!count && value?.tree?.selected) return 'Tree selection';
      if (!count && value?.tree?.hidden?.length) return `${value.tree.hidden.length} hidden in the tree`;
      if (!count && value?.revisions) return 'Revision position';
      if (!count && value?.sections.length) return `${value.sections.length} ${value.sections.length === 1 ? 'section' : 'sections'}`;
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
    if (feed.host !== 'site' || value !== null) publish(null, true);
  }
  let sectionMoving = false;
  function refresh(immediate = false) {
    // A record made while the user drags a section would share a plane they have not let go of.
    // The drag's final change refreshes.
    if (sectionMoving) return;
    const next = awaitingModel || (presenter.catalogGeneration !== undefined && presenter.catalogGeneration !== feed.state.generation)
      ? null : record(viewer, feed, presenter, undefined, stale);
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
      for (const set of group.entities) {
        if (all || (set.artifact && presenter.current && presenter.current(set.artifact) !== set.fingerprint))
          for (const pick of set.ids) stale.add(faceKey(group.colour, { ...set, ...pick }));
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
        // A project viewer starts before its first catalog arrives. Its identities follow the
        // catalog directly; only a single-version presenter must wait for a replacement model.
        awaitingModel = presenter.catalogGeneration !== undefined ? presenter.catalogGeneration !== feed.state.generation :
          !presenter.identify && version === presenter.version && model === presenter.model;
      } else if (awaitingModel && (version !== presenter.version || model !== presenter.model)) {
        awaitingModel = false;
      }
      generation = feed.state.generation;
      if (presenter.catalogGeneration !== undefined && presenter.catalogGeneration === generation) awaitingModel = false;
      version = presenter.version;
      model = presenter.model;
      dropStale();
      refresh(true);
    } else if (awaitingModel && presenter.catalogGeneration !== undefined && presenter.catalogGeneration === generation) {
      awaitingModel = false;
      refresh(true);
    } else if (presenter.current && value?.groups.some((group) => group.entities.some((set) => set.artifact &&
        presenter.current(set.artifact) !== set.fingerprint))) {
      dropStale();
      refresh(true);
    }
  }
  let sendButton;
  const stop = feed.subscribe((_feed, change) => {
    check();
    if (change?.type === 'error') clear();
    if (change?.type === 'status' && feed.host === 'site' && feed.status?.kind === 'live')
      // An idle tab must not overwrite a selection made in another tab on connect.
      void drainPost();
  });
  const stopSelection = viewer.on('selectionchange', () => { check(); refresh(); });
  // A page may hide many parts in one task: the tree is read again once, after them.
  let treeQueued = false;
  const treeChanged = () => {
    if (treeQueued) return;
    treeQueued = true;
    queueMicrotask(() => { treeQueued = false; if (!disposed) { check(); refresh(); } });
  };
  const stopTree = viewer.on('treechange', treeChanged);
  let sectionQueued = false;
  const stopSections = viewer.on('sectionchange', ({ final }) => {
    sectionMoving = final !== true;
    if (final !== true || sectionQueued) return;
    sectionQueued = true;
    // An add event precedes the presenter's ownership registration. Read after it completes.
    queueMicrotask(() => {
      sectionQueued = false;
      if (!disposed) { check(); refresh(); }
    });
  });
  const stopPick = viewer.on('pick', ({ hits }) => {
    check();
    for (const hit of hits) {
      if (!hit.id) continue;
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
    if (next > visibilityRevision) { visibilityRevision = next; treeChanged(); }
  });
  const stopChange = viewer.on('change', () => check());
  const stopError = viewer.on('error', () => clear());
  const watch = setInterval(check, 100);
  const copy = async () => {
    if (!value) return;
    try {
      const full = record(viewer, feed, presenter, OPEN_LIMITS, stale);
      if (!full) return;
      await navigator.clipboard.writeText(copyLine(full));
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
    refresh: () => { check(); refresh(true); },
    dispose() {
      if (disposed) return;
      if (shares.get(viewer)?.handle === handle) shares.delete(viewer);
      stop(); stopSelection(); stopTree(); stopSections(); stopPick(); stopReferences?.(); stopVisibility(); stopChange(); stopError();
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
  if (viewer.userSectionState || presenter.sections?.length) refresh(true);
  return handle;
}

export function boundedRendererReason(error) {
  const text = String(error?.message ?? error).replace(/[\x00-\x1f\x7f]/g, ' ').trim() || 'Unknown renderer error';
  const bytes = new TextEncoder().encode(text);
  return new TextDecoder().decode(bytes.subarray(0, 1024)).replace(/\uFFFD$/, '');
}

export function rendererFailureMessage(reason, host, phase = 'other') {
  if (phase === 'context_lost')
    return 'The 3D view lost its WebGL context. Wait for it to recover, or reload the page.';
  if (phase === 'draw_timeout')
    return 'The 3D view is slow to draw these models. Wait for it, or reload the page.';
  if (phase !== 'context_create')
    return 'The 3D view failed. Reload the page. If it fails again, tell the agent.';
  if (host === 'artifact')
    return 'This app or browser cannot show the 3D view. Open this page in a browser with WebGL 2.';
  if (host === 'local')
    return 'This browser cannot show the 3D view. Try a browser with WebGL 2. For local stage problems, run `golf live status`, then `golf live open`.';
  return 'This browser cannot show the 3D view on this Site. Open the Site in a browser with WebGL 2. If it still fails, tell the agent.';
}

const viewerId = globalThis.crypto.randomUUID();
const agent = globalThis.navigator?.userAgent ?? '';
const client = `${/Claude\//i.test(agent) ? 'Claude' : /Electron\//i.test(agent) ? 'Electron' :
  /Edg\//i.test(agent) ? 'Edge' : /Chrome\//i.test(agent) ? 'Chrome' :
  /Firefox\//i.test(agent) ? 'Firefox' : /Safari\//i.test(agent) ? 'Safari' : 'Unknown'} / ${
  /Windows/i.test(agent) ? 'Windows' : /Mac OS|Macintosh/i.test(agent) ? 'macOS' :
  /Android/i.test(agent) ? 'Android' : /iPhone|iPad/i.test(agent) ? 'iOS' :
  /Linux/i.test(agent) ? 'Linux' : 'Unknown'}`;

/** Record model visibility and the latest failure in the artifact owner's documents. */
export function runtimeAcknowledgement(feed) {
  const db = feed.host === 'artifact' && globalThis.claude?.use ? globalThis.claude.use('db') : null;
  const runtimeClaim = claim(db ? 'artifact:runtime' : null);
  // Each result is tied to the generation and the version actually presented.
  let acknowledged = null;
  let writing = false;
  let desired = null;
  let disposed = false;
  let retryTimer;
  let retryDelay = 1000;
  const noPermission = (error) =>
    /permission.denied|permission denied|no write permission|forbidden|unauthorized/i.test(
      `${error?.code ?? ''} ${error?.message ?? error}`,
    );
  let ownFailure = null;
  const same = (a, b) => a?.generation === b?.generation && a?.version === b?.version &&
    a?.catalog === b?.catalog && a?.expectedCount === b?.expectedCount &&
    JSON.stringify(a?.models) === JSON.stringify(b?.models) &&
    JSON.stringify(a?.renderer) === JSON.stringify(b?.renderer) &&
    a?.phase === b?.phase && JSON.stringify(a?.webgl2) === JSON.stringify(b?.webgl2);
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
  /**
   * @param {{ status: string, error: string | null } | null} [renderer] The stage's health.
   * @param {string} [phase] Where a renderer failure happened: `context_create`, `context_lost`, `draw_timeout` or `other`.
   * @param {{ available: boolean | null, status_message: string | null }} [webgl2] The WebGL 2 check's result.
   */
  function acknowledge(version, catalog, models, expectedCount, renderer = null, generation = feed.state.generation ?? null,
    phase = 'other', webgl2 = { available: null, status_message: null }) {
    if (!db || disposed) return;
    desired = { generation, version, catalog, models, expectedCount, renderer, phase, webgl2 };
    clearTimeout(retryTimer);
    retryDelay = 1000;
    if (writing || same(acknowledged, desired)) return;
    void writeResult();
  }
  acknowledge.dispose = () => {
    disposed = true;
    desired = null;
    clearTimeout(retryTimer);
  };
  async function writeResult() {
    writing = true;
    const result = desired;
    try {
      for (let attempt = 0; attempt < 3; attempt++) {
        if (disposed || !same(result, desired)) break;
        try {
          const database = await bounded(db);
          if (!database) throw new Error('No write permission');
          if (disposed || !same(result, desired)) break;
          const count = result.models ? Object.keys(result.models).length : null;
          const loaded = count === null ? result.version != null : count > 0;
          const partial = count !== null && count < result.expectedCount;
          if (disposed) break;
          const failed = result.renderer?.status === 'failed';
          const record = {
            loaded,
            status: failed ? 'failed' : partial ? 'partial' : loaded ? 'model_shown' : 'ready_no_model',
            at: Date.now(), viewer_id: viewerId, client, webgl2: result.webgl2,
            generation: result.generation, renderer: result.renderer,
            ...(failed ? { renderer_message: rendererFailureMessage(result.renderer.error, feed.host, result.phase) } : {}),
            ...(result.catalog ? { catalog_id: result.catalog, models: result.models } : { version: result.version }),
          };
          const written = await writeIfOwner(runtimeClaim, async () => {
            if (failed) {
              ownFailure = { viewer_id: viewerId, failed_at: Date.now() };
              await database.doc('golf_context/runtime_failure').set({
                golf_runtime: { ...record, phase: result.phase, ...ownFailure },
              });
            } else if (ownFailure) {
              const failureDoc = database.doc('golf_context/runtime_failure');
              const snapshot = await failureDoc.get();
              const stored = snapshot?.data()?.golf_runtime;
              if (stored?.viewer_id === ownFailure.viewer_id && stored?.failed_at === ownFailure.failed_at)
                await failureDoc.set({ golf_runtime: { ...stored, recovered_at: Date.now() } });
              ownFailure = null;
            }
            await database.doc('golf_context/runtime').set({ golf_runtime: record });
          });
          if (!written) break;
          acknowledged = result;
          retryDelay = 1000;
          break;
        } catch (error) {
          if (noPermission(error)) {
            console.warn('Stage acknowledgement: no write permission', error);
            break;
          }
          if (attempt === 2) {
            console.error('Stage acknowledgement write failed', error);
          } else await new Promise((resolve) => setTimeout(resolve, 150 * 2 ** attempt));
        }
      }
    } finally {
      writing = false;
      if (disposed || same(acknowledged, desired)) return;
      if (!same(result, desired)) void writeResult();
      else {
        retryTimer = setTimeout(() => { retryTimer = null; void writeResult(); }, retryDelay);
        retryDelay = Math.min(retryDelay * 2, 5000);
      }
    }
  }
  return acknowledge;
}
