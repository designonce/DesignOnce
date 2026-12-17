// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Presents an `assembly_comparison` report (schema 2) in the project viewer: an overview that
// colours matched placements by status, and the material details the agent prepared for chosen
// matches. Geometry is loaded by the project viewer; this file only changes display layers.

const STATUSES = ['unchanged', 'added', 'removed', 'modified', 'moved', 'uncertain'];
// One colour per leaf: the first status in this list that the placement has.
const PRECEDENCE = ['uncertain', 'removed', 'added', 'modified', 'moved'];
export const COMPARISON_COLOURS = Object.freeze({
  added: '#2e9e44',
  removed: '#d1363a',
  modified: '#e8871e',
  moved: '#2f6fd6',
  uncertain: '#e3c21a',
  common: '#9aa5b1',
  // The outline of members of a proposed split, merge or replacement; their fill keeps the status.
  proposed: '#7b3fc4',
});
const RELATIONSHIPS = ['one_to_one', 'split', 'merge', 'added', 'removed'];
const HYPOTHESES = ['split', 'merge', 'replacement'];
const DETAIL_STATUSES = ['exact', 'mesh', 'failed'];
const ROLES = ['removed', 'added', 'common'];
const SIDES = ['after', 'before'];
const LAYER = 'assembly-comparison';
const HELPERS = 'assembly-comparison-helpers';
export const OLD_COMPARISON_MESSAGE = 'This assembly comparison was made by an older golf. Run golf analyse again.';
export const oldComparison = (report) => Object.hasOwn(report?.summary ?? {}, 'assembly_comparison') &&
  report.summary.assembly_comparison?.schema !== 2;

const text = (value) => typeof value === 'string' && value.length > 0;
const finite = (value) => typeof value === 'number' && Number.isFinite(value);
const occurrence = (value) => value != null && typeof value === 'object' && text(value.root) &&
  Array.isArray(value.path) && value.path.every(text);
const occurrences = (value) => Array.isArray(value) && value.every(occurrence);
const nullable = (value, check) => value == null || check(value);

function validSide(side) {
  return side != null && text(side.input) && text(side.label) && text(side.artifact) && text(side.fingerprint);
}

function validImport(evidence) {
  return evidence == null || (typeof evidence.is_complete === 'boolean' &&
    Number.isSafeInteger(evidence.faces_skipped) && evidence.faces_skipped >= 0 &&
    Array.isArray(evidence.warnings) && evidence.warnings.every((w) => typeof w === 'string') &&
    // Warnings that come from validated void repairs; it cannot exceed the warnings.
    nullable(evidence.repairs, (r) => Number.isSafeInteger(r) && r >= 0 && r <= evidence.warnings.length));
}

/** Whether an import's evidence leaves absences provisional: repaired voids alone do not. */
function provisional(evidence) {
  return !evidence.is_complete || evidence.faces_skipped > 0 ||
    evidence.warnings.length > (evidence.repairs ?? 0);
}

function validHypothesis(hypothesis) {
  return hypothesis != null && HYPOTHESES.includes(hypothesis.kind) &&
    occurrences(hypothesis.before) && occurrences(hypothesis.after) &&
    hypothesis.before.length + hypothesis.after.length > 0 &&
    nullable(hypothesis.reasons, (r) => Array.isArray(r) && r.every((v) => typeof v === 'string'));
}

function validView(view) {
  if (view == null || view.regions == null || !ROLES.every((role) => occurrences(view.regions[role] ?? [])) ||
      !occurrences(view.replaces ?? [])) return false;
  // A detail without material on either side has no overlay; one with regions needs it.
  const empty = ROLES.every((role) => !(view.regions[role] ?? []).length);
  return empty ? view.overlay === null || text(view.overlay) : text(view.overlay);
}

/**
 * A report's `assembly_comparison` metadata when the comparison can be presented against
 * `catalog`, else null. Fails closed: a stale, failed, future or malformed report, or one whose
 * compared models are not the catalog's current builds, is not presented.
 */
