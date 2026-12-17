// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// Real browser: the shipped project viewer presents an assembly_comparison report over meshed
// models from make-comparison-fixture.cjs. Before: housing, a motor of two bodies (two leaves) and
// a cover. After: the housing with a hole, the motor moved, a new bracket. The overlay holds the
// removed cover, drawn in the after view, and the hole's removed material, a detail region.
// Checks read the display layers the comparison asks for, then pixels and picks of the real scene.
import { createViewer } from '/dist/cinema.js';
import { openProjectViewer } from '/viewer.js';

const check = (value, message) => {
  if (!value) throw new Error(message);
};
const tick = () =>
  new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
const until = async (predicate, what) => {
  const deadline = performance.now() + 20_000;
  while (performance.now() < deadline) {
    if (predicate()) return;
    await tick();
  }
  throw new Error(`Timed out waiting for ${what}`);
};
const refs = await (await fetch('/refs.json')).json();
const files = Object.fromEntries(
  await Promise.all(
    ['before', 'after', 'overlay'].map(async (name) => [
      `/${name}.golf-transfer`,
      await (await fetch(`/${name}.golf-transfer`)).arrayBuffer(),
    ]),
  ),
);
const identity = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];
const colours = { moved: '#2f6fd6', proposed: '#7b3fc4' };

function comparison() {
  const placement = (id, label, before, after, statuses, extra = {}) => ({
    id,
    label,
    after_to_before: before && after ? identity : null,
    before: before && refs.before[before],
    after: after && refs.after[after],
    statuses,
    relationship: !before ? 'added' : !after ? 'removed' : 'one_to_one',
    group: null,
    movement: null,
    reasons: [],
    detail: null,
    ...extra,
  });
  return {
    schema: 2,
    created_at: 20,
    before: { input: 'before', label: 'Rev A', artifact: 'before', fingerprint: 'a'.repeat(64) },
    after: { input: 'after', label: 'Rev B', artifact: 'after', fingerprint: 'b'.repeat(64) },
    frame: { after_to_before: identity, source: 'identity' },
    automatic: true,
    import: {
      before: { is_complete: true, faces_skipped: 0, warnings: [], repairs: 0 },
      after: { is_complete: true, faces_skipped: 0, warnings: [], repairs: 0 },
    },
    placements: [
      placement('p0', 'Housing', 'housing', 'housing', ['modified'], { detail: 'd0' }),
      placement('p1', 'Motor', 'motor', 'motor', ['moved'], {
        after_to_before: [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, -10, 0, 0, 1],
        movement: { translation: 10, rotation: 0, orientation_uncertain: false },
      }),
      placement('p2', 'Cover', 'cover', null, ['removed']),
      placement('p3', 'Bracket', null, 'bracket', ['added'], { detail: 'd1' }),
    ],
    contexts: {
      after: { overlay: 'shared', placements: { p2: [refs.overlay.cover] } },
      before: { overlay: null, placements: {} },
    },
    details: [
      {
        id: 'd0',
        placements: ['p0'],
        status: 'exact',
        method: 'exact',
        deviation: null,
        fallback: null,
        skipped: 0,
        ignored: 0,
        totals: { common: 7500, removed: 500, added: 0, net: -500 },
        error: null,
        views: {
          after: {
            overlay: 'shared',
            regions: { removed: [refs.overlay.removed], added: [], common: [] },
            replaces: [refs.after.housing],
          },
        },
      },
      {
        id: 'd1',
        placements: ['p3'],
        status: 'failed',
        method: null,
        deviation: null,
        fallback: null,
        skipped: 0,
        ignored: 0,
        totals: null,
        error: 'Boolean failed',
        views: {},
      },
    ],
    // The housing may have split into itself and the bracket: the primary member is listed too.
    hypotheses: [
      {
        kind: 'split',
        before: [refs.before.housing],
        after: [refs.after.housing, refs.after.bracket],
        reasons: ['the bracket covers the material the housing lost'],
      },
    ],
    issues: [],
  };
}

