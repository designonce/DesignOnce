// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import { createPresenter, createViewer } from '../cinema.js';
import { boundedRendererReason, rendererFailureMessage, runtimeAcknowledgement, shareSelection } from './selection.js';
import { createRevisions, revisionReport } from './revisions.js';
import { assemblyComparisonReport, createAssemblyComparison, oldComparison } from './assembly-comparison.js';

const GEOMETRY_STALL_MS = 15000;
const DRAW_WAIT_MS = 15000;
const DEFAULT_CLOCK = { setTimeout: (fn, ms) => setTimeout(fn, ms), clearTimeout: (id) => clearTimeout(id) };

// The manifest is a page file, not geometry in the feed. A failed image is removed from the list.
function stillsForCatalog(manifest, catalog) {
  if (manifest?.schema !== 1 || !catalog) return [];
  const images = [];
  const add = (entry, label) => {
    if (typeof entry?.image === 'string' && /^stills\/[a-f0-9]{64}\.png$/.test(entry.image))
      images.push({ image: entry.image, label });
  };
  for (const [name, model] of Object.entries(manifest.models ?? {})) {
    if (catalog.models?.[name]?.fingerprint === model.fingerprint)
      add(model, `Model ${name}`);
  }
  for (const [name, reportStills] of Object.entries(manifest.reports ?? {})) {
    const report = catalog.reports?.[name];
    if (report?.status !== 'complete' || (report.stale_inputs ?? []).length ||
        !reportStills.inputs || !report.inputs ||
        JSON.stringify(reportStills.inputs) !== JSON.stringify(report.inputs)) continue;
    const stops = reportStills.stops ?? [];
    const regions = (reportStills.pairs ?? []).flatMap((pair) =>
      ['added', 'removed'].map((role) => pair[role]).filter(Boolean));
    if (![...stops, ...regions].every((entry) =>
      report.overlays?.[entry.overlay]?.fingerprint === entry.fingerprint)) continue;
    for (const stop of stops) add(stop, `Revision ${name}, ${stop.key}`);
    for (const pair of reportStills.pairs ?? []) for (const role of ['added', 'removed']) {
      if (pair[role]) add(pair[role], `Revision ${name}, ${pair.from} to ${pair.to}, ${role} region`);
    }
  }
  return images;
}

function probeWebGL2() {
  const canvas = document.createElement('canvas');
  let statusMessage = null;
  canvas.addEventListener('webglcontextcreationerror', (event) => {
    statusMessage = boundedRendererReason(event.statusMessage ?? 'WebGL 2 unavailable');
  });
  try {
    const context = canvas.getContext('webgl2', { failIfMajorPerformanceCaveat: false });
    const result = { available: Boolean(context), status_message: context ? null : statusMessage };
    context?.getExtension('WEBGL_lose_context')?.loseContext();
    return result;
  } catch (error) {
    return { available: false, status_message: statusMessage ?? boundedRendererReason(error) };
  }
}

/**
 * Load a bundle or a live feed. A failed load leaves a visible error. In a Claude
 * artifact or live page, a viewer of a feed shares the user's selection without more code: the
 * share ends when the viewer is disposed, and `shareSelection` for the same viewer adds a status
 * line and button to it.
 */
