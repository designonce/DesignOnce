// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import { assemblyComparisonReport, comparisonRevision, OLD_COMPARISON_MESSAGE, oldComparison } from './assembly-comparison.js';

/** A report's `revision_slider` metadata when the slider can present the report, else null. */
export function revisionReport(report) {
  if (report.status !== 'complete' || report.error || report.stale_inputs?.length || !report.summary?.revision_slider) return null;
  const meta = report.summary.revision_slider;
  if (meta.schema !== 1 || !Number.isSafeInteger(meta.created_at) || !Array.isArray(meta.stops) ||
      meta.stops.length < 2 || !Array.isArray(meta.pairs) || meta.pairs.length !== meta.stops.length - 1) return null;
  const keys = new Set();
  for (const stop of meta.stops) {
    if (!stop.key || !stop.label || !stop.input || keys.has(stop.key) || !stop.original) return null;
    keys.add(stop.key);
    if (stop.source && (typeof stop.source.artifact !== 'string' || !stop.source.artifact ||
        (stop.source.occurrence != null && (typeof stop.source.occurrence !== 'string' || !stop.source.occurrence)))) return null;
  }
  for (const [i, pair] of meta.pairs.entries()) {
    if (pair.from !== meta.stops[i].key || pair.to !== meta.stops[i + 1].key ||
        !['exact', 'mesh'].includes(pair.method) || !pair.totals ||
        !['common', 'removed', 'added', 'net'].every((key) => Number.isFinite(pair.totals[key]))) return null;
  }
  return meta;
}

/**
 * Bind published revision reports to Cinema's slider. Geometry is loaded by the project viewer.
 * With `comparisons`, the slider also presents assembly comparison reports, from the before
 * assembly to the after one.
 */
