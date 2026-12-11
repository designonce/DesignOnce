// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import { createPresenter, createViewer } from '../cinema.js';
import { shareSelection } from './selection.js';

/**
 * Load a bundle or a live feed. A failed load leaves the supplied images visible. In a Claude
 * artifact or live page, a viewer of a feed shares the user's selection without more code: the
 * share ends when the viewer is disposed, and `shareSelection` for the same viewer adds a status
 * line and button to it.
 */
export async function loadViewer({ stage, message, fallback, version, fingerprint, theme = 'light', feed }) {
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
    viewer = createViewer(stage, { theme, partsList: false });
    const presenter = createPresenter(viewer, {
      model: (number) => {
        if (feed) return feed.model(number);
        if (number !== selected) throw new Error('The requested model is outside this bundle');
        return new URL(`../${bundle.model.path}`, import.meta.url).href;
      },
      extras: feed ? (result) => feed.extras(result) : undefined,
    });
    await presenter.present({}, selected);
    const model = presenter.model;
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
    if (fallback) fallback.hidden = true;
    return { viewer, model, bundle, presenter, slot: selected, selection };
  } catch (error) {
    viewer?.dispose();
    if (message) {
      message.textContent = `The 3D model did not load: ${error.message}. See the images below.`;
      message.hidden = false;
    }
    if (fallback) fallback.hidden = false;
    console.error(error);
    return { viewer: null, model: null, bundle: null };
  }
}


/** Display the saved models from a local project, Site snapshot or hosted feed. */
export function openProjectViewer(stage, feed, { viewer, selection, acknowledge, presented, visibility }) {
  let lastDisplay;
  let sendingDisplay = false;
  const catalogURL = new URL('golf/project.json', feed.resourceBase);
  const fromFeed = () => feed.host === 'artifact' || (feed.host === 'site' && feed.state.catalog);
  const read = async () => {
    if (fromFeed()) return feed.state.catalog;
    const response = await fetch(catalogURL, { cache: 'no-store' });
    if (!response.ok) throw new Error(`Project catalog: HTTP ${response.status}`);
    return response.json();
  };
  return showProject(stage, read, (path) => fromFeed() ? feed.projectGeometry(path) : new URL(path.replace(/^\//, ''), feed.resourceBase).href, {
    viewer, selection, visibility, poll: feed.host === 'local',
    subscribe: (refresh) => feed.subscribe?.(() => { if (fromFeed()) refresh(); }),
    presented(catalog, visible, findModel) {
      if (feed.host === 'local') {
        const display = JSON.stringify(visible);
        if (!sendingDisplay && lastDisplay !== display) {
          sendingDisplay = true;
          void fetch(feed.url('event'), {
            method: 'POST',
            signal: AbortSignal.timeout(3000),
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ action: 'project_display', models: visible }),
          }).then((response) => {
            if (response.ok) lastDisplay = display;
          }).catch((error) => console.warn('Could not report displayed models', error))
            .finally(() => { sendingDisplay = false; });
        }
      }
      if (feed.host === 'artifact' && catalog === feed.state.catalog) {
        acknowledge(null, feed.state.catalog_id, visible, Object.keys(catalog.models).length);
      }
      presented?.(catalog, visible, findModel);
    },
  });
}