export async function loadViewer({ stage, message, version, fingerprint, theme = 'light', feed }) {
  let viewer;
  try {
    let bundle = null;
    if (!feed) {
      const response = await fetch(new URL('../bundle.json', import.meta.url));
      if (!response.ok) throw new Error(`bundle.json: HTTP ${response.status}`);
      bundle = await response.json();
    }
    if (!feed && (bundle.schema !== 2 || !bundle.model?.path || !bundle.model.fingerprint))
      throw new Error('Missing saved model in bundle.json');
    if (!feed && fingerprint != null && fingerprint !== bundle.model.fingerprint)
      throw new Error("The requested model fingerprint is outside this bundle");
    // The presenter needs a numeric slot for the single offline model.
    const selected = feed ? (version ?? feed.state.current_version) : 1;
    if (selected == null) throw new Error('No model version yet');
    viewer = createViewer(stage, { theme });
    let transferBytes;
    const presentedGeneration = feed?.state.generation;
    const presenter = createPresenter(viewer, {
      model: async (number) => {
        if (feed) {
          const data = await feed.model(number);
          transferBytes = data instanceof Blob ? new Uint8Array(await data.arrayBuffer()) : data;
          return transferBytes;
        }
        if (number !== selected) throw new Error('The requested model is outside this bundle');
        return new URL(`../${bundle.model.path}`, import.meta.url).href;
      },
      extras: feed ? (result) => feed.extras(result) : undefined,
    });
    await presenter.present({}, selected);
    const model = presenter.model;
    if (feed && model && transferBytes instanceof Uint8Array && globalThis.crypto?.subtle) {
      const digest = new Uint8Array(await crypto.subtle.digest('SHA-256', transferBytes));
      const fingerprint = [...digest].map((byte) => byte.toString(16).padStart(2, '0')).join('');
      const identity = { artifact: `models/${selected}.golf-transfer`, fingerprint };
      presenter.identifyTree = (name) => name === model.name &&
        feed.state.generation === presentedGeneration ? identity : null;
      presenter.currentTree = (target, source) => presenter.model === model &&
        presenter.version === selected && source.fingerprint === fingerprint &&
        source.artifact === identity.artifact && viewer.tree.rows.some((row) => {
          const contains = (items) => items.some((item) =>
            (item.target.model === target.model && item.target.path === target.path &&
             item.target.group === target.group) || contains(item.children ?? []));
          return contains([row]);
        });
    }
    let selection = null;
    if (feed && ['artifact', 'local', 'site'].includes(feed.host)) {
      selection = shareSelection({ feed, viewer, presenter });
      const dispose = viewer.dispose.bind(viewer);
      viewer.dispose = () => {
        selection.dispose();
        dispose();
      };
    }
    if (message) message.hidden = true;
    return { viewer, model, bundle, presenter, slot: selected, selection };
  } catch (error) {
    viewer?.dispose();
    if (message) {
      message.textContent = `The 3D model did not load: ${error.message}. Retry the stage or run golf setup diagnose.`;
      message.hidden = false;
    }
    console.error(error);
    return { viewer: null, model: null, bundle: null };
  }
}


/**
 * Display the saved models from a local project, Site snapshot or hosted feed. `follow`, from golf
 * live's stage (`follow.js`), shows running builds and what they change, and says which saved
 * models to show (`follow.shows(entry)`): those of the target tree the agent works on.
 */
