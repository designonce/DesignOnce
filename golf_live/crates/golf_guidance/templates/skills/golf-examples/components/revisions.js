// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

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

/** Bind published revision reports to Cinema's slider. Geometry is loaded by the project viewer. */
export function createRevisions({ viewer, stage, catalog, findOverlay, findSource }) {
  let controller = null;
  let selected = null;
  let explicitSelection = false;
  let signature = null;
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
    if (controller && (state.fraction !== 0) !== masking) applyMask();
    if (released && current && controller) setCommitted({ report: current.report,
      from: state.from, to: state.to, fraction: state.fraction });
  });
  let disposed = false;
  const suspended = new Set();

  const setHelpers = (active = new Set()) => {
    const hidden = [];
    for (const [reportName, report] of Object.entries(catalog.reports ?? {})) {
      const meta = report.summary?.revision_slider;
      if (!Object.hasOwn(report.summary ?? {}, 'revision_slider')) continue;
      // Rejected and future schemas must not expose their helper solids as ordinary geometry.
      for (const key of Object.keys(report.overlays ?? {})) {
        const model = findOverlay(reportName, key);
        if (!model) continue;
        // Helpers are hidden during suspension too; the caller's presentation owns the scene.
        if (suspended.size > 0 || !active.has(model)) hidden.push({ target: model, style: { hidden: true } });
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

  // Names of the models the slider draws. Between stops every other model is hidden so only the
  // pair's regions show; at a stop the other models keep their own visibility, which the tree
  // controls. `viewer.models` returns new Model objects on each read, so models compare by name.
  let drawnNames = new Set();
  let masking = false;
  const unmask = () => {
    viewer.setDisplayLayer('revision-mask', null);
    masking = false;
  };
  const applyMask = () => {
    if (suspended.size || !controller || controller.state.fraction === 0) { unmask(); return; }
    masking = true;
    viewer.setDisplayLayer('revision-mask', viewer.models
      .filter((model) => !drawnNames.has(model.name))
      .map((target) => ({ target, style: { hidden: true } })));
  };
  const mask = (models) => {
    drawnNames = new Set([...models].map((model) => model.name));
    applyMask();
  };
  const clear = () => {
    unmask();
    controller?.dispose();
    controller = null;
    setHelpers();
    current = null;
    signature = null;
    setCommitted(null);
  };
  const choose = (nextCatalog) => {
    catalog = nextCatalog;
    const choices = Object.entries(catalog.reports ?? {}).map(([key, report]) => ({ key, report, meta: revisionReport(report) }))
      .filter((choice) => choice.meta)
      .sort((a, b) => b.meta.created_at - a.meta.created_at || b.key.localeCompare(a.key));
    picker.replaceChildren(...choices.map(({ key }) => new Option(key, key)));
    picker.hidden = choices.length < 2;
    if (!choices.length) { clear(); setHelpers(); return; }
    if (!explicitSelection || !choices.some(({ key }) => key === selected)) {
      selected = choices[0].key;
      explicitSelection = false;
    }
    picker.value = selected;
    const { report, meta } = choices.find(({ key }) => key === selected);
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
    const activeHelpers = new Set([...stops.flatMap((s) => s.objects),
      ...pairs.flatMap((p) => [...p.common, ...p.removed, ...p.added])].map((o) => o.model ?? o));
    const helperModels = new Set(Object.keys(report.overlays ?? {}).map((key) =>
      findOverlay(selected, key)).filter(Boolean));
    const active = new Set([...activeHelpers].filter((model) => helperModels.has(model) ||
      Object.entries(report.overlays ?? {}).some(([key]) => findOverlay(selected, key) === model)));
    const nextSignature = JSON.stringify([selected, meta, references]);
    if (signature === nextSignature && controller) { setHelpers(active); mask(activeHelpers); return; }
    const position = current?.report === selected ? controller?.state.position : undefined;
    clear();
    try {
      setHelpers(active);
      controller = viewer.revisions({ stops, pairs, ...(position == null ? {} : { position }) });
      signature = nextSignature;
      controller.setSuspended('playback', suspended.has('playback'));
      controller.setSuspended('presentation', suspended.has('presentation'));
      current = { report: selected, meta };
      // A changed publication has new geometry/metadata: an old commit does not identify it.
      mask(activeHelpers);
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
      if (!['playback', 'presentation'].includes(reason)) throw new Error(`Unknown suspension: ${reason}`);
      if (on) suspended.add(reason); else suspended.delete(reason);
      try { controller?.setSuspended(reason, on); }
      catch { clear(); } // Cinema may have disposed the controller when catalog geometry was removed.
      if (suspended.size) { setHelpers(); unmask(); }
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
    },
  };
}