export function assemblyComparisonReport(report, catalog) {
  if (report?.status !== 'complete' || report.error || report.stale_inputs?.length) return null;
  const meta = report.summary?.assembly_comparison;
  if (meta?.schema !== 2 || !Number.isSafeInteger(meta.created_at)) return null;
  if (!validSide(meta.before) || !validSide(meta.after)) return null;
  for (const side of SIDES) {
    if (catalog?.models?.[meta[side].artifact]?.fingerprint !== meta[side].fingerprint) return null;
  }
  const transform = meta.frame?.after_to_before;
  if (!Array.isArray(transform) || transform.length !== 16 || !transform.every(finite) ||
      !['identity', 'transform', 'anchor'].includes(meta.frame.source)) return null;
  if (!validImport(meta.import?.before) || !validImport(meta.import?.after)) return null;
  if (!Array.isArray(meta.placements) || !Array.isArray(meta.details) ||
      !nullable(meta.issues, (v) => Array.isArray(v) && v.every((i) => typeof i === 'string'))) return null;
  const details = new Set();
  for (const detail of meta.details) {
    if (!text(detail?.id) || details.has(detail.id) || !DETAIL_STATUSES.includes(detail.status) ||
        !Array.isArray(detail.placements) || !detail.placements.length || !detail.placements.every(text) ||
        !nullable(detail.totals, (t) => ['common', 'removed', 'added', 'net'].every((k) => finite(t[k]))) ||
        !nullable(detail.error, (e) => typeof e === 'string') ||
        !nullable(detail.deviation, finite) ||
        !nullable(detail.skipped, (n) => Number.isSafeInteger(n) && n >= 0) ||
        !nullable(detail.ignored, (n) => Number.isSafeInteger(n) && n >= 0)) return null;
    if (detail.status === 'failed' ? !text(detail.error) : detail.totals == null) return null;
    const views = detail.views ?? {};
    if (typeof views !== 'object' || Object.keys(views).some((side) => !SIDES.includes(side)) ||
        !Object.values(views).every(validView)) return null;
    details.add(detail.id);
  }
  const placements = new Set();
  for (const placement of meta.placements) {
    if (!text(placement?.id) || placements.has(placement.id) ||
        !nullable(placement.before, occurrence) || !nullable(placement.after, occurrence) ||
        !Object.hasOwn(placement, 'after_to_before') ||
        !(placement.after_to_before === null ||
          (Array.isArray(placement.after_to_before) && placement.after_to_before.length === 16 &&
            placement.after_to_before.every(finite))) ||
        (placement.before == null && placement.after == null) ||
        !Array.isArray(placement.statuses) || !placement.statuses.length ||
        !placement.statuses.every((s) => STATUSES.includes(s)) ||
        !RELATIONSHIPS.includes(placement.relationship) ||
        !nullable(placement.group, text) || !nullable(placement.aligned_by, text) ||
        !nullable(placement.detail, (d) => details.has(d)) ||
        !nullable(placement.confirmed, (c) => typeof c === 'boolean') ||
        !nullable(placement.label, text) ||
        !nullable(placement.movement, (m) => finite(m.translation) && finite(m.rotation) &&
          nullable(m.orientation_uncertain, (u) => typeof u === 'boolean')) ||
        !nullable(placement.reasons, (r) => Array.isArray(r) && r.every((v) => typeof v === 'string'))) return null;
    placements.add(placement.id);
  }
  for (const detail of meta.details) if (!detail.placements.every((id) => placements.has(id))) return null;
  if (!nullable(meta.hypotheses, (h) => Array.isArray(h) && h.every(validHypothesis))) return null;
  for (const side of SIDES) {
    const context = meta.contexts?.[side];
    if (context == null) continue;
    if (!nullable(context.overlay, text) || typeof (context.placements ?? {}) !== 'object' ||
        Object.entries(context.placements ?? {}).some(([id, refs]) => !placements.has(id) || !occurrences(refs)))
      return null;
  }
  return meta;
}

/**
 * The revision slider's stops and pair for a comparison that `assemblyComparisonReport` accepted,
 * else null. The stops are the whole before and after models. Between them, unchanged placements
 * are shared material when aligned and unchanged; changed placements use prepared before regions
 * when aligned, or whole parts otherwise. Added placements with an inherited fit remain added
 * regions, but their after leaves move into the before frame at every slider position.
 * `findSource(artifact)` gives a drawn catalog model and `findOverlay(report, name)` a drawn overlay
 * of report `name`. Returns
 * `{ stops, pair, overlays, moves }`. The moves place aligned after occurrences in the before
 * world while the comparison is shown; the frame move applies too when non-identity.
 */