export function openProjectViewer(stage, feed, { viewer, selection, acknowledge, presented, visibility, suspension, revisions = true, comparisons = true, follow, timing = {} } = {}) {
  let lastDisplay;
  let pendingDisplay;
  let disposed = false;
  let retryTimer;
  let controller;
  let retryDelay = 150;
  const ownedAck = acknowledge ?? runtimeAcknowledgement(feed);
  const staticSite = () => feed.host === 'site' &&
    (feed.siteSaved || feed.status?.kind === 'not-live' ||
      (feed.state.catalog && !feed.cursor && feed.status?.kind !== 'live'));
  let localOutput;
  let failurePanel;
  let failed = false;
  const stills = feed.host === 'artifact'
    ? fetch(new URL('stills/manifest.json', feed.resourceBase), { cache: 'no-store' })
      .then((response) => response.ok ? response.json() : null).catch(() => null)
    : Promise.resolve(null);
  const showStills = async () => {
    const manifest = await stills;
    if (disposed || !failed || !failurePanel) return;
    const images = stillsForCatalog(manifest, feed.state.catalog);
    failurePanel.querySelector('.golf-stills')?.remove();
    if (!images.length) return;
    const list = document.createElement('ul');
    list.className = 'golf-stills';
    for (const { image, label } of images) {
      const item = document.createElement('li');
      const figure = document.createElement('figure');
      const img = document.createElement('img');
      img.alt = `${label} still image`;
      img.src = new URL(image, feed.resourceBase).href;
      img.style.cssText = 'max-width:100%;height:auto';
      const caption = document.createElement('figcaption');
      caption.textContent = `${label} (still image; not an interactive view)`;
      img.onerror = () => {
        item.remove();
        if (!list.childElementCount) {
          list.remove();
          if (failurePanel) failurePanel.firstChild.textContent = stage.dataset.rendererMessage;
        }
      };
      figure.append(img, caption);
      item.append(figure);
      list.append(item);
    }
    failurePanel.firstChild.textContent = 'This app or browser cannot show the 3D view. Still images of the models are shown below. Open this page in a browser with WebGL 2 to rotate and inspect them.';
    failurePanel.append(list);
  };
  const deliver = async () => {
    if (disposed || !pendingDisplay || pendingDisplay === lastDisplay || staticSite()) return;
    const display = pendingDisplay;
    controller = new AbortController();
    try {
      const response = await fetch(feed.url(feed.host === 'site' ? 'api/runtime' : 'event'), {
        method: 'POST', signal: controller.signal,
        headers: { 'Content-Type': 'application/json' }, body: display,
      });
      if (!response.ok) throw new Error(`HTTP ${response.status}`);
      if (!disposed) { lastDisplay = display; retryDelay = 150; }
    } catch (error) {
      if (!disposed) console.warn('Could not report renderer stage', error);
    } finally {
      controller = null;
      if (!disposed && pendingDisplay !== lastDisplay) {
        retryTimer = setTimeout(() => { retryTimer = null; void deliver(); },
          pendingDisplay !== display ? 0 : retryDelay);
        if (pendingDisplay === display) retryDelay = Math.min(retryDelay * 2, 5000);
      }
    }
  };
  const page = stage.id === 'viewport' ? 'live' : 'stage';
  const report = (renderer, visible = {}, identity = {}, phase = 'other', webgl2 = { available: null, status_message: null }) => {
    if (disposed) return;
    const payload = { action: 'project_display', generation: identity.generation ?? feed.state.generation,
      page, catalog_id: identity.catalog_id ?? feed.state.catalog_id ?? null, models: visible, renderer };
    if (renderer.status === 'failed') {
      failed = true;
      stage.dataset.rendererMessage = phase === 'overlay_load'
        ? `The 3D overlay failed to load: ${renderer.error}. Reload the page or tell the agent.`
        : rendererFailureMessage(renderer.error, feed.host, phase);
      if (!viewer || phase === 'overlay_load') {
        failurePanel ??= (() => {
          const element = document.createElement('aside');
          element.className = 'golf-renderer-failure';
          element.setAttribute('role', 'alert');
          element.style.cssText = 'position:absolute;top:3rem;left:1rem;z-index:10;max-width:25rem;padding:1rem;background:#fff;color:#263747;border:1px solid #a33;font:14px system-ui,sans-serif';
          stage.after(element);
          return element;
        })();
        failurePanel.replaceChildren(document.createElement('p'));
        failurePanel.firstChild.textContent = stage.dataset.rendererMessage;
        if (feed.host === 'artifact' && phase !== 'overlay_load') void showStills();
      }
      console.error('Renderer stage failed', renderer.error);
    } else {
      failed = false;
      delete stage.dataset.rendererMessage;
      failurePanel?.remove();
      failurePanel = null;
    }
    if (feed.host === 'artifact') {
      ownedAck(null, payload.catalog_id, visible, Object.keys(feed.state.catalog?.models ?? {}).length, renderer, payload.generation, phase, webgl2);
    } else if (staticSite()) {
      clearTimeout(retryTimer);
      pendingDisplay = null;
      localOutput ??= (() => {
        const container = document.createElement('aside');
        const text = document.createElement('pre');
        const copy = document.createElement('button');
        copy.textContent = 'Copy renderer status';
        copy.onclick = () => navigator.clipboard.writeText(text.textContent);
        container.append(text, copy);
        stage.after(container);
        return { container, text };
      })();
      localOutput.text.textContent = JSON.stringify({ golf_runtime: {
        generation: payload.generation, catalog_id: payload.catalog_id, models: visible,
        renderer, ...(renderer.status === 'failed' ? { renderer_message: rendererFailureMessage(renderer.error, feed.host, phase) } : {}),
      } }, null, 2);
    } else if (feed.host === 'local' || feed.host === 'site') {
      localOutput?.container.remove();
      localOutput = null;
      pendingDisplay = JSON.stringify(payload);
      if (!controller && !retryTimer) void deliver();
    }
  };
  const catalogURL = new URL('golf/project.json', feed.resourceBase);
  const fromFeed = () => feed.host === 'artifact' || (feed.host === 'site' && feed.state.catalog);
  const read = async () => {
    if (fromFeed()) return feed.state.catalog;
    const response = await fetch(catalogURL, { cache: 'no-store' });
    if (!response.ok) throw new Error(`Project catalog: HTTP ${response.status}`);
    return response.json();
  };
  const stop = showProject(stage, read, (path, signal, progress) => fromFeed() ? feed.projectGeometry(path, signal, progress) :
    fetch(new URL(path.replace(/^\//, ''), feed.resourceBase), { signal }).then(async (response) => {
      if (!response.ok) throw new Error(`Project geometry: HTTP ${response.status}`);
      const bytes = new Uint8Array(await response.arrayBuffer());
      progress();
      return bytes;
    }), {
    feed, viewer, selection, visibility, suspension, revisions, comparisons, follow, timing, poll: feed.host === 'local', report,
    subscribe: (refresh, failure) => feed.subscribe?.((_, change) => {
      if (change.type === 'error' && change.source === 'catalog' && feed.host === 'artifact') failure(change.error);
      else if (change.type !== 'error' && fromFeed()) refresh(change.type === 'state_changed');
    }),
    presented(catalog, visible, findModel) {
      presented?.(catalog, visible, findModel);
      follow?.presented(catalog, visible, findModel);
    },
  });
  return () => {
    disposed = true;
    clearTimeout(retryTimer);
    controller?.abort();
    ownedAck.dispose?.();
    localOutput?.container.remove();
    failurePanel?.remove();
    stop();
  };
}

/**
 * Hides in `next` what the user hid in `previous`, the model it replaces: the model, unless only
 * playback hid it (`playback`), and each node by path.
 */
function keepHidden(previous, next, playback) {
  try {
    if (previous.hidden && !playback) next.hidden = true;
    previous.traverse((node) => {
      if (!node.hidden) return;
      try {
        next.node(node.path).hidden = true;
      } catch {
        // The new model has no node at that path.
      }
    });
  } catch (error) {
    console.warn('Cannot keep the hidden parts', error);
  }
}

/** Show published project geometry in its authored placement and follow completed builds. */
function showProject(stage, readCatalog, loadGeometry, { feed, viewer: existing, presented, selection, subscribe, visibility, suspension, revisions, comparisons, poll, report, follow, timing }) {
  const clock = timing.clock ?? DEFAULT_CLOCK;
  const stallMs = timing.stallMs ?? GEOMETRY_STALL_MS;
  const drawMs = timing.drawMs ?? DRAW_WAIT_MS;
  let viewer;
  let stopped = false;
  let timer;
  let reportText;
  let latestCatalog;
  let panel;
  let sharing;
  let failedByViewer = false;
  let kernelLost = false;
  let viewerErrorDuringRefresh = false;
  let contextLost = false;
  let catalogFailure = null;
  let activeIdentity;
  let overlayFailure = false;
  let loadController;
  let loadSerial = 0;
  let generation = feed.state.generation;
  let frameWaiter;
  let drawTimer;
  const viewerListeners = [];
  let webgl2 = { available: null, status_message: null };
  const current = (identity) => !stopped && identity.generation === feed.state.generation &&
    identity.catalog_id === (feed.state.catalog_id ?? null);
  const cancelFrame = () => {
    clock.clearTimeout(drawTimer);
    frameWaiter?.(new Error('Frame superseded'));
    frameWaiter = null;
  };
  let visible = {};
  let revisionView;
  let comparisonView;
  // Only golf-live's own page has room for the comparison panel and the list of reports. On an
  // artifact or a Site the revision slider presents a comparison, and the reports are not listed.
  const local = feed.host === 'local';
  const panelComparisons = comparisons && local;
  const sliderComparisons = comparisons && revisions && !local;
  /** Whether the slider, else the comparison panel, controls an overlay of a comparison report. */
  const comparisonsShown = panelComparisons || sliderComparisons;
  // Report overlays loaded in this refresh that no controller has styled yet.
  const LOADING = 'report-overlays-loading';
  const unclaimed = new Set();
  let loadingShown = false;
  const hideUnclaimed = () => {
    // An earlier, interrupted refresh may have left models that are gone since.
    const current = new Set([...loaded.values()].map((item) => item.drawn));
    for (const drawn of unclaimed) if (!current.has(drawn)) unclaimed.delete(drawn);
    if (!unclaimed.size && !loadingShown) return;
    viewer.setDisplayLayer(LOADING, unclaimed.size
      ? [...unclaimed].map((target) => ({ target, style: { hidden: true } })) : null);
    loadingShown = unclaimed.size > 0;
  };
  let presenterIdentity;
  const health = (error, phase = 'other') => {
    if (stopped) return;
    const reason = error == null ? null : boundedRendererReason(error);
    report?.({ status: reason ? 'failed' : 'ready', error: reason }, visible, {}, reason ? phase : 'other', webgl2);
    stage.dataset.renderer = reason ? 'failed' : 'ready';
  };
  function create() {
    if (viewer) return;
    viewer = existing ?? createViewer(stage, { theme: 'light', selectOnClick: true });
    viewerListeners.push(viewer.on('draw', (event) => {
      if (stopped) return;
      if (event.error) {
        failedByViewer = true;
        viewerErrorDuringRefresh = true;
        health(event.error);
      } else if (!contextLost && !kernelLost && !overlayFailure && !refreshing && failedByViewer && !frameWaiter && !catalogFailure) {
        failedByViewer = false;
        health(null);
      }
      if (frameWaiter) clock.clearTimeout(drawTimer);
      frameWaiter?.(event.error);
      frameWaiter = null;
    }));
    viewerListeners.push(viewer.on('kernelchange', (event) => {
      if (event.recovered) {
        kernelLost = false;
        viewer.redraw();
      }
    }));
    viewerListeners.push(viewer.on('error', (event) => {
      if (String(event.message ?? '').includes('kernel stopped')) kernelLost = true;
      failedByViewer = true;
      viewerErrorDuringRefresh = true;
      if (!activeIdentity || current(activeIdentity))
        health(event.error ?? event.message ?? 'Renderer error');
    }));
    viewerListeners.push(viewer.on('contextchange', (event) => {
      contextLost = event.lost;
      if (contextLost) health('WebGL context lost', 'context_lost');
      else { refresh(); }
    }));
    presenterIdentity = {
      version: null, model: null, catalogGeneration: null,
      get revisions() { return revisionView?.committedState ?? null; },
      identify: (model) => identities.get(model?.tokenValue),
      current: (entry) => loaded.get(JSON.stringify([entry]))?.fingerprint,
      identifyTree: (name) => treeIdentities.get(name)?.identity,
      currentTree: (target, source) => {
        const current = treeIdentities.get(target.model);
        if (!current || JSON.stringify(current.identity) !== JSON.stringify(source) ||
            loaded.get(current.key)?.drawn.tokenValue !== current.owner ||
            loaded.get(current.key)?.geometry !== current.geometry) return false;
        const contains = (rows) => rows.some((row) =>
          (row.target.model === target.model && row.target.path === target.path &&
           row.target.group === target.group) || contains(row.children ?? []));
        return contains(viewer.tree?.rows ?? []);
      },
      currentRevisions: () => revisionView?.committedState ?? null,
      treeLabels: (target) => {
        if (!target.path) return {};
        let found;
        viewer.models.find((item) => item.name === target.model)?.traverse?.((node) => {
          if (node.path === target.path) found = node;
        });
        if (!found) return {};
        const part = typeof found.part?.name === 'function' ? found.part.name() : found.part?.name;
        return { ...(part && { part }), ...(found.name && found.name !== part && { instance: found.name }) };
      },
    };
    const select = selection ?? ((shown, presenter) => shareSelection({ feed, viewer: shown, presenter }));
    sharing = select(viewer, presenterIdentity);
    follow?.attach(viewer);
  }
  const identities = new Map();
  const treeIdentities = new Map();
  const loaded = new Map();
  let hiddenForPlayback = false;
  const previousVisibility = new Map();
  function setHidden(hidden) {
    if (hidden === hiddenForPlayback) return;
    // Release revision masks before saving authored visibility; restore it before resuming.
    if (hidden) {
      revisionView?.setSuspended('playback', true);
      comparisonView?.setSuspended('playback', true);
    }
    hiddenForPlayback = hidden;
    for (const [key, { drawn }] of loaded) {
      if (JSON.parse(key).length !== 1) continue;
      if (hidden && !previousVisibility.has(drawn)) {
        previousVisibility.set(drawn, drawn.hidden);
        drawn.hidden = true;
      } else if (!hidden && previousVisibility.has(drawn)) {
        drawn.hidden = previousVisibility.get(drawn);
        previousVisibility.delete(drawn);
      }
    }
    if (!hidden) {
      revisionView?.setSuspended('playback', false);
      comparisonView?.setSuspended('playback', false);
    }
  }
  visibility?.(setHidden);
  function ensureViewer() {
    if (!viewer && !stopped) create();
    return viewer;
  }
  // The page keeps one suspension callback; it reaches both the slider and the comparison.
  const suspendedFor = new Set();
  suspension?.((reason, on) => {
    if (on) suspendedFor.add(reason); else suspendedFor.delete(reason);
    revisionView?.setSuspended(reason, on);
    comparisonView?.setSuspended(reason, on);
  });
  let refreshing = false;
  let requested = false;
  const frame = () => new Promise((resolve, reject) => {
    frameWaiter = (error) => error ? reject(error) : resolve();
    drawTimer = clock.setTimeout(() => {
      frameWaiter = null;
      reject(new Error(`Final draw timed out after ${drawMs} ms`));
    }, drawMs);
    viewer.redraw();
  });
  function failure(error) {
    if (stopped) return;
    catalogFailure = { generation: feed.state.generation, catalog_id: feed.state.catalog_id ?? null,
      error };
    health(error);
  }
  // The follower asks for the models again when the target tree it shows changes.
  follow?.connect(ensureViewer, () => {
    if (!stopped) void refresh();
  });
  async function refresh(retriedCatalog = false) {
    if (stopped) return;
    if (retriedCatalog) catalogFailure = null;
    if (generation !== feed.state.generation) {
      generation = feed.state.generation;
      catalogFailure = null;
      failedByViewer = false;
      kernelLost = false;
      cancelFrame();
      visible = {};
      stage.dataset.renderer = 'unknown';
    }
    const identity = { generation: feed.state.generation, catalog_id: feed.state.catalog_id ?? null };
    if (catalogFailure && current(catalogFailure)) return;
    if (catalogFailure && !current(catalogFailure)) catalogFailure = null;
    if (refreshing) {
      requested = true;
      if (!current(activeIdentity)) {
        loadSerial++;
        loadController?.abort(new Error('Geometry load superseded'));
      }
      return;
    }
    window.clearTimeout(timer);
    refreshing = true;
    activeIdentity = identity;
    const serial = ++loadSerial;
    viewerErrorDuringRefresh = false;
    const startedGeneration = feed.state.generation;
    try {
      if (!viewer && !existing) {
        webgl2 = probeWebGL2();
        if (!webgl2.available) {
          health(webgl2.status_message ?? 'WebGL 2 unavailable', 'context_create');
          return;
        }
      }
      try { create(); } catch (error) {
        if (viewer) throw error;
        health(error, 'context_create');
        console.error('Renderer context creation failed', error);
        return;
      }
      const catalog = await readCatalog();
      if (!current(identity) || !catalog) return;
      latestCatalog = catalog;
      const models = Object.entries(catalog.models);
      const reports = Object.entries(catalog.reports ?? {});
      const shows = (entry) => follow?.shows?.(entry) ?? true;
      const geometry = new Map(models.filter(([entry]) => shows(entry))
        .map(([entry, model]) => [JSON.stringify([entry]), model]));
      for (const [entry, report] of reports) {
        if (!shows(entry)) continue;
        for (const [name, overlay] of Object.entries(report.overlays)) {
          geometry.set(JSON.stringify([entry, name]), overlay);
        }
      }
      const first = loaded.size === 0;
      let loadError = null;
      let loadPhase = 'other';
      const live = () => current(identity) && serial === loadSerial;
      // Each completed piece resets the stall timer; drawing has its own wait below.
      async function loadModel(path, overlay) {
        const controller = new AbortController();
        loadController = controller;
        let timer;
        let expired = false;
        let fail;
        const stalled = new Promise((_, reject) => { fail = reject; });
        const progress = () => {
          clock.clearTimeout(timer);
          if (controller.signal.aborted || expired) return;
          timer = clock.setTimeout(() => {
            expired = true;
            // Reject before aborting: abort listeners run synchronously.
            const error = new Error(`Overlay ${overlay} (${path}) timed out after ${stallMs} ms without progress`);
            fail(error);
            controller.abort(error);
          }, stallMs);
        };
        const aborted = new Promise((_, reject) => {
          controller.signal.addEventListener('abort', () => reject(controller.signal.reason ?? new Error('Geometry load superseded')),
            { once: true });
        });
        progress();
        const work = (async () => {
          const bytes = await loadGeometry(path, controller.signal, progress);
          if (!live() || expired) return null;
          progress(); // Fetch/decode finished; wait separately for the renderer's load step.
          const drawn = await viewer.load(bytes);
          if (!live() || expired) {
            await drawn.remove();
            return null;
          }
          progress();
          return drawn;
        })();
        try {
          return await Promise.race([work, aborted, stalled]);
        } finally {
          clock.clearTimeout(timer);
          if (loadController === controller) loadController = null;
          // A non-cancellable viewer.load can complete after cancellation; work removes its result.
          if (expired || controller.signal.aborted) void work.catch((error) => console.warn('Late geometry load failed', error));
        }
      }
      const revisionOverlays = new Set(reports.flatMap(([reportName, report]) => {
        if (!Object.hasOwn(report.summary ?? {}, 'revision_slider')) return [];
        return Object.keys(report.overlays ?? {}).map((key) => JSON.stringify([reportName, key]));
      }));
      // Comparison overlays are regions and context parts; the comparison controller shows them.
      const comparisonOverlays = new Set(reports.flatMap(([reportName, report]) => {
        if (!Object.hasOwn(report.summary ?? {}, 'assembly_comparison')) return [];
        return Object.keys(report.overlays ?? {}).map((key) => JSON.stringify([reportName, key]));
      }));
      const helperOverlays = new Set([...revisionOverlays, ...comparisonOverlays]);
      for (const [name, model] of geometry) {
        const previous = loaded.get(name);
        if (previous?.geometry === model.geometry && viewer.models?.some((item) => item.tokenValue === previous.drawn.tokenValue)) continue;
        let drawn;
        try {
          drawn = await loadModel(model.geometry, name);
        } catch (error) {
          if (current(identity)) {
            if (!loadError) {
              loadPhase = JSON.parse(name).length > 1 ? 'overlay_load' : 'other';
              loadError = loadPhase === 'overlay_load'
                ? new Error(`Overlay ${name} (${model.geometry}) failed: ${error.message ?? error}`)
                : error;
            }
            console.error('Project geometry failed to load', model.geometry, error);
          }
        }
        if (!current(identity)) {
          await drawn?.remove();
          return;
        }
        if (previous) {
          const [entry, overlay] = JSON.parse(name);
          // The new model keeps what the user hid in the old one, by path.
          if (drawn && overlay === undefined) keepHidden(previous.drawn, drawn, previousVisibility.has(previous.drawn));
          previousVisibility.delete(previous.drawn);
          // A follower may keep the old model to show what a build changed; it removes it later.
          if (overlay !== undefined || !drawn || !follow?.retire(entry, previous.drawn))
            await previous.drawn.remove();
        }
        if (!current(identity)) {
          await drawn?.remove();
          return;
        }
        if (drawn) {
          // The slider's display layers control helpers; a stored hide would hide active regions too.
          if (!revisions && revisionOverlays.has(name)) drawn.hidden = true;
          if (!comparisonsShown && comparisonOverlays.has(name)) drawn.hidden = true;
          loaded.set(name, { geometry: model.geometry, drawn });
          // Until the slider or comparison applies its own layers, a new overlay is not drawn. A
          // disabled controller's overlays are hidden for good above.
          if ((revisions && revisionOverlays.has(name)) || (comparisonsShown && comparisonOverlays.has(name))) {
            unclaimed.add(drawn);
            hideUnclaimed();
          }
        }
        else loaded.delete(name);
      }
      if (!current(identity)) return;
      for (const [name, item] of loaded) {
        if (geometry.has(name)) continue;
        previousVisibility.delete(item.drawn);
        await item.drawn.remove();
        loaded.delete(name);
      }
      if (stopped || feed.state.generation !== startedGeneration) return;
      if (first && loaded.size) viewer.camera.fit();
      identities.clear();
      treeIdentities.clear();
      for (const [entry, model] of models) {
        const item = loaded.get(JSON.stringify([entry]));
        if (item && item.geometry === model.geometry) {
          item.fingerprint = model.fingerprint;
          identities.set(item.drawn.tokenValue, { artifact: entry, fingerprint: model.fingerprint });
          treeIdentities.set(item.drawn.name, { key: JSON.stringify([entry]), owner: item.drawn.tokenValue, geometry: model.geometry,
            identity: { artifact: entry, fingerprint: model.fingerprint } });
          viewer.tree?.setModelInfo(item.drawn.name, { label: entry });
        }
      }
      for (const [report, value] of reports) {
        for (const [overlay, source] of Object.entries(value.overlays ?? {})) {
          const key = JSON.stringify([report, overlay]);
          const item = loaded.get(key);
          if (item?.geometry !== source.geometry) continue;
          treeIdentities.set(item.drawn.name, { key, owner: item.drawn.tokenValue, geometry: source.geometry,
            identity: { report, overlay, fingerprint: source.fingerprint } });
          // The revision slider shows and hides its own overlays; the tree does not list them.
          viewer.tree?.setModelInfo(item.drawn.name, { label: overlay, report,
            ...(helperOverlays.has(key) && { listed: false }) });
        }
      }
      // Models loaded during playback must be hidden before they are presented.
      if (hiddenForPlayback) for (const [key, { drawn }] of loaded) {
        if (JSON.parse(key).length === 1 && !previousVisibility.has(drawn)) {
          previousVisibility.set(drawn, drawn.hidden);
          drawn.hidden = true;
        }
      }
      presenterIdentity.catalogGeneration = feed.state.generation;
      sharing?.refresh?.();
      if (!revisions) for (const [name, item] of loaded) if (revisionOverlays.has(name)) item.drawn.hidden = true;
      if (!comparisonsShown) for (const [name, item] of loaded) if (comparisonOverlays.has(name)) item.drawn.hidden = true;
      if (viewer && panelComparisons) {
        const findModel = (artifact) => {
          const item = loaded.get(JSON.stringify([artifact]));
          return item && item.geometry === latestCatalog.models?.[artifact]?.geometry ? item.drawn : undefined;
        };
        const findOverlay = (report, overlay) => {
          const item = loaded.get(JSON.stringify([report, overlay]));
          return item && item.geometry === latestCatalog.reports?.[report]?.overlays?.[overlay]?.geometry ? item.drawn : undefined;
        };
        // Pages without a comparison report never build its panel.
        const hasComparison = reports.some(([, report]) => Object.hasOwn(report.summary ?? {}, 'assembly_comparison'));
        if (!comparisonView && hasComparison) {
          comparisonView = createAssemblyComparison({ viewer, stage, catalog, findModel, findOverlay });
          for (const reason of suspendedFor) comparisonView.setSuspended(reason, true);
          // One controller draws at a time: a drawing comparison suspends the slider; Off returns it.
          comparisonView.onActiveChange((on) => revisionView?.setSuspended('comparison', on));
          if (hiddenForPlayback) comparisonView.setSuspended('playback', true);
        } else comparisonView?.update(catalog);
      }
      if (viewer && revisions) {
        const findOverlay = (report, overlay) => {
          const item = loaded.get(JSON.stringify([report, overlay]));
          return item && item.geometry === latestCatalog.reports?.[report]?.overlays?.[overlay]?.geometry ? item.drawn : undefined;
        };
        const findSource = (artifact, occurrence) => {
          const item = loaded.get(JSON.stringify([artifact]));
          if (!item || item.geometry !== latestCatalog.models?.[artifact]?.geometry) return undefined;
          if (occurrence == null) return item.drawn;
          try { return item.drawn.node(occurrence); } catch { return undefined; }
        };
        if (!revisionView) {
          revisionView = createRevisions({ viewer, stage, catalog, findOverlay, findSource,
            comparisons: sliderComparisons, showUnavailable: !local });
          revisionView.onCommit(() => sharing?.refresh?.());
          for (const reason of suspendedFor) revisionView.setSuspended(reason, true);
          if (hiddenForPlayback) revisionView.setSuspended('playback', true);
          if (comparisonView?.active) revisionView.setSuspended('comparison', true);
        } else revisionView.update(catalog);
      }
      // Both controllers have applied their layers: they now decide what the overlays show.
      unclaimed.clear();
      hideUnclaimed();
      visible = Object.fromEntries(models.filter(([entry, model]) =>
        loaded.get(JSON.stringify([entry]))?.geometry === model.geometry
      ).map(([entry, model]) => [entry, model.fingerprint]));
      presented?.(catalog, visible, (artifact, fingerprint) => {
        const item = loaded.get(JSON.stringify([artifact]));
        return item && visible[artifact] === fingerprint ? item.drawn : undefined;
      });
      stage.dataset.models = String(Object.keys(visible).length);
      stage.dataset.overlays = String(loaded.size - Object.keys(visible).length);
      if (loadError) {
        overlayFailure = loadPhase === 'overlay_load';
        health(loadError, loadPhase);
      } else if (!contextLost && !kernelLost && !viewerErrorDuringRefresh) {
        try {
          await frame();
          if (live() && !contextLost && !catalogFailure) {
            overlayFailure = false;
            failedByViewer = false;
            health(null);
          }
        } catch (error) {
          if (current(identity)) health(error);
        }
      }
      // Model fingerprints decide whether a comparison is presented or listed here.
      const text = JSON.stringify([catalog.reports ?? {}, models.map(([entry, model]) => [entry, model.fingerprint])]);
      if (text !== reportText) {
        reportText = text;
        panel?.remove();
        panel = null;
        // The slider presents a revision report; its summary is not repeated here.
        // A presented comparison is shown by its own panel.
        const listed = reports.filter(([, report]) => !(viewer && revisions && revisionReport(report)) &&
          !(viewer && comparisons && (assemblyComparisonReport(report, catalog) || oldComparison(report))));
        if (local && listed.length) {
          panel = document.createElement('aside');
          panel.className = 'golf-reports';
          for (const [name, report] of listed) {
            const details = document.createElement('details');
            const heading = document.createElement('summary');
            heading.textContent = name;
            const data = document.createElement('pre');
            data.textContent = [
              report.error,
              report.status === 'failed' && report.summary != null ? 'Last successful result' : '',
              report.stale_inputs.length ? `Changed inputs: ${report.stale_inputs.join(', ')}` : '',
              report.summary == null ? '' : JSON.stringify(report.summary, null, 2),
              report.error || report.stale_inputs.length ? report.command : '',
            ].filter(Boolean).join('\n');
            details.append(heading, data);
            panel.append(details);
          }
          stage.after(panel);
        }
      }
    } catch (error) {
      if (current(identity) && !catalogFailure) {
        health(error);
        console.error('Project model failed to load', error);
      }
    } finally {
      refreshing = false;
      activeIdentity = null;
      if (!stopped && (requested || poll)) timer = window.setTimeout(refresh, requested ? 0 : 1000);
      requested = false;
    }
  }
  const unsubscribe = subscribe?.(refresh, failure);
  void refresh();
  return () => {
    unsubscribe?.();
    stopped = true;
    loadSerial++;
    loadController?.abort(new Error('Geometry load superseded'));
    cancelFrame();
    window.clearTimeout(timer);
    revisionView?.dispose();
    comparisonView?.dispose();
    // A viewer the page owns keeps its models; the loading mask must not stay on them.
    if (existing && loadingShown) try { viewer.setDisplayLayer(LOADING, null); } catch { /* the page disposed it */ }
    sharing?.dispose();
    for (const off of viewerListeners) off?.();
    if (!existing) viewer?.dispose();
    panel?.remove();
  };
}
