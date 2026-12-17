// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// golf live's page: the saved models, what the agent does to them as it does it, and the history
// of its commands. The same page runs on golf-live's local server, in a Claude artifact and on a
// ChatGPT Site.

import { treeKey } from './cinema.js';
import { openProjectViewer } from './components/viewer.js';
import { createFollow } from './follow.js';
import { openFeed } from './golf-feed.js';
import { createHistory, createPhoneSheet, createRunCards } from './history.js';
import { createModelStates } from './model-state.js';
import { createRenderCapture, readiness } from './render-capture.js';
import { runtimeAcknowledgement, shareSelection } from './selection.js';

const THEME_KEY = 'golf-live-theme';
/** A Site page's id in `pages.json`, which names its folder. */
const SITE_PAGE_ID = /^[a-z0-9]+(?:-[a-z0-9]+)*$/;
/** The text of each mark the assembly tree gives a part, by the follower's mark. */
const PART_MARKS = {
  added: 'added',
  changed: 'changed',
  removed: 'removed',
  moved: 'moved',
  streamed: 'new',
};

// The page's layout: the view, with the cards, the corner's buttons and the reports over it. The
// page sets it itself, so a copy of `stage.html` made before the cards existed, which a project
// keeps as `pages/index.html`, still shows them and the corner.
const STYLE = `
html, body { width: 100%; height: 100%; margin: 0; overflow: hidden; }
body { display: flex; background: #f2f4f6; }
:root[data-theme='dark'] body { background: #20262e; }
#stage { position: relative; flex: 1; width: auto; height: auto; min-width: 0; min-height: 0; }
#corner { position: absolute; top: 10px; right: 10px; z-index: 4; display: flex; gap: 6px; align-items: start; font: 12px system-ui, sans-serif; }
#corner button, #corner summary { padding: 4px 8px; border: 1px solid #0002; border-radius: 4px; color: #526171; background: #ffffffcc; font: inherit; cursor: pointer; list-style: none; }
#corner ul { position: absolute; right: 0; margin: 4px 0 0; padding: 4px 0; min-width: 160px; list-style: none; border: 1px solid #0002; border-radius: 4px; background: white; }
#corner li a { display: block; padding: 4px 10px; color: #354354; text-decoration: none; }
#corner li a:hover { background: #eef2f6; }
:root[data-theme='dark'] #corner button, :root[data-theme='dark'] #corner summary { color: #c9d1da; background: #2a313acc; border-color: #fff2; }
.golf-reports { position: absolute; bottom: 56px; right: 1rem; max-height: 45%; max-width: 50%; overflow: auto; padding: .5rem; background: white; color: #354354; font: 14px system-ui, sans-serif; }
#stage .golf-assembly-mark[data-mark='added'] { color: #fff; background: #2eb842; }
#stage .golf-assembly-mark[data-mark='removed'] { color: #fff; background: #db2924; }
#stage .golf-assembly-mark[data-mark='changed'] { color: #1d1d1d; background: #e0a100; }
/* The agent's label at the top centre stays over the assembly tree on a narrow view. */
#stage :is(.golf-scan-label, .golf-status-label) { z-index: 4 !important; }
`;
if (!document.querySelector('#golf-stage-style')) {
  const style = document.createElement('style');
  style.id = 'golf-stage-style';
  style.textContent = STYLE;
  document.head.append(style);
}

const stage = document.querySelector('#stage');
let feed;
try {
  feed = await openFeed();
} catch (error) {
  stage.textContent = `Stage feed failed: ${error.message}. Run golf setup diagnose and retry.`;
  stage.dataset.renderer = 'failed';
  throw error;
}

// The theme the user chose last, else the browser's.
let theme;
try {
  theme = localStorage.getItem(THEME_KEY);
} catch {
  /* No storage in this window. */
}
if (theme !== 'light' && theme !== 'dark')
  theme = globalThis.matchMedia?.('(prefers-color-scheme: dark)').matches ? 'dark' : 'light';
/** The viewer of the project's models, once there is one. */
let viewer;
const corner =
  document.querySelector('#corner') ??
  stage.appendChild(Object.assign(document.createElement('div'), { id: 'corner' }));