export function comparisonRevision(name, meta, findSource, findOverlay) {
  const models = { before: findSource(meta.before.artifact), after: findSource(meta.after.artifact) };
  if (!models.before || !models.after) return null;
  const resolved = new Map();
  const leaves = (model, refs) => {
    const out = [];
    if (!resolved.has(model)) resolved.set(model, new Map());
    const cache = resolved.get(model);
    for (const ref of refs) {
      const key = JSON.stringify([ref.root, ref.path]);
      if (!cache.has(key)) {
        try { cache.set(key, model.resolveOccurrence(ref)); } catch { return null; }
      }
      const found = cache.get(key);
      if (!found?.length) return null;
      for (const leaf of found) out.push(leaf);
    }
    return out;
  };
  const roles = { common: [], removed: [], added: [] };
  const seen = { common: new Set(), removed: new Set(), added: new Set() };
  const leafKey = (leaf) => `${leaf.model?.name ?? leaf.name}\u0000${leaf.path ?? ''}`;
  const add = (role, leaves) => {
    for (const leaf of leaves) {
      const key = leafKey(leaf);
      if (!seen[role].has(key)) {
        seen[role].add(key);
        roles[role].push(leaf);
      }
    }
  };
  const overlays = new Set();
  const totals = { common: 0, removed: 0, added: 0, net: 0 };
  let method = 'exact';
  let deviation = null;
  // A detail's regions are in the before frame. Only aligned placements can use them.
  const placements = new Map(meta.placements.map((placement) => [placement.id, placement]));
  const details = new Map(meta.details.map((detail) => [detail.id, detail]));
  const drawn = new Set();
  const covered = new Set();
  for (const detail of meta.details) {
    const view = detail.views?.before;
    if (detail.status === 'failed' || !view?.overlay ||
        !(view.regions.removed?.length || view.regions.added?.length) ||
        !detail.placements.every((id) => placements.get(id)?.after_to_before)) continue;
    const overlay = findOverlay(name, view.overlay);
    if (!overlay) return null;
    for (const role of ROLES) {
      const regions = leaves(overlay, view.regions[role] ?? []);
      if (!regions) return null;
      add(role, regions);
    }
    overlays.add(view.overlay);
    drawn.add(detail.id);
    for (const key of Object.keys(totals)) totals[key] += detail.totals[key];
    if (detail.status === 'mesh') {
      method = 'mesh';
      deviation = Math.max(deviation ?? 0, detail.deviation ?? 0);
    }
  }
  const moves = [];
  for (const placement of meta.placements) {
    const before = placement.before ? leaves(models.before, [placement.before]) : [];
    const after = placement.after ? leaves(models.after, [placement.after]) : [];
    if (!before || !after) return null;
    for (const leaf of before) covered.add(leafKey(leaf));
    if (placement.after_to_before) for (const object of after)
      moves.push({ object, transform: [...placement.after_to_before] });
    if (placement.after_to_before && placement.detail && drawn.has(placement.detail)) continue;
    const detail = details.get(placement.detail);
    const noChange = detail?.status !== 'failed' && detail?.views?.before &&
      !(detail.views.before.regions.removed?.length || detail.views.before.regions.added?.length);
    if (placement.after_to_before &&
        (noChange || placement.statuses.every((status) => status === 'unchanged')) &&
        before.length && after.length)
      add('common', before);
    else {
      add('removed', before);
      add('added', after);
    }
  }
  // Focused comparisons omit unexamined placements. Keep their before geometry solid.
  models.before.traverse?.((node) => {
    if (node.part && !covered.has(leafKey(node)))
      add('common', [node]);
  });
  const stop = (side) => {
    const model = models[side];
    let part = false;
    model.traverse?.((node) => { part ||= Boolean(node.part); });
    if (!part) return null;
    // No base colour: each part's regions keep that part's own colour through the transition.
    return { key: side, label: meta[side].label, objects: [model] };
  };
  const stops = [stop('before'), stop('after')];
  if (stops.includes(null)) return null;
  // Assemblies with the same name are told apart by the side they are.
  if (stops[0].label === stops[1].label) {
    stops[0].label = 'Before';
    stops[1].label = 'After';
  }
  const transform = meta.frame.after_to_before;
  const identity = transform.every((value, i) => Math.abs(value - (i % 5 === 0 ? 1 : 0)) < 1e-12);
  return {
    stops,
    pair: { ...roles, method, fallback: null, deviation, ignored: 0, totals },
    overlays,
    moves: [...(!identity ? [{ object: models.after, transform: [...transform] }] : []), ...moves],
  };
}

const other = (side) => (side === 'after' ? 'before' : 'after');

function leafColour(statuses) {
  return PRECEDENCE.find((status) => statuses.includes(status));
}

function describeMovement(movement) {
  if (!movement) return '';
  // A symmetric part has no single rotation; its angle is not claimed.
  if (movement.orientation_uncertain) return `moved ${movement.translation.toPrecision(3)} mm, orientation uncertain`;
  const degrees = (movement.rotation * 180) / Math.PI;
  return `moved ${movement.translation.toPrecision(3)} mm, ${degrees.toPrecision(3)}°`;
}