/** Show published project geometry in its authored placement and follow completed builds. */
function showProject(stage, readCatalog, loadGeometry, { viewer: existing, presented, selection, subscribe, visibility, poll }) {
  let viewer;
  let stopped = false;
  let timer;
  let reportText;
  let panel;
  let sharing;
  const identities = new Map();
  const loaded = new Map();
  let hiddenForPlayback = false;
  const previousVisibility = new Map();
  function setHidden(hidden) {
    hiddenForPlayback = hidden;
    for (const { drawn } of loaded.values()) {
      if (hidden && !previousVisibility.has(drawn)) {
        previousVisibility.set(drawn, drawn.hidden);
        drawn.hidden = true;
      } else if (!hidden && previousVisibility.has(drawn)) {
        drawn.hidden = previousVisibility.get(drawn);
        previousVisibility.delete(drawn);
      }
    }
  }
  visibility?.(setHidden);
  let refreshing = false;
  let requested = false;
  async function refresh() {
    if (stopped) return;
    if (refreshing) {
      requested = true;
      return;
    }
    window.clearTimeout(timer);
    refreshing = true;
    try {
      const catalog = await readCatalog();
      if (stopped || !catalog) return;
      const models = Object.entries(catalog.models);
      const reports = Object.entries(catalog.reports ?? {});
      const geometry = new Map(models.map(([entry, model]) => [JSON.stringify([entry]), model]));
      for (const [entry, report] of reports) {
        for (const [name, overlay] of Object.entries(report.overlays)) {
          geometry.set(JSON.stringify([entry, name]), overlay);
        }
      }
      const first = loaded.size === 0;
      for (const [name, model] of geometry) {
        const previous = loaded.get(name);
        if (previous?.geometry === model.geometry) continue;
        if (!viewer) {
          viewer = existing ?? createViewer(stage, { theme: 'light', partsList: false, selectOnClick: true });
          sharing = selection?.(viewer, {
            identify: (model) => identities.get(model?.tokenValue),
            current: (entry) => loaded.get(JSON.stringify([entry]))?.fingerprint,
          });
        }
        let drawn;
        try {
          drawn = await viewer.load(await loadGeometry(model.geometry));
        } catch (error) {
          console.error('Project geometry failed to load', model.geometry, error);
        }
        if (stopped) return;
        if (previous) {
          previousVisibility.delete(previous.drawn);
          await previous.drawn.remove();
        }
        if (drawn) loaded.set(name, { geometry: model.geometry, drawn });
        else loaded.delete(name);
      }
      for (const [name, item] of loaded) {
        if (geometry.has(name)) continue;
        previousVisibility.delete(item.drawn);
        await item.drawn.remove();
        loaded.delete(name);
      }
      if (first && loaded.size) viewer.camera.fit();
      identities.clear();
      for (const [entry, model] of models) {
        const item = loaded.get(JSON.stringify([entry]));
        if (item && item.geometry === model.geometry) {
          item.fingerprint = model.fingerprint;
          identities.set(item.drawn.tokenValue, { artifact: entry, fingerprint: model.fingerprint });
        }
      }
      setHidden(hiddenForPlayback);
      const visible = Object.fromEntries(models.filter(([entry, model]) =>
        loaded.get(JSON.stringify([entry]))?.geometry === model.geometry
      ).map(([entry, model]) => [entry, model.fingerprint]));
      presented?.(catalog, visible, (artifact, fingerprint) => {
        const item = loaded.get(JSON.stringify([artifact]));
        return item && visible[artifact] === fingerprint ? item.drawn : undefined;
      });
      stage.dataset.models = String(Object.keys(visible).length);
      stage.dataset.overlays = String(loaded.size - Object.keys(visible).length);
      const text = JSON.stringify(catalog.reports ?? {});
      if (text !== reportText) {
        reportText = text;
        panel?.remove();
        if (reports.length) {
          panel = document.createElement('aside');
          panel.className = 'golf-reports';
          for (const [name, report] of reports) {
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
      if (!stopped) console.error('Project model failed to load', error);
    } finally {
      refreshing = false;
      if (!stopped && (requested || poll)) timer = window.setTimeout(refresh, requested ? 0 : 1000);
      requested = false;
    }
  }
  const unsubscribe = subscribe?.(refresh);
  void refresh();
  return () => {
    unsubscribe?.();
    stopped = true;
    window.clearTimeout(timer);
    sharing?.dispose();
    if (!existing) viewer?.dispose();
    panel?.remove();
  };
}