const themeButton = document.createElement('button');
themeButton.type = 'button';
themeButton.id = 'theme';
function setTheme(next, store = false) {
  theme = next;
  document.documentElement.dataset.theme = theme;
  themeButton.textContent = theme === 'dark' ? 'Light' : 'Dark';
  themeButton.title = `Use the ${theme === 'dark' ? 'light' : 'dark'} theme`;
  viewer?.set?.({ theme });
  if (store)
    try {
      localStorage.setItem(THEME_KEY, theme);
    } catch {
      /* No storage in this window. */
    }
}
themeButton.addEventListener('click', () => setTheme(theme === 'dark' ? 'light' : 'dark', true));
corner.append(themeButton);
setTheme(theme);

/** The pages a Site lists in its `pages.json`, as links beside the theme button. */
async function sitePages() {
  let pages;
  try {
    const response = await fetch('./pages.json', { headers: { Accept: 'application/json' } });
    if (!response.ok) return;
    pages = await response.json();
  } catch {
    return;
  }
  if (!Array.isArray(pages)) return;
  const seen = new Set();
  const links = [];
  for (const page of pages) {
    if (typeof page?.id !== 'string' || !SITE_PAGE_ID.test(page.id) || seen.has(page.id)) continue;
    seen.add(page.id);
    const item = document.createElement('li');
    const link = document.createElement('a');
    link.href = `./${page.id}/`;
    link.textContent =
      typeof page.title === 'string' && page.title.trim() ? page.title.trim() : page.id;
    item.append(link);
    links.push(item);
  }
  if (!links.length) return;
  const menu = document.createElement('details');
  menu.id = 'site-pages';
  const summary = document.createElement('summary');
  summary.textContent = `Pages (${links.length})`;
  const list = document.createElement('ul');
  list.append(...links);
  menu.append(summary, list);
  corner.prepend(menu);
}
if (feed.host === 'site') void sitePages();

if (feed.host === 'local') {
  const event = async (value) => {
    const response = await fetch(feed.url('event'), {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(value),
    });
    if (!response.ok) throw new Error(`HTTP ${response.status}`);
  };
  // golf-live counts the page as open while it sends these.
  const ready = () => event(readiness()).catch(() => {});
  void ready();
  document.addEventListener('visibilitychange', ready);
  const timer = setInterval(ready, 2000);
  // The page draws the renders golf-live waits for, in the page's theme.
  const renders = createRenderCapture({ event, theme: () => theme });
  let drawing = Promise.resolve();
  const drawAwaited = (_source, change) => {
    if (change?.type === 'generation') renders.reset();
    for (const activity of feed.state.activities ?? []) {
      const draw = renders.next(activity);
      if (draw) drawing = drawing.catch(() => {}).then(draw);
    }
  };
  feed.subscribe(drawAwaited);
  drawAwaited();
  window.addEventListener(
    'pagehide',
    () => {
      clearInterval(timer);
      renders.close();
    },
    { once: true },
  );
}
const acknowledge = runtimeAcknowledgement(feed);

/** Gives the saved model and target of a model the stage shows; `undefined` for others. */
let identify = () => undefined;
/**
 * Whether the user hid `instance` in the assembly tree: it, a node above it or its model, or, for a
 * part the follower draws, the saved model it is listed under. The tree writes only `hidden`; the
 * follower hides its own models otherwise, so its hides never count as the user's.
 */
function userHidden(instance) {
  for (let node = instance; node; node = node.parent) if (node.hidden) return true;
  if (instance.model?.hidden) return true;
  const owner = follow.partOf(instance.model);
  if (!owner) return false;
  return (viewer?.models ?? []).some(
    (model) => model.hidden && identify(model)?.artifact === owner.target,
  );
}
// The page follows the agent: running builds, their parts, renders and queries. It never draws a
// part the user hid in the assembly tree.
const follow = createFollow({ feed, element: stage, userHidden });
// The run card and the history are golf-live's: an artifact or a Site shows them only when its
// page asks for them with `data-run-card` on the stage.
const historyElement = document.querySelector('#history');
let history;
let cards;
let sheet;
if (feed.host === 'local' || stage.hasAttribute('data-run-card')) {
  // The history floats over the view, beside the assembly tree; the status card opens it.
  const element =
    historyElement ?? Object.assign(document.createElement('aside'), { id: 'history' });
  stage.append(element);
  history = createHistory({
    feed,
    element,
    follow,
    // While Follow agent is off, a row says which models its work would have cleared.
    marks: [(row) => follow.asideMarks(row)],
  });
  // The status card over the assembly tree, and the card of the agent's latest run at the top centre.
  cards = createRunCards({ feed, element: stage, history, follow });
  // On a phone, the cards, the history and the assembly tree go into a sheet at the bottom.
  sheet = createPhoneSheet({ element: stage, cards, history });
} else historyElement?.remove();