const sameRef = (a, b) => a != null && b != null && a.root === b.root &&
  a.path.length === b.path.length && a.path.every((id, i) => id === b.path[i]);

function placementLabel(placement) {
  if (placement.label) return placement.label;
  const ref = placement.after ?? placement.before;
  return ref.path.length ? ref.path.join(' / ') : ref.root;
}

/**
 * Bind published assembly comparison reports to the viewer. `findModel(artifact)` returns the
 * drawn catalog model; `findOverlay(report, name)` a drawn report overlay. Both return undefined
 * when the geometry is not the catalog's current one.
 */
export function createAssemblyComparison({ viewer, stage, catalog, findModel, findOverlay }) {
  let disposed = false;
  let selected = null;
  let explicitSelection = false;
  let mode = 'overview';
  let context = 'after';
  let bound = null;
  const suspended = new Set();
  const activeListeners = new Set();
  let wasActive = false;

  const panel = document.createElement('aside');
  panel.className = 'golf-assembly-comparison';
  panel.setAttribute('aria-label', 'Assembly comparison');
  panel.style.cssText = 'position:absolute;top:12px;right:12px;z-index:5;max-width:min(26rem,45%);max-height:70%;overflow:auto;padding:8px;background:rgba(255,255,255,0.94);color:#263747;border:1px solid #c5ccd3;border-radius:6px;font:13px system-ui,sans-serif';
  panel.hidden = true;
  const picker = document.createElement('select');
  picker.setAttribute('aria-label', 'Comparison report');
  picker.className = 'golf-comparison-picker';
  const controls = document.createElement('div');
  controls.className = 'golf-comparison-controls';
  const button = (label, onClick) => {
    const element = document.createElement('button');
    element.type = 'button';
    element.textContent = label;
    element.addEventListener('click', onClick);
    return element;
  };
  const modeButtons = {
    overview: button('Overview', () => setView({ mode: 'overview' })),
    details: button('Details', () => setView({ mode: 'details' })),
    // Off returns the scene to the user's own visibility and lets a revision slider draw.
    off: button('Off', () => setView({ mode: 'off' })),
  };
  modeButtons.off.setAttribute('aria-label', 'Turn the comparison off');
  const contextButtons = {
    after: button('After', () => setView({ context: 'after' })),
    before: button('Before', () => setView({ context: 'before' })),
  };
  controls.append(modeButtons.overview, modeButtons.details, modeButtons.off, contextButtons.after, contextButtons.before);
  const notices = document.createElement('ul');
  notices.className = 'golf-comparison-notices';
  const totals = document.createElement('p');
  totals.className = 'golf-comparison-totals';
  const proposals = document.createElement('ul');
  proposals.className = 'golf-comparison-proposals';
  proposals.style.cssText = 'list-style:none;padding:0;margin:4px 0 0';
  const list = document.createElement('ul');
  list.className = 'golf-comparison-placements';
  list.style.cssText = 'list-style:none;padding:0;margin:4px 0 0';
  panel.append(picker, controls, notices, totals, proposals, list);
  stage.append(panel);

  // Overlays of every comparison report stay hidden unless the active view draws them, also for
  // reports this file rejects: their regions are not ordinary geometry.
  const helperRows = (active) => {
    const rows = [];
    for (const [name, report] of Object.entries(catalog.reports ?? {})) {
      if (!Object.hasOwn(report.summary ?? {}, 'assembly_comparison')) continue;
      for (const key of Object.keys(report.overlays ?? {})) {
        const model = findOverlay(name, key);
        if (model && (suspended.size || !active.has(JSON.stringify([name, key]))))
          rows.push({ target: model, style: { hidden: true } });
      }
    }
    return rows;
  };

  // Resolves every leaf of each reference; any reference without leaves makes the set unusable.
  const leaves = (model, refs) => {
    const out = [];
    for (const ref of refs) {
      let found;
      try { found = model.resolveOccurrence(ref); } catch { return null; }
      if (!found.length) return null;
      out.push(...found);
    }
    return out;
  };

  /** Resolves the chosen report against the drawn geometry. Problems are kept, not thrown. */
  const bind = (name, report, meta) => {
    const models = { before: findModel(meta.before.artifact), after: findModel(meta.after.artifact) };
    if (!models.before || !models.after)
      return { name, report, meta, error: 'The compared models are not loaded.' };
    const placements = new Map();
    const problems = [];
    for (const placement of meta.placements) {
      const sides = {};
      for (const side of SIDES) {
        if (!placement[side]) continue;
        const found = leaves(models[side], [placement[side]]);
        if (!found) problems.push(`${placementLabel(placement)} was not found in the ${side} model.`);
        sides[side] = found ?? [];
      }
      placements.set(placement.id, { placement, sides, context: {} });
    }
    const contexts = {};
    for (const side of SIDES) {
      const entry = meta.contexts?.[side];
      if (!entry?.overlay) continue;
      const overlay = findOverlay(name, entry.overlay);
      if (!overlay) { problems.push(`The ${side} view's added or removed parts are not loaded.`); continue; }
      contexts[side] = { overlay, key: JSON.stringify([name, entry.overlay]) };
      for (const [id, refs] of Object.entries(entry.placements ?? {})) {
        const found = leaves(overlay, refs);
        if (!found) problems.push(`${placementLabel(placements.get(id).placement)} is missing from the ${side} view.`);
        placements.get(id).context[side] = found ?? [];
      }
    }
    const details = new Map();
    for (const detail of meta.details) {
      const views = {};
      for (const side of SIDES) {
        const view = detail.views?.[side];
        if (!view || detail.status === 'failed') continue;
        // No overlay: a detail whose regions are all empty, so nothing is drawn but the hide.
        const overlay = view.overlay === null ? null : findOverlay(name, view.overlay);
        const regions = {};
        let error = overlay || view.overlay === null ? null : 'its geometry is not loaded';
        for (const role of ROLES) {
          if (error) break;
          regions[role] = overlay ? leaves(overlay, view.regions[role] ?? []) : [];
          if (!regions[role]) error = `its ${role} region is missing`;
        }
        const replaces = error ? null : leaves(models[side], view.replaces ?? []);
        if (!error && !replaces) error = `a part it replaces is missing from the ${side} model`;
        views[side] = error ? { error }
          : { overlay, key: overlay ? JSON.stringify([name, view.overlay]) : null, regions, replaces };
      }
      details.set(detail.id, { detail, views });
    }
    // A proposed group's members, by side, as the placements that hold them. A member resolves to
    // the leaves that draw it in each view: in its own model, its counterpart's, or the overlay.
    const hypotheses = (meta.hypotheses ?? []).map((hypothesis, index) => {
      const members = [];
      for (const side of SIDES) for (const ref of hypothesis[side]) {
        const entry = [...placements.values()].find(({ placement }) => sameRef(placement[side], ref));
        if (!entry) problems.push(`A proposed ${hypothesis.kind} names a ${side} part that is not in the comparison.`);
        else members.push({ side, entry });
      }
      return { id: `h${index}`, hypothesis, members };
    });
    return { name, report, meta, models, placements, contexts, details, hypotheses, problems };
  };

  // Hidden by the user: the leaf, an ancestor or its model. Display layers do not change these.
  const userHidden = (leaf) => {
    if (leaf.model?.hidden) return true;
    const parts = String(leaf.path ?? '').split('/').filter(Boolean);
    for (let i = parts.length; i > 0; i--) {
      try { if (leaf.model.node(`/${parts.slice(0, i).join('/')}`).hidden) return true; } catch {}
    }
    return false;
  };

  const detailState = (entry, side) => {
    if (entry.detail.status === 'failed') return 'failed';
    const view = entry.views[side];
    // Totals without a drawable view: the regions could not be made into geometry.
    if (!view) {
      const none = !Object.keys(entry.views).length;
      return none && (entry.detail.error || entry.detail.skipped) ? 'unavailable' : 'not-prepared';
    }
    if (view.error) return 'unavailable';
    // A detail stands in for its parts: when the user hides one, the detail is hidden as well.
    return view.replaces.some(userHidden) ? 'hidden' : 'shown';
  };

  /** The leaves that draw a placement in the current view. */
  const drawnLeaves = (entry) => [...(entry.sides[context] ?? []), ...(entry.context[context] ?? [])];

  const isActive = () => Boolean(bound && !bound.error && mode !== 'off' && !suspended.size);
  const notifyActive = () => {
    const now = isActive();
    if (now === wasActive) return;
    wasActive = now;
    for (const listener of activeListeners) listener(now);
  };

  const paint = () => {
    if (disposed) return;
    const active = new Set();
    const rows = [];
    if (isActive()) {
      // Keyed by model and path: a later style for a node adds to its earlier one.
      const byNode = new Map();
      const put = (target, style) => {
        const key = `${target.model?.name ?? target.name}\u0000${target.path ?? ''}`;
        byNode.set(key, { target, style: { ...byNode.get(key)?.style, ...style } });
      };
      const shown = bound.models[context];
      const hiddenModel = bound.models[other(context)];
      if (hiddenModel !== shown) put(hiddenModel, { hidden: true });
      // An active overlay shows only the leaves this view claims, so one overlay can hold the
      // regions of several details and views.
      const showOverlay = (overlay, key) => {
        if (active.has(key)) return;
        active.add(key);
        put(overlay, { hidden: true });
      };
      const overlay = bound.contexts[context];
      if (overlay) showOverlay(overlay.overlay, overlay.key);
      for (const { placement, sides, context: drawn } of bound.placements.values()) {
        const colour = COMPARISON_COLOURS[leafColour(placement.statuses)];
        for (const leaf of drawn[context] ?? []) put(leaf, colour ? { color: colour } : {});
        if (colour) for (const leaf of sides[context] ?? []) put(leaf, { color: colour });
      }
      for (const { members } of bound.hypotheses)
        for (const { entry } of members) for (const leaf of drawnLeaves(entry))
          put(leaf, { outline: COMPARISON_COLOURS.proposed });
      if (mode === 'details') {
        for (const entry of bound.details.values()) {
          if (detailState(entry, context) !== 'shown') continue;
          const view = entry.views[context];
          if (view.overlay) showOverlay(view.overlay, view.key);
          for (const leaf of view.replaces) put(leaf, { hidden: true });
          for (const role of ROLES) for (const leaf of view.regions[role])
            put(leaf, role === 'common'
              ? { color: COMPARISON_COLOURS.common, faceOpacity: 0.35 }
              : { color: COMPARISON_COLOURS[role] });
        }
      }
      rows.push(...byNode.values());
    }
    try {
      viewer.setDisplayLayer(HELPERS, helperRows(active));
      viewer.setDisplayLayer(LAYER, rows.length ? rows : null);
    } catch (error) {
      // A model replaced since the last bind; the next update binds the new geometry.
      viewer.setDisplayLayer(LAYER, null);
      console.warn('Assembly comparison display could not be applied', error);
    }
    stage.dataset.comparison = !bound ? 'none' : bound.error ? 'unavailable' : mode;
    stage.dataset.comparisonContext = context;
    notifyActive();
  };

  const render = () => {
    picker.hidden = picker.options.length < 2;
    notices.replaceChildren();
    totals.textContent = '';
    list.replaceChildren();
    proposals.replaceChildren();
    panel.hidden = !bound;
    if (!bound) return;
    for (const [key, element] of Object.entries(modeButtons)) element.setAttribute('aria-pressed', String(mode === key));
    if (bound.error) {
      const item = document.createElement('li');
      item.dataset.kind = 'error';
      item.textContent = bound.error;
      notices.append(item);
      return;
    }
    const sameName = bound.meta.before.label === bound.meta.after.label;
    const sideLabel = (side) => sameName ? (side === 'before' ? 'Before' : 'After') : bound.meta[side].label;
    for (const [key, element] of Object.entries(contextButtons)) {
      element.setAttribute('aria-pressed', String(context === key));
      element.textContent = sideLabel(key);
      element.title = `Show the comparison in the ${key} assembly`;
    }
    const notice = (message, kind = 'warning') => {
      const item = document.createElement('li');
      item.dataset.kind = kind;
      item.textContent = message;
      notices.append(item);
    };
    if (bound.error) { notice(bound.error, 'error'); return; }
    for (const side of SIDES) {
      const evidence = bound.meta.import?.[side];
      if (!evidence) continue;
      const label = sideLabel(side);
      if (provisional(evidence))
        notice(`${label} import is incomplete (${evidence.is_complete ? 'complete' : 'not complete'}, ${evidence.faces_skipped} faces skipped, ${evidence.warnings.length} warnings): absences are provisional.`);
      else if (evidence.repairs)
        notice(`${label} import repaired ${evidence.repairs} void${evidence.repairs === 1 ? '' : 's'} and validated them; absences are not provisional.`, 'info');
      const shown = evidence.warnings.slice(0, 5);
      for (const warning of shown) notice(`${label} import: ${warning}`);
      if (evidence.warnings.length > shown.length)
        notice(`${label} import: ${evidence.warnings.length - shown.length} more warnings.`);
    }
    if (bound.meta.frame.source !== 'identity') notice(`Assembly frames aligned by ${bound.meta.frame.source === 'anchor' ? 'a stationary reference pair' : 'a supplied transform'}.`, 'info');
    if (bound.meta.issues?.length) {
      const item = document.createElement('li');
      const details = document.createElement('details');
      const heading = document.createElement('summary');
      heading.textContent = `${bound.meta.issues.length} comparison issue${bound.meta.issues.length === 1 ? '' : 's'}`;
      const issues = document.createElement('ul');
      for (const issue of bound.meta.issues) {
        const row = document.createElement('li');
        row.textContent = issue;
        issues.append(row);
      }
      details.append(heading, issues);
      item.append(details);
      notices.append(item);
    }
    for (const problem of bound.problems) notice(problem, 'error');
    // Totals add only details that produced values; others are counted, never treated as zero.
    let sum = { removed: 0, added: 0, net: 0 };
    let counted = 0;
    let excluded = 0;
    for (const entry of bound.details.values()) {
      const state = detailState(entry, context);
      if (entry.detail.totals && state !== 'failed') {
        counted += 1;
        for (const key of Object.keys(sum)) sum[key] += entry.detail.totals[key];
      } else excluded += 1;
      if (entry.detail.status === 'mesh')
        notice(`Detail ${entry.detail.id} uses a mesh fallback${entry.detail.deviation == null ? '' : ` (accuracy ±${entry.detail.deviation.toPrecision(2)} mm)`}.`);
      if (state === 'failed') notice(`Detail ${entry.detail.id} failed: ${entry.detail.error}`, 'error');
      if (state === 'unavailable') {
        const reason = entry.views[context]?.error ?? entry.detail.error ??
          `${entry.detail.skipped} of its regions could not be drawn`;
        notice(`Detail ${entry.detail.id} cannot be shown: ${reason.replace(/\.$/, '')}.`, 'error');
      } else if (entry.detail.skipped && state === 'shown' && mode === 'details')
        notice(`Detail ${entry.detail.id} is drawn without ${entry.detail.skipped} region${entry.detail.skipped === 1 ? '' : 's'} that could not be made into geometry; its totals include them.`);
      if (state === 'hidden' && mode === 'details') notice(`Detail ${entry.detail.id} is hidden with a part you hid.`, 'info');
    }
    if (counted || excluded)
      totals.textContent = `${counted} detail${counted === 1 ? '' : 's'}: removed ${sum.removed.toPrecision(4)} mm³, added ${sum.added.toPrecision(4)} mm³, net ${sum.net.toPrecision(4)} mm³` +
        (excluded ? `; ${excluded} without values excluded` : '');
    else totals.textContent = 'No material details were requested. Missing details are not evidence of zero change.';
    const focus = (targets) => {
      if (!targets.length) return;
      viewer.select(targets);
      const boxes = targets.map((t) => t.bounds()).filter(Boolean);
      if (boxes.length) viewer.camera.fit({ bounds: () => ({
        min: [0, 1, 2].map((i) => Math.min(...boxes.map((b) => b.min[i]))),
        max: [0, 1, 2].map((i) => Math.max(...boxes.map((b) => b.max[i]))),
      }) });
    };
    // Proposed groups are evidence for review, not confirmed changes.
    const memberOf = new Map();
    for (const { id, hypothesis, members } of bound.hypotheses) {
      const item = document.createElement('li');
      item.className = 'golf-comparison-proposal';
      item.dataset.hypothesis = id;
      const names = (side) => members.filter((m) => m.side === side).map((m) => placementLabel(m.entry.placement)).join(' + ') || 'nothing';
      const label = document.createElement('button');
      label.type = 'button';
      label.className = 'golf-comparison-focus';
      label.style.cssText = `all:unset;cursor:pointer;border-bottom:2px solid ${COMPARISON_COLOURS.proposed}`;
      label.textContent = `Potential ${hypothesis.kind} (not confirmed): ${names('before')} → ${names('after')}`;
      const targets = [...new Set(members.flatMap((m) => drawnLeaves(m.entry)))];
      label.disabled = !targets.length;
      label.addEventListener('click', () => focus(targets));
      item.append(label);
      if (hypothesis.reasons?.length) item.title = hypothesis.reasons.join('\n');
      proposals.append(item);
      for (const { entry } of members) memberOf.set(entry.placement.id, `${hypothesis.kind} ${id}`);
    }
    for (const { placement, sides, context: drawn } of bound.placements.values()) {
      const item = document.createElement('li');
      item.className = 'golf-comparison-placement';
      item.dataset.placement = placement.id;
      item.dataset.statuses = placement.statuses.join(' ');
      const swatch = document.createElement('span');
      const colour = COMPARISON_COLOURS[leafColour(placement.statuses)];
      swatch.style.cssText = `display:inline-block;width:10px;height:10px;margin-right:6px;border:1px solid #7a8794;background:${colour ?? 'transparent'}`;
      const label = document.createElement('button');
      label.type = 'button';
      label.className = 'golf-comparison-focus';
      label.style.cssText = 'all:unset;cursor:pointer';
      label.textContent = placementLabel(placement);
      // In details, a shown detail replaces the placement's leaves with its regions: select those.
      const view = placement.detail && mode === 'details' &&
        detailState(bound.details.get(placement.detail), context) === 'shown'
        ? bound.details.get(placement.detail).views[context] : null;
      const targets = view ? ROLES.flatMap((role) => view.regions[role])
        : [...(sides[context] ?? []), ...(drawn[context] ?? [])];
      label.disabled = !targets.length;
      label.addEventListener('click', () => focus(targets));
      const facts = [placement.statuses.join(', ')];
      if (placement.relationship === 'split' || placement.relationship === 'merge') {
        // Confirmed by a manual assignment or verified geometry, whether or not a detail exists.
        const confirmed = placement.confirmed === true;
        facts.push(`${confirmed ? '' : 'potential '}${placement.relationship}${placement.group ? ` (${placement.group})` : ''}`);
      }
      if (memberOf.has(placement.id)) facts.push(`member of potential ${memberOf.get(placement.id)}`);
      if (placement.movement) facts.push(describeMovement(placement.movement));
      if (placement.detail) facts.push(`detail: ${detailState(bound.details.get(placement.detail), context).replace('-', ' ')}`);
      else facts.push('detail: not requested');
      const description = document.createElement('small');
      description.textContent = ` ${facts.join('; ')}`;
      item.append(swatch, label, description);
      if (placement.reasons?.length) item.title = placement.reasons.join('\n');
      list.append(item);
    }
  };

  const choose = (nextCatalog) => {
    if (disposed) return;
    catalog = nextCatalog;
    const choices = Object.entries(catalog.reports ?? {})
      .map(([name, report]) => ({ name, report, meta: assemblyComparisonReport(report, catalog),
        error: oldComparison(report) ? OLD_COMPARISON_MESSAGE : null }))
      .filter((choice) => choice.meta || choice.error)
      .sort((a, b) => (b.meta?.created_at ?? -Infinity) - (a.meta?.created_at ?? -Infinity) ||
        b.name.localeCompare(a.name));
    picker.replaceChildren(...choices.map(({ name }) => new Option(name, name)));
    if (!choices.length) {
      bound = null;
      selected = null;
    } else {
      if (!explicitSelection || !choices.some(({ name }) => name === selected)) {
        if (choices[0].name !== selected) { mode = 'overview'; context = 'after'; }
        selected = choices[0].name;
        explicitSelection = false;
      }
      picker.value = selected;
      const choice = choices.find(({ name }) => name === selected);
      bound = choice.error ? { name: choice.name, error: choice.error } :
        bind(choice.name, choice.report, choice.meta);
    }
    render();
    paint();
  };

  function setView({ mode: nextMode = mode, context: nextContext = context } = {}) {
    if (!['overview', 'details', 'off'].includes(nextMode) || !SIDES.includes(nextContext))
      throw new Error('Assembly comparison view needs overview, details or off, and after or before');
    mode = nextMode;
    context = nextContext;
    render();
    paint();
  }

  picker.addEventListener('change', () => {
    selected = picker.value;
    explicitSelection = true;
    mode = 'overview';
    choose(catalog);
  });
  choose(catalog);
  // The user's hides change which details are drawn; repaint while the comparison draws.
  const stopVisibility = viewer.on?.('modelvisibilitychange', () => {
    if (!isActive()) return;
    render();
    paint();
  });

  return {
    get state() {
      if (!bound) return null;
      if (bound.error) return { report: bound.name, error: bound.error };
      return {
        report: bound.name, mode, context,
        placements: Object.fromEntries([...bound.placements].map(([id, p]) =>
          [id, (p.sides[context]?.length ?? 0) + (p.context[context]?.length ?? 0)])),
        details: Object.fromEntries([...bound.details].map(([id, entry]) => [id, detailState(entry, context)])),
        problems: [...bound.problems],
      };
    },
    update: choose,
    setView,
    /** Whether the comparison draws the scene now; a revision slider must not draw meanwhile. */
    get active() { return isActive(); },
    onActiveChange(listener) { activeListeners.add(listener); return () => activeListeners.delete(listener); },
    setSuspended(reason, on) {
      if (!['playback', 'presentation'].includes(reason)) throw new Error(`Unknown suspension: ${reason}`);
      if (on) suspended.add(reason); else suspended.delete(reason);
      paint();
    },
    dispose() {
      if (disposed) return;
      disposed = true;
      bound = null;
      stopVisibility?.();
      notifyActive();
      activeListeners.clear();
      viewer.setDisplayLayer(LAYER, null);
      viewer.setDisplayLayer(HELPERS, null);
      panel.remove();
      delete stage.dataset.comparison;
      delete stage.dataset.comparisonContext;
    },
  };
}