const view = document.getElementById('view');
let viewer;
let stop;
try {
  viewer = createViewer(view, { kernel: 'worker', preloadKernel: false, selectOnClick: true });
  // Record what the comparison asks Cinema to draw; Cinema still applies every layer.
  const layers = new Map();
  // Each layer change in order, with the models it names.
  const calls = [];
  const apply = viewer.setDisplayLayer.bind(viewer);
  viewer.setDisplayLayer = (name, rows, options) => {
    layers.set(name, rows);
    calls.push([name, (rows ?? []).map((row) => row.target.name ?? row.target.model.name)]);
    return apply(name, rows, options);
  };
  const listeners = new Set();
  const geometryRequests = [];
  const catalog = {
    models: {
      before: { fingerprint: 'a'.repeat(64), geometry: '/before.golf-transfer' },
      after: { fingerprint: 'b'.repeat(64), geometry: '/after.golf-transfer' },
    },
    reports: {
      compare: {
        status: 'complete',
        error: null,
        stale_inputs: [],
        summary: { assembly_comparison: comparison() },
        overlays: {
          shared: {
            model: 'after',
            geometry: '/overlay.golf-transfer',
            fingerprint: 'c'.repeat(64),
          },
        },
      },
    },
  };
  // golf-live's own page, the only host with the comparison panel: it reads the catalog from
  // golf/project.json each second and loads geometry by URL, which this page answers itself.
  let served = catalog;
  const realFetch = window.fetch.bind(window);
  window.fetch = (input, init) => {
    const url = new URL(input instanceof Request ? input.url : String(input), location.href);
    if (url.pathname === '/golf/project.json')
      return Promise.resolve(Response.json(structuredClone(served)));
    if (url.pathname === '/event') return Promise.resolve(Response.json({}));
    if (url.pathname.endsWith('.golf-transfer')) geometryRequests.push(url.pathname);
    return realFetch(input, init);
  };
  const feed = {
    host: 'local',
    resourceBase: new URL('/', location.href),
    url: (name) => new URL(name, location.href),
    state: { generation: 'first', catalog_id: null },
    subscribe(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
  };
  const publish = (next) => {
    served = next;
  };
  const acknowledge = Object.assign(() => {}, { dispose() {} });
  stop = openProjectViewer(view, feed, {
    viewer,
    acknowledge,
    selection: () => ({ refresh() {}, dispose() {} }),
  });
  await until(() => view.dataset.comparison === 'overview', 'the comparison overview');
  await until(() => view.dataset.renderer === 'ready', 'a drawn frame');
  check(
    view.dataset.models === '2' && view.dataset.overlays === '1',
    'both models and the overlay load once',
  );
  const loads = geometryRequests.length;

  // The project viewer loads the catalog models, then the report overlay.
  const [before, after, shared] = viewer.models;
  check(before && after && shared, 'three drawn models');
  // The overlay was masked from its load until the comparison styled it, then the mask went.
  const first = calls.find(([, names]) => names.includes(shared.name));
  check(
    first?.[0] === 'report-overlays-loading' &&
      calls.findIndex(([name]) => name === 'report-overlays-loading') <
        calls.findIndex(([name]) => name === 'assembly-comparison-helpers') &&
      calls.findLast(([name]) => name === 'report-overlays-loading')?.[1].length === 0,
    `the overlay is masked from its load: ${JSON.stringify(calls.slice(0, 6))}`,
  );
  const leaves = (model, ref) => model.resolveOccurrence(ref);
  const housing = leaves(after, refs.after.housing);
  const motor = leaves(after, refs.after.motor);
  check(motor.length === 2, `the motor placement has two leaves: ${motor.length}`);

  const rows = () => layers.get('assembly-comparison') ?? [];
  const styleOf = (target) =>
    rows().find(
      (row) =>
        (row.target.model?.name ?? row.target.name) === (target.model?.name ?? target.name) &&
        (row.target.path ?? '') === (target.path ?? ''),
    )?.style;
  check(styleOf(before)?.hidden === true, 'the after view hides the before model');
  check(
    motor.every((leaf) => styleOf(leaf)?.color === colours.moved),
    'both leaves of the moved motor are blue',
  );
  // The split proposal outlines both its after members, the primary housing included.
  check(
    [...housing, ...leaves(after, refs.after.bracket)].every(
      (leaf) => styleOf(leaf)?.outline === colours.proposed,
    ),
    'the proposed split outlines the housing and the bracket',
  );

  // Pixels by hue in a capture of the view: shading changes lightness, not hue.
  const counts = async () => {
    await tick();
    const bitmap = await createImageBitmap(await viewer.capture());
    const context = new OffscreenCanvas(bitmap.width, bitmap.height).getContext('2d');
    context.drawImage(bitmap, 0, 0);
    const { data } = context.getImageData(0, 0, bitmap.width, bitmap.height);
    const result = { orange: 0, green: 0, blue: 0, red: 0, grey: 0 };
    for (let i = 0; i < data.length; i += 4) {
      const [r, g, b] = [data[i], data[i + 1], data[i + 2]];
      const max = Math.max(r, g, b);
      const min = Math.min(r, g, b);
      if (max < 40) continue;
      const saturation = (max - min) / max;
      if (saturation < 0.4) {
        // Parts without a status are bluish greys, darker than the background.
        if (max < 215 && saturation > 0.08) result.grey += 1;
        continue;
      }
      const span = max - min;
      let hue =
        max === r
          ? ((g - b) / span) * 60
          : max === g
            ? (2 + (b - r) / span) * 60
            : (4 + (r - g) / span) * 60;
      if (hue < 0) hue += 360;
      if (hue < 12 || hue >= 345) result.red += 1;
      else if (hue < 45) result.orange += 1;
      else if (hue >= 100 && hue < 160) result.green += 1;
      else if (hue >= 200 && hue < 240) result.blue += 1;
    }
    return result;
  };
  // A pick straight down at a point of the plan: the model and leaf hit first, if any.
  const pickDown = (x, y) => {
    const hit = viewer.pickRay([x, y, 200], [0, 0, -1])[0];
    return hit ? `${hit.model}:${hit.instance}` : null;
  };
  const leafKey = (leaf) => `${leaf.model.name}:${leaf.path}`;
  const removedRegion = leaves(shared, refs.overlay.removed);
  const coverInOverlay = leaves(shared, refs.overlay.cover);
  const coverBefore = leaves(before, refs.before.cover);

  const overview = await counts();
  check(
    overview.orange > 200 && overview.blue > 200 && overview.green > 200 && overview.red > 200,
    `the overview draws modified, moved, added and removed parts: ${JSON.stringify(overview)}`,
  );
  check(pickDown(0, 0) === null, 'the hole is empty and its region is not drawn in the overview');
  check(
    pickDown(60, 0) === leafKey(coverInOverlay[0]),
    `the removed cover is picked from the overlay: ${pickDown(60, 0)}`,
  );
  check(
    pickDown(10, 0) === leafKey(housing[0]),
    `the housing is picked beside its hole: ${pickDown(10, 0)}`,
  );

  const panel = document.querySelector('.golf-assembly-comparison');
  check(panel && !panel.hidden, 'the comparison panel is shown');
  check(
    /Potential split \(not confirmed\): Housing → Housing \+ Bracket/.test(panel.textContent) &&
      /Detail d1 failed: Boolean failed/.test(panel.textContent),
    `the panel lists the proposal and the failed detail: ${panel.textContent}`,
  );
  check(!document.querySelector('.golf-reports'), 'the comparison is not repeated as a report');
  const button = (label) =>
    [...panel.querySelectorAll('.golf-comparison-controls button')].find(
      (element) => element.textContent === label,
    );
  const housingRow = () => panel.querySelector('[data-placement="p0"]').textContent;

  // Details: the housing is replaced by its removed material; no geometry loads.
  button('Details').click();
  await until(() => view.dataset.comparison === 'details', 'the details view');
  const details = await counts();
  check(
    details.orange < 20 && details.red > overview.red,
    `the housing gives way to its red removed region: ${JSON.stringify({ overview, details })}`,
  );
  check(pickDown(0, 0) === leafKey(removedRegion[0]), 'the removed region is drawn and picked');
  check(pickDown(10, 0) === null, 'the replaced housing is not picked');
  // In details, the housing's row selects the region that replaces it, which is drawn.
  panel.querySelector('[data-placement="p0"] .golf-comparison-focus').click();
  check(
    viewer.selection.length === 1 &&
      viewer.selection[0].path === removedRegion[0].path &&
      viewer.selection[0].model.name === shared.name,
    `the housing row selects its drawn region: ${viewer.selection.map((item) => item.path)}`,
  );
  // The row also fitted the camera to the region; the pixel checks below need the whole scene.
  viewer.select(null);
  viewer.camera.fit();
  check(
    geometryRequests.length === loads && viewer.models.length === 3,
    'switching views loads no geometry',
  );

  // The user hides the housing while details are shown: its detail is hidden with it.
  housing[0].hidden = true;
  await until(() => !/detail: shown/.test(housingRow()), 'the detail follows the hide');
  const hiddenHousing = await counts();
  check(
    pickDown(0, 0) === null && hiddenHousing.red < details.red,
    `the region of a hidden part is neither drawn nor picked: ${JSON.stringify(hiddenHousing)}`,
  );
  housing[0].hidden = false;
  await until(() => /detail: shown/.test(housingRow()), 'the detail returns');
  check(pickDown(0, 0) === leafKey(removedRegion[0]), 'the region returns with its part');
  button('Overview').click();

  // The before view: the after model and overlay give way to the before model.
  button('Rev A').click();
  await until(() => view.dataset.comparisonContext === 'before', 'the before view');
  const beforeView = await counts();
  check(
    beforeView.green < 20 && beforeView.red > 200 && beforeView.orange > 200,
    `the before view draws the before parts, the cover red in place: ${JSON.stringify(beforeView)}`,
  );
  check(pickDown(60, 0) === leafKey(coverBefore[0]), 'the cover is picked from the before model');
  check(pickDown(0, 40) === null, 'the added bracket is not in the before view');
  button('Rev B').click();

  // A revision slider beside the comparison: the comparison draws while it is on, and the slider
  // takes the scene back when it is off.
  const withSlider = structuredClone(catalog);
  withSlider.reports.revisions = {
    status: 'complete',
    error: null,
    stale_inputs: [],
    summary: {
      revision_slider: {
        schema: 1,
        created_at: 10,
        stops: [
          { key: 'a', label: 'A', input: 'before', source: { artifact: 'before' }, original: 'a' },
          { key: 'b', label: 'B', input: 'after', source: { artifact: 'after' }, original: 'b' },
        ],
        pairs: [
          {
            from: 'a',
            to: 'b',
            common: null,
            removed: null,
            added: null,
            method: 'exact',
            fallback: null,
            deviation: null,
            ignored: 0,
            totals: { common: 0, removed: 0, added: 0, net: 0 },
          },
        ],
      },
    },
    overlays: {},
  };
  publish(withSlider);
  await until(() => document.querySelector('.golf-revisions input'), 'the revision slider');
  const besideSlider = await counts();
  check(
    besideSlider.red > 200 &&
      besideSlider.green > 200 &&
      pickDown(60, 0) === leafKey(coverInOverlay[0]),
    `the slider does not mask the comparison: ${JSON.stringify(besideSlider)}`,
  );
  button('Rev A').click();
  await until(() => view.dataset.comparisonContext === 'before', 'the before view beside a slider');
  const beforeBesideSlider = await counts();
  check(
    beforeBesideSlider.orange > 200 && pickDown(60, 0) === leafKey(coverBefore[0]),
    `the slider at its last stop does not hide the before view: ${JSON.stringify(beforeBesideSlider)}`,
  );
  button('Off').click();
  await until(() => view.dataset.comparison === 'off', 'the comparison off');
  const off = await counts();
  check(
    off.orange < 20 && off.green < 20 && off.red < 20 && off.grey > 200,
    `off, the slider draws its stop in the parts' own colours: ${JSON.stringify(off)}`,
  );
  check(
    pickDown(60, 0) === null,
    'off, the slider at the after stop draws no cover and the overlay is masked',
  );
  check(
    layers.get('assembly-comparison') === null &&
      layers.get('assembly-comparison-helpers').some((row) => row.target.name === shared.name),
    'off, the comparison draws nothing and masks its overlay',
  );
  button('Overview').click();
  publish(structuredClone(catalog));
  await until(() => !document.querySelector('.golf-revisions input'), 'the slider removed');

  // Stale in either direction: the comparison is withdrawn and its overlay masked as a whole.
  for (const side of ['before', 'after']) {
    const stale = structuredClone(catalog);
    stale.models[side].fingerprint = 'd'.repeat(64);
    publish(stale);
    await until(() => view.dataset.comparison === 'none', `withdrawal after ${side} changed`);
    check(panel.hidden, `the panel hides when ${side} changed`);
    check(
      (layers.get('assembly-comparison-helpers') ?? []).some(
        (row) => row.target.name === shared.name,
      ) && layers.get('assembly-comparison') === null,
      `the overlay is masked when ${side} changed`,
    );
    check((await counts()).red < 20, `no region is drawn when ${side} changed`);
    check(
      document.querySelector('.golf-reports summary')?.textContent === 'compare',
      'a comparison that cannot be shown is listed as a report',
    );
  }
  publish(structuredClone(catalog));
  await until(() => view.dataset.comparison === 'overview', 'the comparison on a current catalog');

  // A missing overlay makes its detail unavailable, never zero change.
  const missing = structuredClone(catalog);
  missing.reports.compare.summary.assembly_comparison.details[0].views.after.overlay = 'gone';
  publish(missing);
  await until(
    () => /cannot be shown: its geometry is not loaded/.test(panel.textContent),
    'the unavailable detail',
  );

  stop();
  stop = null;
  check(!document.querySelector('.golf-assembly-comparison'), 'disposal removes the panel');
  check(
    layers.get('assembly-comparison') === null &&
      layers.get('assembly-comparison-helpers') === null,
    'disposal clears both display layers',
  );
  check(view.dataset.comparison === undefined, 'disposal clears the stage state');
  viewer.dispose();
  viewer = null;

  // On an artifact the same report has no panel and no report list: the revision slider goes
  // from the before assembly to the after one. Here the after assembly's frame is 1 m along X of
  // the before one's: the slider draws the after model moved into the before frame.
  const shifted = structuredClone(catalog);
  shifted.reports.clearance = {
    status: 'complete',
    error: null,
    stale_inputs: [],
    summary: { mm: 3 },
    overlays: {},
  };
  shifted.reports.compare.summary.assembly_comparison.frame = {
    after_to_before: [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 1000, 0, 0, 1],
    source: 'transform',
  };
  view.replaceChildren();
  viewer = createViewer(view, { kernel: 'worker', preloadKernel: false, selectOnClick: true });
  stop = openProjectViewer(
    view,
    {
      host: 'artifact',
      resourceBase: new URL('/', location.href),
      state: { generation: 'first', catalog_id: 'one', catalog: shifted },
      projectGeometry: async (path) => new Uint8Array(files[path]),
      subscribe: () => () => {},
    },
    { viewer, acknowledge, selection: () => ({ refresh() {}, dispose() {} }) },
  );
  await until(
    () => view.querySelector('.golf-revisions input') && view.dataset.models === '2',
    'the slider and catalog models on an artifact',
  );
  check(!view.querySelector('.golf-assembly-comparison'), 'an artifact has no comparison panel');
  check(!document.querySelector('.golf-reports'), 'an artifact does not list the clearance report');
  const slider = view.querySelector('.golf-revisions').textContent;
  check(
    slider.includes('Rev A') && slider.includes('Rev B'),
    `the slider's stops are the two assemblies: ${slider}`,
  );
  // At the after stop the bracket, which only the after assembly has, is drawn and picked moved.
  const afterModel = viewer.models[1].name;
  await until(
    () => pickDown(1000, 40)?.startsWith(`${afterModel}:`),
    'the after model moved into the before frame',
  );
  check(pickDown(0, 40) === null, 'nothing is left where the after model was placed');
  // Bounds are the geometry's own; picks see the comparison's moves. The motor is moved by -10 in x.
  const motorLeaf = viewer.models[1].resolveOccurrence(refs.after.motor)[0];
  const box = motorLeaf.bounds();
  const centre = [(box.min[0] + box.max[0]) / 2, (box.min[1] + box.max[1]) / 2];
  const motorKey = `${afterModel}:${motorLeaf.path}`;
  const pickedMotor = (x) => pickDown(x, centre[1])?.startsWith(motorKey) ?? false;
  check(pickedMotor(centre[0] - 10), 'the motor stays aligned at the After stop');
  viewer.setRevisionsShown(false);
  await until(() => pickedMotor(centre[0]), 'Compare off returns the motor to its own pose');
  check(!viewer.revisionsShown, 'Compare is off on the artifact');
  check(
    [pickDown(0, 0), pickDown(60, 0)].every((hit) => !hit?.startsWith(`${viewer.models[2].name}:`)),
    'no context or detail node from the overlay is visible with Compare off',
  );
  check(
    viewer.models.length === 3 && viewer.models.slice(0, 2).every((model) => !model.hidden),
    'the catalog models remain available',
  );
  stop();
  stop = null;
  viewer.dispose();
  viewer = null;
  view.replaceChildren();
  const stale = structuredClone(shifted);
  stale.reports.compare.stale_inputs = ['after'];
  stale.reports.compare.command = 'golf analyse compare';
  viewer = createViewer(view, { kernel: 'worker', preloadKernel: false });
  stop = openProjectViewer(
    view,
    {
      host: 'artifact',
      resourceBase: new URL('/', location.href),
      state: { generation: 'first', catalog_id: 'stale', catalog: stale },
      projectGeometry: async (path) => new Uint8Array(files[path]),
      subscribe: () => () => {},
    },
    { viewer, acknowledge, selection: () => ({ refresh() {}, dispose() {} }) },
  );
  await until(
    () => view.dataset.models === '2' && view.querySelector('.golf-revision-notice'),
    'the stale comparison notice on the artifact',
  );
  check(!view.querySelector('.golf-revisions'), 'a stale comparison has no slider');
  check(
    view.querySelector('.golf-revision-notice').textContent ===
      'Comparison out of date: run golf analyse compare again',
    'the notice names the rerun command',
  );
  check(!view.querySelector('.golf-reports'), 'the artifact has no report list');
  window.__result = { ok: true };
} catch (error) {
  window.__result = { ok: false, error: String(error?.stack ?? error) };
} finally {
  stop?.();
  viewer?.dispose();
}