/**
 * Adds a function that gives the marks of a history row; gives a function that removes it. Without
 * a history it does nothing.
 */
export const addHistoryMarks = (marker) => history?.addMarks(marker) ?? (() => {});
// The assembly tree is the viewer's own, at the top left. The stage marks its rows with what the
// agent changed and the models' states, and frames what the user selects in it. The follower lists
// the parts a running build adds under their saved model.
const instancesOf = (model) => {
  const out = [];
  model.traverse?.((node) => {
    if (typeof node.faces === 'function') out.push(node);
  });
  return out;
};
let marksFrame;
/** Gives the tree's rows their marks again, once per frame at most. */
const markTree = () => {
  if (marksFrame !== undefined) return;
  marksFrame = requestAnimationFrame(() => {
    marksFrame = undefined;
    const tree = viewer?.tree;
    if (!tree) return;
    const marks = new Map();
    const add = (target, mark) => {
      const key = treeKey(target);
      marks.set(key, [...(marks.get(key) ?? []), mark]);
    };
    const partMark = (kind) => ({ kind, text: PART_MARKS[kind] ?? kind });
    for (const model of viewer.models ?? []) {
      const target = identify(model)?.artifact;
      // The follower's own models (parts a build sent, changes) are not saved models.
      if (!target) continue;
      for (const mark of modelStates.treeMarks({ target })) add({ model: model.name }, mark);
      const saved = instancesOf(model);
      for (const instance of saved)
        for (const mark of modelStates.treeMarks({ target, path: instance.path }))
          add({ model: model.name, path: instance.path }, mark);
      for (const [instance, kind] of follow.partMarks(target, saved))
        add({ model: model.name, path: instance.path }, partMark(kind));
      // A part the saved model lacks has its own row under it, as the follower draws it.
      for (const part of follow.newParts(target, saved)) {
        const drawn = part.instances[0]?.model;
        if (drawn) add({ model: drawn.name }, partMark(part.mark));
      }
    }
    tree.setMarks('golf-stage', marks);
  });
};
/** The key of the tree row the stage framed last. */
let framed = null;
/** Frames the row the user selects in the tree, as the user's own camera move. */
function frameSelected({ state }) {
  const key = state.selected && treeKey(state.selected);
  if (key === framed) return;
  framed = key;
  if (!state.selected) return;
  const { model: name, path } = state.selected;
  const model = viewer?.models?.find((item) => item.name === name);
  let target = model;
  try {
    if (model && path !== undefined) target = model.node(path);
  } catch {
    return;
  }
  if (target?.bounds()) void follow.moveCamera(() => viewer.camera.fit(target));
}
follow.onChange(() => {
  history?.redraw();
  markTree();
});
// The saved models the agent edits, and those out of date, from the files their builds read: the
// models' look and the view's label, and marks on their tree and history rows.
const modelStates = createModelStates({
  feed,
  onChange: () => {
    markTree();
    history?.redraw();
  },
});
addHistoryMarks(modelStates.historyMarks);
// A render shown as its capture drew it has no out-of-date or editing look.
follow.onChange(() => modelStates.pause(follow.showingModel ?? null));

const selection = (next, presenter) => {
  viewer = next;
  identify = (model) => presenter?.identify?.(model);
  modelStates.attach(viewer);
  viewer.set?.({ theme });
  viewer.on?.('themechange', (event) => {
    if (event.theme !== theme) setTheme(event.theme, true);
  });
  viewer.on?.('change', markTree);
  viewer.on?.('treechange', (event) => {
    // What the user hid or isolated: the follower draws none of it.
    follow.userHiddenChanged();
    frameSelected(event);
  });
  return shareSelection({ feed, viewer, presenter });
};
/** The saved models shown at the last refresh, by name and fingerprint. */
let lastModels;
const stop = openProjectViewer(stage, feed, {
  selection,
  acknowledge,
  follow,
  presented: (catalog, visible, findModel) => {
    modelStates.presented(catalog, visible, findModel);
    // The page reads the project every second: only other models need the history and the tree.
    const models = JSON.stringify(visible);
    if (models === lastModels) return;
    lastModels = models;
    history?.presented();
    markTree();
  },
});
window.addEventListener(
  'pagehide',
  () => {
    stop();
    follow.dispose();
    sheet?.dispose();
    cards?.dispose();
    history?.dispose();
    modelStates.dispose();
    if (marksFrame !== undefined) cancelAnimationFrame(marksFrame);
  },
  { once: true },
);