export function createRevisions({ viewer, stage, catalog, findOverlay, findSource, comparisons = false, showUnavailable = false }) {
  let controller = null;
  let selected = null;
  let explicitSelection = false;
  let signature = null;
  let comparisonSignature = null;
  let comparisonActive = null;
  let warnedOldComparison = false;
  /** @type {{ report: string, meta: { stops: Array<{ key: string, source?: { artifact?: string } }> } } | null} */
  let current = null;
  /** @type {{ report: string, from: string, to: string, fraction: number } | null} */
  let committed = null;
  const listeners = new Set();
  const notify = () => { for (const listener of listeners) listener(); };
  const setCommitted = (next) => {
    if (JSON.stringify(committed) === JSON.stringify(next)) return;
    committed = next;
    notify();
  };
  const stopCommit = viewer.on('revisionschange', ({ state, committed: released }) => {
    if (released && current && controller) setCommitted({ report: current.report,
      from: state.from, to: state.to, fraction: state.fraction });
  });
  let disposed = false;
  const suspended = new Set();

  /** Whether the slider draws `report`'s overlays, and hides them while it does not use them. */
  const helps = (report) => Object.hasOwn(report.summary ?? {}, 'revision_slider') ||
    (comparisons && Object.hasOwn(report.summary ?? {}, 'assembly_comparison'));
  const setHelpers = (active = new Set()) => {
    const hidden = [];
    const regions = new Map();
    for (const node of active) if (node.model) {
      if (!regions.has(node.model)) regions.set(node.model, new Set());
      regions.get(node.model).add(node.path);
    }
    for (const [reportName, report] of Object.entries(catalog.reports ?? {})) {
      if (!helps(report)) continue;
      // Rejected and future schemas must not expose their helper solids as ordinary geometry.
      for (const key of Object.keys(report.overlays ?? {})) {
        const model = findOverlay(reportName, key);
        if (!model) continue;
        // Helpers are hidden during suspension too; the caller's presentation owns the scene.
        if (suspended.size > 0 || (!active.has(model) && !regions.has(model)))
          hidden.push({ target: model, style: { hidden: true } });
        else if (regions.has(model)) {
          const paths = regions.get(model);
          // In one layer a region's own row overrides a hidden ancestor. A model hide
          // would persist through the slider's separate layer, including Compare off.
          model.traverse((node) => {
            if (node.part) hidden.push({ target: node,
              style: paths.has(node.path) ? {} : { hidden: true } });
          });
        }
      }
    }
    viewer.setDisplayLayer('revision-helpers', hidden);
  };
  const picker = document.createElement('select');
  picker.setAttribute('aria-label', 'Revision report');
  picker.className = 'golf-revision-picker';
  picker.style.cssText = 'position:absolute;top:12px;left:12px;z-index:5;max-width:45%;padding:5px;';
  picker.hidden = true;
  stage.append(picker);
  // Hosted pages do not list reports. Keep one short explanation where a missing slider would be.
  const notice = document.createElement('p');
  notice.className = 'golf-revision-notice';
  notice.setAttribute('role', 'status');
  notice.style.cssText = 'position:absolute;top:12px;left:50%;transform:translateX(-50%);z-index:5;max-width:calc(100% - 24px);margin:0;padding:6px 10px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;border:1px solid #c5ccd3;border-radius:6px;background:rgba(255,255,255,0.94);color:#263747;font:13px system-ui,sans-serif';
  notice.hidden = true;
  if (showUnavailable) stage.append(notice);
  const unavailable = (name, report) => {
    if (!Object.hasOwn(report.summary ?? {}, 'revision_slider') &&
        !(comparisons && Object.hasOwn(report.summary ?? {}, 'assembly_comparison'))) return null;
    if (report.stale_inputs?.length) {
      const command = typeof report.command === 'string' && report.command.trim()
        ? report.command.trim() : `golf analyse ${name}`;
      return `Comparison out of date: run ${command.replace(/\s+/g, ' ').slice(0, 120)} again`;
    }
    const reason = report.error || (report.status !== 'complete' ? `report ${report.status ?? 'not complete'}` :
      'unsupported or invalid report schema');
    return `Comparison could not be shown: ${String(reason).replace(/\s+/g, ' ').slice(0, 120)}`;
  };

  const clear = () => {
    controller?.dispose();
    controller = null;
    setHelpers();
    current = null;
    signature = null;
    comparisonSignature = null;
    comparisonActive = null;
    setCommitted(null);
  };
  const choose = (nextCatalog) => {
    catalog = nextCatalog;
    const choices = Object.entries(catalog.reports ?? {}).map(([key, report]) => {
      if (comparisons && oldComparison(report) && !warnedOldComparison) {
        console.warn(OLD_COMPARISON_MESSAGE);
        warnedOldComparison = true;
      }
      const comparison = comparisons ? assemblyComparisonReport(report, catalog) : null;
      return { key, report, meta: comparison ?? revisionReport(report), comparison };
    })
      .filter((choice) => choice.meta)
      .sort((a, b) => b.meta.created_at - a.meta.created_at || b.key.localeCompare(a.key));
    picker.replaceChildren(...choices.map(({ key }) => new Option(key, key)));
    picker.hidden = choices.length < 2;
    const unavailableReport = showUnavailable && !choices.length
      ? Object.entries(catalog.reports ?? {}).find(([name, report]) => unavailable(name, report)) : null;
    notice.textContent = unavailableReport ? unavailable(...unavailableReport) : '';
    notice.hidden = !unavailableReport;
    if (!choices.length) { clear(); setHelpers(); return; }
    if (!explicitSelection || !choices.some(({ key }) => key === selected)) {
      selected = choices[0].key;
      explicitSelection = false;
    }
    picker.value = selected;
    const { report, meta, comparison } = choices.find(({ key }) => key === selected);
    if (comparison) {
      // Catalog refreshes often keep the same report and drawn models. Check those identities
      // before resolving every occurrence and traversing both assemblies again.
      const sources = ['before', 'after'].map((side) => findSource(comparison[side].artifact));
      const overlays = Object.keys(report.overlays ?? {}).map((key) =>
        [key, report.overlays[key]?.geometry, findOverlay(selected, key)]);
      const next = [selected, report, comparison.created_at,
        ...['before', 'after'].flatMap((side, i) => [catalog.models[comparison[side].artifact]?.geometry,
          catalog.models[comparison[side].artifact]?.fingerprint, sources[i]]),
        ...overlays.flat()];
      if (controller && comparisonSignature?.length === next.length &&
          next.every((value, i) => value === comparisonSignature[i])) {
        setHelpers(comparisonActive);
        return;
      }
      const options = comparisonOptions(report, comparison, sources);
      present(options);
      if (controller && options) {
        comparisonSignature = next;
        comparisonActive = options.active;
      }
      return;
    }
    const references = [];
    const stops = [];
    for (const stop of meta.stops) {
      const source = stop.source?.artifact && catalog.models?.[stop.source.artifact]
        ? findSource(stop.source.artifact, stop.source.occurrence) : null;
      // A present source with an invalid occurrence is not a reason to use the overlay.
      if (stop.source?.artifact && catalog.models?.[stop.source.artifact] && !source) { clear(); return; }
      const original = source ?? findOverlay(selected, stop.original);
      if (!original) { clear(); return; }
      references.push(source ? [stop.source.artifact, catalog.models[stop.source.artifact].geometry, stop.source.occurrence] :
        [selected, stop.original, report.overlays?.[stop.original]?.geometry]);
      let basePath = original.path;
      if (basePath == null) original.traverse?.((node) => {
        if (basePath == null && node.part) basePath = node.path;
      });
      if (basePath == null) { clear(); return; }
      stops.push({ key: stop.key, label: stop.label, objects: [original],
        base: { model: original.model?.name ?? original.name, path: basePath } });
    }
    const pairs = [];
    for (const pair of meta.pairs) {
      const roles = {};
      for (const role of ['common', 'removed', 'added']) {
        const key = pair[role];
        const object = key == null ? null : findOverlay(selected, key);
        if (key != null && !object) { clear(); return; }
        roles[role] = object ? [object] : [];
        if (key != null) references.push([selected, key, report.overlays?.[key]?.geometry]);
      }
      pairs.push({ ...roles, method: pair.method, fallback: pair.fallback,
        deviation: pair.deviation, ignored: pair.ignored, totals: pair.totals });
    }
    const activeHelpers = new Set();
    for (const stop of stops) for (const object of stop.objects)
      activeHelpers.add(object.model ?? object);
    for (const pair of pairs) for (const role of ['common', 'removed', 'added'])
      for (const object of pair[role]) activeHelpers.add(object.model ?? object);
    const helperModels = new Set(Object.keys(report.overlays ?? {}).map((key) =>
      findOverlay(selected, key)).filter(Boolean));
    const active = new Set([...activeHelpers].filter((model) => helperModels.has(model) ||
      Object.entries(report.overlays ?? {}).some(([key]) => findOverlay(selected, key) === model)));
    present({ meta, stops, pairs, references, active });
  };
  /** The slider's options for an assembly comparison, or null when its geometry is not loaded. */
  const comparisonOptions = (report, comparison, sources) => {
    const built = comparisonRevision(selected, comparison,
      (artifact) => artifact === comparison.before.artifact ? sources[0] : sources[1], findOverlay);
    if (!built) return null;
    const sides = ['before', 'after'];
    const overlayModels = new Set([...built.overlays].map((key) => findOverlay(selected, key)));
    return {
      // What `committedState` reads of a stop: its key and the catalog model it shows.
      meta: { comparison, stops: sides.map((side) => ({ key: side, source: { artifact: comparison[side].artifact } })) },
      stops: built.stops,
      pairs: [built.pair],
      references: [...sides.map((side) => [comparison[side].artifact, catalog.models[comparison[side].artifact].geometry]),
        ...[...built.overlays].map((key) => [selected, key, report.overlays?.[key]?.geometry])],
      active: new Set(['common', 'removed', 'added'].flatMap((role) => built.pair[role])
        .filter((node) => overlayModels.has(node.model))),
      moves: built.moves,
    };
  };
  /** Shows `stops` and `pairs` on the slider, unless it shows them already. */
  const present = (options) => {
    if (!options) { clear(); return; }
    const { meta, stops, pairs, references, active, moves = [] } = options;
    const nextSignature = JSON.stringify([selected, meta, references]);
    if (signature === nextSignature && controller) { setHelpers(active); return; }
    const position = current?.report === selected ? controller?.state.position : undefined;
    clear();
    try {
      setHelpers(active);
      controller = viewer.revisions({ stops, pairs, ...(moves.length ? { moves } : {}),
        ...(position == null ? {} : { position }) });
      signature = nextSignature;
      controller.setSuspended('playback', suspended.has('playback'));
      controller.setSuspended('presentation', suspended.has('presentation') || suspended.has('comparison'));
      current = { report: selected, meta };
    } catch (error) { clear(); console.warn('Invalid revision report', selected, error); }
  };
  picker.addEventListener('change', () => { selected = picker.value; explicitSelection = true; choose(catalog); });
  choose(catalog);
  return {
    get state() {
      if (!controller || !current) return null;
      const { from, to, fraction } = controller.state;
      return { report: current.report, from, to, fraction };
    },
    get committedState() {
      if (!committed || !current || current.report !== committed.report) return null;
      const stop = committed.from === committed.to && current.meta.stops.find((s) => s.key === committed.from);
      return { ...committed, ...(stop && (!stop.source?.artifact || !catalog.models?.[stop.source.artifact])
        ? { faceSharing: 'unsupported' } : {}) };
    },
    get sharingState() { return this.committedState; },
    onCommit(listener) { listeners.add(listener); return () => listeners.delete(listener); },
    update: choose,
    setSuspended(reason, on) {
      // `comparison`: an assembly comparison draws the scene, so the slider releases its masks.
      if (!['playback', 'presentation', 'comparison'].includes(reason)) throw new Error(`Unknown suspension: ${reason}`);
      if (on) suspended.add(reason); else suspended.delete(reason);
      // Cinema knows playback and presentation; a comparison suspends as a presentation does.
      const cinemaReason = reason === 'comparison' ? 'presentation' : reason;
      const cinemaOn = cinemaReason === 'presentation'
        ? suspended.has('presentation') || suspended.has('comparison') : on;
      try { controller?.setSuspended(cinemaReason, cinemaOn); }
      catch { clear(); } // Cinema may have disposed the controller when catalog geometry was removed.
      if (suspended.size) setHelpers();
      else if (catalog) choose(catalog);
    },
    dispose() {
      if (disposed) return;
      disposed = true;
      clear();
      stopCommit();
      listeners.clear();
      viewer.setDisplayLayer('revision-helpers', null);
      picker.remove();
      notice.remove();
    },
  };
}
