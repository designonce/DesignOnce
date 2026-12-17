// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The stage follows the agent with no action from it: a build's history row, phase and what its
// script says it does, the parts the build places as it places them, the volumes golf live finds
// each part added and removed (`part_change` records), and the camera move and labelled capture
// scan of a render. Pressing on the view does not stop following; a render waits for the pointer to
// come up. A render the page follows shows on the view as its capture drew it, until the next
// query; a click on a render row shows it too, until Back to model or Escape. Once the user turns
// Follow agent off, a render leaves the camera where the user put it. A query a running script
// records frames its part and scans its faces; with following off, it only colours them for a
// moment. A part of a sub-assembly shows where its record places it, and moves when a later record
// places the sub-assembly. Changes are drawn on models of their own: the saved model's parts are
// only hidden while a change covers them, and still take clicks, so a click on a changed part
// selects the saved part, and a presentation's colours and a query's highlight on them stay as they
// are through a run that fails, a run that hands off, and the next run. The assembly tree lists
// the saved model's parts with marks for what changed, and parts the user hides there stay hidden.
// Work on another target tree clears the models shown once Follow agent is on.

import { createHash } from 'node:crypto';
import { mkdir } from 'node:fs/promises';
import { join } from 'node:path';

/** The transfers of make-follow-transfers.cjs by name, read once the page is served. */
let bytes;
/** Their SHA-256 digests by name. */
let sha;
/** The project's saved models, as `golf/project.json` gives them. */
let models = { stand: { fingerprint: 'a'.repeat(64), geometry: '/saved/before.golf-transfer' } };

async function readFixture(page, url) {
  if (bytes) return;
  const fixture = await (
    await page.request.get(new URL('/follow-transfers.json', url).href)
  ).json();
  bytes = Object.fromEntries(
    Object.entries(fixture).map(([name, base64]) => [name, Buffer.from(base64, 'base64')]),
  );
  sha = Object.fromEntries(
    Object.entries(bytes).map(([name, data]) => [
      name,
      createHash('sha256').update(data).digest('hex'),
    ]),
  );
}

/** The Content-Security-Policy golf-live's local server sends with the page. */
const PAGE_CSP =
  "default-src 'self'; script-src 'self' 'unsafe-inline' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; worker-src 'self' blob:; frame-ancestors 'none'";

export async function init(page) {
  await page.addInitScript(() => {
    window.__followState = {
      generation: 'first',
      activities: [],
      progress_id: 0,
    };
    window.__followEvents = [];
    window.EventSource = class {
      constructor() {
        this.handlers = {};
        window.__followEvents.push(this);
        setTimeout(() => this.onopen?.(), 0);
      }
      addEventListener(type, handler) {
        this.handlers[type] = handler;
      }
      close() {}
      send(type, value) {
        this.handlers[type]?.({ data: JSON.stringify(value) });
      }
    };
  });
  // The page has golf-live's Content-Security-Policy (`PAGE_CSP` in golf_live's `http.rs`), so a
  // picture it does not allow, such as one from a `blob:` URL, fails here as it does for the user.
  await page.route(
    (url) => url.pathname === '/' || url.pathname.endsWith('.html'),
    async (route) => {
      const response = await route.fetch();
      await route.fulfill({
        response,
        headers: { ...response.headers(), 'content-security-policy': PAGE_CSP },
      });
    },
  );
  const served = async (route, path) =>
    (
      await page.request.get(`http://127.0.0.1:${new URL(route.request().url()).port}${path}`)
    ).text();
  // The stage's modules import `./cinema.js` beside them; the driver serves Cinema JS at /dist/.
  await page.route(
    (url) => url.pathname === '/cinema.js',
    (route) =>
      route.fulfill({ contentType: 'text/javascript', body: "export * from '/dist/cinema.js';\n" }),
  );
  await page.route('**/components/viewer.js', async (route) =>
    route.fulfill({
      contentType: 'text/javascript',
      // The scenario reads the stage's viewer.
      body: (await served(route, '/viewer.js'))
        .replace("'../cinema.js'", "'/dist/cinema.js'")
        .replace('follow?.attach(viewer);', 'follow?.attach(viewer); window.__viewer = viewer;'),
    }),
  );
  await page.route('**/components/selection.js', async (route) =>
    route.fulfill({ contentType: 'text/javascript', body: await served(route, '/selection.js') }),
  );
  await page.route('**/components/revisions.js', async (route) =>
    route.fulfill({ contentType: 'text/javascript', body: await served(route, '/revisions.js') }),
  );
  await page.route('**/components/assembly-comparison.js', async (route) =>
    route.fulfill({
      contentType: 'text/javascript',
      body: await served(route, '/assembly-comparison.js'),
    }),
  );
  await page.route('**/state', async (route) =>
    route.fulfill({ json: await page.evaluate(() => window.__followState) }),
  );
  await page.route('**/event', (route) => route.fulfill({ json: {} }));
  await page.route('**/golf/project.json', (route) =>
    route.fulfill({ json: { models, reports: {} } }),
  );
  // The saved models, and the content-addressed files of the parts the build places.
  await page.route('**/saved/*.golf-transfer', async (route) => {
    await readFixture(page, route.request().url());
    const name = new URL(route.request().url()).pathname.split('/').at(-1).split('.')[0];
    return route.fulfill({ body: bytes[name] });
  });
  await page.route('**/files/*', async (route) => {
    await readFixture(page, route.request().url());
    const digest = new URL(route.request().url()).pathname.split('/').at(-1);
    const name = Object.keys(sha).find((key) => sha[key] === digest);
    return name ? route.fulfill({ body: bytes[name] }) : route.fulfill({ status: 404 });
  });
}

export async function run(page) {
  const check = (condition, message) => {
    if (!condition) throw new Error(message);
  };
  // With GOLF_LOOK_SCREENSHOTS set, the view in the light and the dark theme at the named moments,
  // for a person to look at.
  const screenshots = process.env.GOLF_LOOK_SCREENSHOTS;
  const look = async (name) => {
    if (!screenshots) return;
    await mkdir(screenshots, { recursive: true });
    for (let turn = 0; turn < 2; turn++) {
      const theme = await page.evaluate(() => document.documentElement.dataset.theme);
      await page.evaluate(() => new Promise((resolve) => setTimeout(resolve, 300)));
      await page
        .locator('#stage canvas')
        .first()
        .screenshot({ path: join(screenshots, `${name}-${theme}.png`) });
      await page.locator('#theme').click();
    }
  };
  /** With GOLF_LOOK_SCREENSHOTS set, the whole stage in the light and the dark theme. */
  const shot = async (name) => {
    if (!screenshots) return;
    await mkdir(screenshots, { recursive: true });
    for (let turn = 0; turn < 2; turn++) {
      const theme = await page.evaluate(() => document.documentElement.dataset.theme);
      await page.evaluate(() => new Promise((resolve) => setTimeout(resolve, 300)));
      await page
        .locator('#stage')
        .screenshot({ path: join(screenshots, `SC-${name}-${theme}.png`) });
      // On a phone the open sheet covers the theme button.
      await page.evaluate(() => document.querySelector('#theme').click());
    }
  };
  /** The run card's state, name and parts; `card` is null while it only says Connected. */
  const cards = () =>
    page.evaluate(() => {
      const card = document.querySelector('.golf-run-card');
      return {
        state: card?.dataset.state,
        icon: card?.querySelector('.golf-run-card-head .golf-run-state')?.dataset.state ?? null,
        name: card?.querySelector('.golf-run-card-name')?.textContent,
        card: card && card.dataset.quiet === undefined ? card.dataset.state : null,
        kind: card?.dataset.kind,
        about: card?.querySelector('.golf-run-card-about')?.textContent ?? '',
        title: card?.querySelector('.golf-run-card-name')?.textContent ?? '',
        steps: [...(card?.querySelectorAll('.golf-run-card-step') ?? [])].map((step) => [
          step.querySelector('.golf-run-card-step-name').textContent,
          step.dataset.state,
          step.tagName,
        ]),
        actions: [...(card?.querySelectorAll('.golf-run-card-actions button') ?? [])].map(
          (button) => [
            button.dataset.action,
            button.textContent,
            button.getAttribute('aria-pressed'),
          ],
        ),
        error: card?.querySelector('.golf-run-card-error')?.textContent ?? '',
        targets: card?.querySelector('.golf-run-card-targets > summary')?.textContent ?? '',
        targetsOpen: card?.querySelector('.golf-run-card-targets')?.open ?? null,
        // The parts of the card from the top: head, docstring, results, then the targets.
        order: [...(card?.querySelectorAll('.golf-run-card-body > *') ?? [])].map((part) =>
          part.className.replace('golf-run-card-', ''),
        ),
      };
    });
  /** Opens the history from the run card, unless it is open. */
  const openHistory = async () => {
    if ((await page.locator('.golf-run-card-history').getAttribute('aria-expanded')) !== 'true')
      await page.locator('.golf-run-card-history').click();
    await page.waitForSelector('#history[data-open]');
  };
  await readFixture(page, page.url());
  await page.waitForFunction(
    () => document.querySelector('#stage')?.dataset.models === '1' && window.__viewer,
    null,
    { timeout: 30000 },
  );

  // Nothing ran yet: the run card, right of the assembly tree, is one line that says Connected, and
  // its History button is off, as there is no history.
  await page.waitForFunction(
    () => document.querySelector('.golf-run-card-name')?.textContent === 'Connected',
  );
  const startCards = await cards();
  check(
    startCards.state === 'connected' &&
      startCards.icon === 'connected' &&
      startCards.card === null &&
      (await page.locator('.golf-run-card-history').isDisabled()),
    `the page says it is connected and nothing ran: ${JSON.stringify(startCards)}`,
  );
  const above = await page.evaluate(() => {
    const card = document.querySelector('.golf-run-card').getBoundingClientRect();
    const tree = document.querySelector('.golf-assembly-tree').getBoundingClientRect();
    return { left: card.left, right: tree.right, top: card.top, tree: tree.top };
  });
  check(
    above.left >= above.right && Math.abs(above.top - above.tree) < 1,
    `the run card is right of the assembly tree: ${JSON.stringify(above)}`,
  );
  await shot('connected');
  // On a phone, the strip at the top says the same.
  const desktop = page.viewportSize();
  await page.setViewportSize({ width: 390, height: 844 });
  await page.waitForFunction(
    () =>
      document.querySelector('#stage').dataset.phone !== undefined &&
      document.querySelector('.golf-run-strip-name')?.textContent === 'Connected',
  );
  await shot('phone-idle');
  await page.setViewportSize(desktop);
  await page.waitForFunction(() => document.querySelector('#stage').dataset.phone === undefined);

  let id = 0;
  const send = (type, data) =>
    page.evaluate((record) => window.__followEvents.at(-1).send('progress', record), {
      schema: 1,
      id: ++id,
      type,
      data,
    });
  const now = () => Date.now() / 1000;
  const view = () => page.evaluate(() => window.__viewer.getView());
  const turned = (a, b) => Math.hypot(...a.direction.map((v, k) => v - b.direction[k]));

  const build = {
    id: 0,
    tool: 'build',
    started: now(),
    finished: null,
    arguments: { entry: 'stand' },
    about: 'Builds the stand.\nAdds a bracket.',
    presentation: {},
    error: false,
    result: null,
  };

  const savedLook = () =>
    page.evaluate(() => {
      const { opacity, depthMode } = window.__viewer.models[0].style();
      return { opacity, depthMode };
    });
  // Each part's look, by its node path: its own opacity and depth mode.
  const partLooks = () =>
    page.evaluate(() => {
      const out = {};
      window.__viewer.models[0].traverse((node) => {
        if (!('faceIds' in node)) return;
        const { opacity, depthMode } = node.style() ?? {};
        out[node.path] = { opacity: opacity ?? null, depthMode: depthMode ?? null };
      });
      return out;
    });
  const partsBefore = await partLooks();
  check(
    Object.keys(partsBefore).length >= 2,
    `the stand has parts: ${JSON.stringify(partsBefore)}`,
  );
  // An input that gave the stand its first part is out of date: that part alone is see-through and
  // under the rest; the stand's other parts and the stand itself stay as they are.
  await send('model_state', {
    model: 'stand',
    state: 'out_of_date',
    fingerprint: models.stand.fingerprint,
    reason: 'its input plate is out of date',
    parts: [{ state: 'out_of_date', reason: 'its input plate is out of date', nodes: [[0, 1]] }],
  });
  await page.waitForFunction(
    () => window.__viewer.models[0].node('/0').style()?.depthMode === 'underlay',
    null,
    { timeout: 10000 },
  );
  const onePart = await partLooks();
  check(
    onePart['/0'].opacity === 0.18 &&
      Object.entries(onePart)
        .filter(([path]) => path !== '/0')
        .every(([path, look]) => JSON.stringify(look) === JSON.stringify(partsBefore[path])) &&
      (await savedLook()).depthMode !== 'underlay',
    `only the input's part is out of date: ${JSON.stringify(onePart)}`,
  );
  await look('one-part');

  // The agent edited the stand's script: the saved model is out of date, see-through and drawn
  // under the rest, so the parts the build sends draw over it whole.
  await send('model_state', {
    model: 'stand',
    state: 'out_of_date',
    fingerprint: models.stand.fingerprint,
    reason: 'src/stand.py changed',
  });
  await page.waitForFunction(
    () => window.__viewer.models[0].style().depthMode === 'underlay',
    null,
    { timeout: 10000 },
  );
  const wholeParts = await partLooks();
  // Every part takes the model's look, the first part as the others.
  check(
    Object.values(wholeParts).every(
      (look) => look.opacity === 0.18 && look.depthMode === 'underlay',
    ),
    `a record of the whole model marks every part alike: ${JSON.stringify(wholeParts)}`,
  );

  // The build starts: the history's running row names it, what its script does, then its phase.
  await send('activity_started', { activity: build });
  await send('activity_phase', { activity: 0, phase: 'script' });
  await page.waitForFunction(() => {
    const row = document.querySelector('.golf-history-row[data-running][data-key="0"]');
    const line = row?.querySelector('.golf-history-line')?.textContent ?? '';
    return (
      line.startsWith('Building stand') &&
      line.endsWith('· script') &&
      row.querySelector('.golf-history-about')?.textContent === 'Builds the stand.\nAdds a bracket.'
    );
  });

  // The run card, right of the status card: what the script does, then the targets in the order
  // they build, each with its state, folded to the one building now. The status card names the
  // script, with a spinner.
  const at = now();
  await send('activity_targets', {
    activity: 0,
    targets: [
      { target: 'plate', state: 'built', started: at - 3, finished: at },
      { target: 'leg', state: 'building', started: at },
      { target: 'top', state: 'queued' },
      { target: 'stand', state: 'queued' },
    ],
  });
  await page.waitForFunction(
    () => document.querySelectorAll('.golf-run-card-step').length === 3,
    null,
    { timeout: 10000 },
  );
  const runningCards = await cards();
  check(
    runningCards.state === 'running' &&
      runningCards.icon === 'running' &&
      runningCards.name === 'build stand' &&
      runningCards.card === 'running' &&
      runningCards.about === 'Builds the stand.\nAdds a bracket.' &&
      runningCards.targets === 'Building leg · 2 of 3' &&
      runningCards.targetsOpen === false &&
      JSON.stringify(runningCards.steps) ===
        JSON.stringify([
          ['plate', 'built', 'DIV'],
          ['leg', 'building', 'DIV'],
          ['top', 'queued', 'DIV'],
        ]),
    `the run card lists the targets in build order: ${JSON.stringify(runningCards)}`,
  );
  // The user opens the list; the page keeps that choice for later runs.
  await page.locator('.golf-run-card-targets > summary').click();
  // The browser dispatches toggle in a later task, after the list has opened.
  await page.waitForFunction(() => localStorage.getItem('golf-live-run-targets') === 'open');
  const placed = await page.evaluate(() => {
    const box = (selector) => document.querySelector(selector).getBoundingClientRect();
    return {
      card: box('.golf-run-card'),
      tree: box('.golf-assembly-tree'),
      step: box('.golf-run-card-step'),
      kept: localStorage.getItem('golf-live-run-targets'),
    };
  });
  check(
    placed.card.left >= placed.tree.right && placed.step.height > 0 && placed.kept === 'open',
    `the run card sits right of the tree, its targets open: ${JSON.stringify(placed)}`,
  );
  // A new part shows at once, beside the saved model.
  const before = await page.evaluate(() => window.__viewer.models.length);
  await send('part_shown', {
    activity: 0,
    target: 'stand',
    part: 'stand.bracket',
    index: 0,
    blob: sha.bracket,
    bytes: bytes.bracket.length,
  });
  await page.waitForFunction((count) => window.__viewer.models.length === count + 1, before, {
    timeout: 10000,
  });
  const streamed = await page.evaluate(() => {
    const out = [];
    window.__viewer.models.at(-1).traverse((node) => {
      if ('faceIds' in node) out.push(node.name);
    });
    return out;
  });
  check(streamed.join() === 'bracket', `the new part shows: ${streamed}`);
  // While the build runs, the new part is being built: it pulses between see-through and solid,
  // drawn over everything.
  const pulsing = await page.evaluate(
    () =>
      new Promise((resolve) => {
        const model = window.__viewer.models.at(-1);
        const seen = new Set();
        const timer = setInterval(() => seen.add(model.style().opacity), 50);
        setTimeout(() => {
          clearInterval(timer);
          resolve({
            depthMode: model.style().depthMode,
            low: Math.min(...seen),
            high: Math.max(...seen),
          });
        }, 1600);
      }),
  );
  check(
    pulsing.depthMode === 'overlay' && pulsing.low < 0.5 && pulsing.high > 0.9,
    `the part being built pulses over everything: ${JSON.stringify(pulsing)}`,
  );
  const ghost = await savedLook();
  check(
    ghost.depthMode === 'underlay' &&
      ghost.opacity === 0.18 &&
      (await page.evaluate(() => window.__viewer.models.at(-1).style().depthMode)) !== 'underlay',
    `the new part draws over the out-of-date saved model: ${JSON.stringify(ghost)}`,
  );
  await look('whole-streaming');
  await shot('running');

  // A presentation's colour on a face of the saved block: the changes the build shows leave it.
  const presentedFace = await page.evaluate(() => {
    let block;
    window.__viewer.models[0].traverse((node) => {
      if ('faceIds' in node && node.name === 'block') block = node;
    });
    window.__presentedBlock = block;
    block.faces([block.faceIds[0]]).style({ color: '#123456' });
    return block.faceIds[0];
  });

  // A part the saved model has: the saved block gives way to the new one, hidden but still taking
  // clicks.
  await send('part_shown', {
    activity: 0,
    target: 'stand',
    part: 'stand.block',
    index: 1,
    blob: sha.block,
    bytes: bytes.block.length,
  });
  await page.waitForFunction((count) => window.__viewer.models.length === count + 2, before, {
    timeout: 10000,
  });
  await page.evaluate(() => {
    // Each part drawn, by its model's name and its own name: its own styles and its faces'.
    window.__drawn = () => {
      const out = {};
      for (const model of window.__viewer.models)
        model.traverse((node) => {
          if (!('faceIds' in node)) return;
          const own = node.style() ?? {};
          out[model.name] ??= {};
          out[model.name][node.name] = {
            visible: own.visible ?? true,
            opacity: own.opacity ?? 1,
            color: own.color ?? null,
            pickable: own.pickable ?? true,
            outline: own.outline ?? null,
            surface: own.surface ?? null,
            size: (({ min, max }) => [0, 1, 2].map((k) => max[k] - min[k]))(node.bounds()),
            faces: node.faceIds.map((face) => {
              const style = node.faces([face]).style() ?? {};
              return {
                id: face,
                color: style.color ?? null,
                visible: style.visible ?? true,
              };
            }),
          };
        });
      return out;
    };
  });
  const savedName = await page.evaluate(() => window.__presentedBlock.model.name);
  // The saved model is replaced part by part: its block gives way to the new block, its other
  // parts stay, out of date, under the new ones.
  const parts = await page.evaluate(() => {
    const out = {};
    window.__viewer.models[0].traverse((node) => {
      if ('faceIds' in node) out[node.name] = node.style().visible;
    });
    return out;
  });
  check(
    parts.block === false && Object.values(parts).filter(Boolean).length >= 1,
    `the saved model's other parts still show: ${JSON.stringify(parts)}`,
  );
  // The model is current again; the rest of the scenario draws it opaque.
  await send('model_state', { model: 'stand', state: 'current', fingerprint: null });
  await page.waitForFunction(() => window.__viewer.models[0].style().depthMode === 'normal');
  let drawn = await page.evaluate(() => window.__drawn());
  check(
    drawn[savedName].block.visible === false &&
      drawn[savedName].block.pickable === 'hidden' &&
      drawn[savedName].block.faces[0].color === '#123456' &&
      drawn[savedName].block.faces.slice(1).every((face) => !face.color),
    `the saved block is hidden, takes clicks, and keeps its colours: ${JSON.stringify(drawn[savedName].block)}`,
  );

  // golf live finds the block gained a hole: the hole's volume shows red and see-through in place of
  // the block, which is faint; the face of the cylinder on the wall of the hole is not drawn.
  const blockHidden = JSON.parse(bytes.blockHidden.toString());
  await send('part_change', {
    activity: 0,
    target: 'stand',
    part: 'stand.block',
    change: 'changed',
    of: sha.block,
    blob: sha.blockChange,
    bytes: bytes.blockChange.length,
    method: 'exact',
    added_mm3: 0,
    removed_mm3: 3141.6,
    hidden: blockHidden,
  });
  await page.waitForFunction((count) => window.__viewer.models.length === count + 3, before, {
    timeout: 10000,
  });
  drawn = await page.evaluate(() => window.__drawn());
  const changeName = Object.keys(drawn).find((name) => drawn[name]['removed[0]']);
  check(changeName, `a model draws the change: ${Object.keys(drawn)}`);
  const changeDrawn = drawn[changeName];
  check(
    Object.keys(changeDrawn).sort().join() === 'kept[0],removed[0]',
    `only the kept block and the hole's volume are drawn: ${Object.keys(changeDrawn)}`,
  );
  const hole = changeDrawn['removed[0]'];
  check(
    hole.color === '#db2924' &&
      hole.opacity > 0 &&
      hole.opacity < 1 &&
      hole.pickable === false &&
      Math.abs(hole.size[0] - 10) < 0.5 &&
      Math.abs(hole.size[1] - 10) < 0.5,
    `the hole's volume, 10 mm across, is see-through red and takes no clicks: ${JSON.stringify(hole)}`,
  );
  check(
    JSON.stringify(hole.faces.filter((face) => !face.visible).map((face) => face.id)) ===
      JSON.stringify(blockHidden['removed[0]']),
    `the cylinder's side on the hole's wall is not drawn: ${JSON.stringify(hole.faces)}`,
  );
  const keptBlock = changeDrawn['kept[0]'];
  check(
    Math.abs(keptBlock.opacity - 0.2) < 1e-6 &&
      keptBlock.pickable === false &&
      keptBlock.faces.every((face) => !face.color),
    `the block it kept is faint and not marked: ${JSON.stringify(keptBlock)}`,
  );
  const streamedBlock = Object.entries(drawn).find(
    ([name, parts]) => name !== savedName && parts.block,
  );
  check(
    streamedBlock &&
      (await page.evaluate(
        (name) => window.__viewer.models.find((model) => model.name === name).hidden,
        streamedBlock[0],
      )),
    'the streamed block gives way to the change',
  );

  // The plate stays clickable: a click on its top, beside the holes, selects the saved block.
  const top = await page.evaluate(() => {
    const { min, max } = window.__presentedBlock.bounds();
    const p = window.__viewer.screenPosition([min[0] + 4, (min[1] + max[1]) / 2, max[2]]);
    const rect = document.querySelector('#stage canvas').getBoundingClientRect();
    return { x: rect.left + p.x, y: rect.top + p.y, visible: p.visible };
  });
  check(top.visible, 'the top of the block is in view');
  await page.mouse.click(top.x, top.y);
  const picked = await page.evaluate(() => {
    const item = window.__viewer.selection[0];
    const instance = item?.instance ?? item;
    return instance ? { model: instance.model?.name, name: instance.name } : null;
  });
  check(
    picked?.model === savedName && picked?.name === 'block',
    `a click on the changed block selects the saved block: ${JSON.stringify(picked)}`,
  );
  // While the user selects it, the saved block shows in place of the change, so the selection's
  // colours show on what is drawn; the change draws again once nothing is selected.
  const covered = (want) =>
    page.waitForFunction(
      ({ saved, change, want }) => {
        const models = window.__viewer.models;
        const block = models.find((model) => model.name === saved)?.find('block');
        const drawn = models.find((model) => model.name === change);
        const shows = block?.style()?.visible !== false;
        return drawn && (want ? !shows && !drawn.hidden : shows && drawn.hidden);
      },
      { saved: savedName, change: changeName, want },
      { timeout: 10000 },
    );
  await covered(false);
  await page.evaluate(() => window.__viewer.select([]));
  await covered(true);
  // The change covers the saved block and leaves the presentation's colour on it.
  const presented = await page.evaluate(
    (id) => window.__presentedBlock.faces([id]).style()?.color ?? null,
    presentedFace,
  );
  check(presented === '#123456', `the presentation's colour stays: ${presented}`);

  // A bolt placed in a sub-assembly shows where the sub-assembly places it; once the sub-assembly
  // goes into the stand, a record with the longer path replaces it and the same bolt moves.
  const translation = (x, y, z) => [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, x, y, z, 1];
  const beforeBolt = await page.evaluate(() => window.__viewer.models.length);
  await send('part_shown', {
    activity: 0,
    target: 'stand',
    part: 'side.bolt',
    index: 2,
    blob: sha.bolt,
    bytes: bytes.bolt.length,
    location: translation(0, 80, 0),
  });
  const boltAt = () =>
    page.evaluate(() => {
      const found = window.__viewer.models.filter((model) => {
        let bolt = false;
        model.traverse((node) => {
          if ('faceIds' in node && node.name === 'bolt') bolt = true;
        });
        return bolt;
      });
      return { count: found.length, position: found[0]?.style()?.position };
    });
  await page.waitForFunction((count) => window.__viewer.models.length === count + 1, beforeBolt, {
    timeout: 10000,
  });
  let bolt = await boltAt();
  check(
    bolt.count === 1 && JSON.stringify(bolt.position) === '[0,80,0]',
    `the bolt shows where the sub-assembly places it: ${JSON.stringify(bolt)}`,
  );
  await send('part_shown', {
    activity: 0,
    target: 'stand',
    part: 'stand.side.bolt',
    index: 3,
    blob: sha.bolt,
    bytes: bytes.bolt.length,
    location: translation(0, 80, 40),
    replaces: 'side.bolt',
  });
  await page.waitForFunction(
    () =>
      window.__viewer.models.some(
        (model) => JSON.stringify(model.style()?.position) === '[0,80,40]',
      ),
    null,
    { timeout: 10000 },
  );
  bolt = await boltAt();
  check(bolt.count === 1, `the replaced bolt is gone: ${bolt.count} bolts`);
  check(
    (await page.evaluate(() => window.__viewer.models.length)) === beforeBolt + 1,
    'the bolt moved; no model was added',
  );
  // golf live compared the bolt where the sub-assembly placed it: that is no old place of the bolt,
  // so the page draws no outline for the shorter path.
  await send('part_change', {
    activity: 0,
    target: 'stand',
    part: 'side.bolt',
    change: 'moved',
    blob: sha.bolt,
    bytes: bytes.bolt.length,
    location: translation(0, 80, 0),
    old_location: translation(0, 0, 0),
  });
  await page.waitForTimeout(1000);
  check(
    (await page.evaluate(() => window.__viewer.models.length)) === beforeBolt + 1,
    'a change of a part placed in a sub-assembly that a longer path replaced is not drawn',
  );

  // The build saves its model and finishes: its history row says so, the parts it showed give way to the
  // saved model. golf live then finds what changed in each part: the block's hole, the new bracket,
  // and the pin as it was. The changed parts of the saved model are hidden, not marked.
  models = { stand: { fingerprint: 'b'.repeat(64), geometry: '/saved/after.golf-transfer' } };
  // golf live's finished activity keeps the targets its run listed.
  await send('activity_finished', {
    activity: {
      ...build,
      finished: now(),
      result: { artifact: 'stand', fingerprint: 'b'.repeat(64) },
      targets: ['plate', 'leg', 'top', 'stand'].map((target) => ({
        target,
        state: target === 'leg' ? 'reused' : 'built',
        started: at,
        finished: at + 1,
      })),
    },
  });
  await page.waitForFunction(() => !document.querySelector('.golf-history-row[data-running]'));
  await page.waitForFunction(() =>
    document
      .querySelector('.golf-history-row[data-key="0"] .golf-history-line')
      ?.textContent.startsWith('Built stand · '),
  );
  // The parts are built: none pulses or draws over the rest any longer.
  await page.waitForFunction(
    () =>
      window.__viewer.models.every((model) => {
        const { depthMode, opacity } = model.style();
        return depthMode === 'normal' && opacity === 1;
      }),
    null,
    { timeout: 5000 },
  );
  // The new saved model, and the block's change golf live sent while the run went: the parts the
  // run streamed, the bolt too, went with the hand-off.
  await page.waitForFunction(
    () => {
      const shown = window.__viewer.models;
      let bolt = false;
      for (const model of shown)
        model.traverse((node) => {
          if (node.name === 'bolt') bolt = true;
        });
      return shown.length === 2 && shown.some((model) => model.find('bracket')) && !bolt;
    },
    null,
    { timeout: 15000 },
  );
  const change = (part, kind, extra = {}) =>
    send('part_change', { activity: 0, target: 'stand', part, change: kind, ...extra });
  await change('stand.block', 'changed', {
    blob: sha.blockChange,
    bytes: bytes.blockChange.length,
    method: 'exact',
    hidden: blockHidden,
  });
  await change('stand.bracket', 'new', {
    blob: sha.bracketChange,
    bytes: bytes.bracketChange.length,
  });
  await change('stand.pin', 'same');
  await page.waitForFunction(() => window.__viewer.models.length === 3, null, { timeout: 15000 });
  await page
    .waitForFunction(
      () =>
        document
          .querySelector('.golf-run-card [data-action="changes"]')
          ?.getAttribute('aria-pressed') === 'true',
      null,
      { timeout: 10000 },
    )
    .catch(async (error) => {
      throw new Error(`the run card offers the changes: ${JSON.stringify(await cards())}`, {
        cause: error,
      });
    });
  drawn = await page.evaluate(() => window.__drawn());
  const savedAfter = Object.keys(drawn).find((name) => drawn[name].pin);
  const plainParts = drawn[savedAfter];
  check(
    !plainParts.block.visible &&
      plainParts.block.pickable === 'hidden' &&
      !plainParts.bracket.visible &&
      plainParts.bracket.pickable === 'hidden' &&
      // The pin, which the build left as it was, is hidden in the tree while the changes show.
      !plainParts.pin.visible &&
      plainParts.pin.pickable === true &&
      Object.values(plainParts).every((part) => part.faces.every((face) => !face.color)),
    `the saved model is not marked; its changed parts are hidden: ${JSON.stringify(plainParts)}`,
  );
  const added = Object.values(drawn).find((parts) => parts['added[0]'])?.['added[0]'];
  check(
    added?.color === '#2eb842' && added.opacity === 1 && added.pickable === false,
    `the new bracket is solid green: ${JSON.stringify(added)}`,
  );
  // The build's card stays, with a check, and a toggle for its changes: on, with main's revision
  // slider over the changed block, starting halfway between before and after.
  await page.waitForFunction(
    () =>
      document
        .querySelector('.golf-run-card [data-action="changes"]')
        ?.getAttribute('aria-pressed') === 'true' && document.querySelector('.golf-revisions'),
    null,
    { timeout: 10000 },
  );
  const builtCards = await cards();
  check(
    builtCards.state === 'done' &&
      builtCards.icon === 'done' &&
      builtCards.card === 'done' &&
      builtCards.actions.some(
        ([action, text]) => action === 'changes' && text === 'Changes · 2 parts',
      ) &&
      builtCards.targets === '3 targets: 2 built, 1 reused' &&
      builtCards.targetsOpen === true &&
      builtCards.order.join() === 'about,line,actions,targets',
    `the finished build's card offers its changes above its targets: ${JSON.stringify(builtCards)}`,
  );
  // The slider shows at the top centre, right of the cards, and the agent's labels go under it.
  const slider = await page.evaluate(() => {
    const box = (selector) => document.querySelector(selector).getBoundingClientRect();
    const stage = document.querySelector('#stage');
    return {
      position: Number(document.querySelector('.golf-revisions input').value),
      labels: [...document.querySelectorAll('.golf-revisions-label')].map((l) => l.textContent),
      slider: box('.golf-revisions'),
      card: box('.golf-run-card'),
      stage: box('#stage'),
      under: getComputedStyle(stage).getPropertyValue('--golf-revisions-bottom').trim(),
    };
  });
  check(
    slider.position === 0.5 &&
      slider.labels.join() === 'Before,After' &&
      slider.slider.top - slider.stage.top < 20 &&
      slider.slider.left >= slider.card.right &&
      slider.under === `${Math.round(slider.slider.bottom - slider.stage.top)}px`,
    `the slider compares before and after at the top centre: ${JSON.stringify(slider)}`,
  );
  // Where the slider has no room right of the cards, it goes to the bottom centre at full width.
  const wide = page.viewportSize();
  await page.setViewportSize({ width: 900, height: wide.height });
  const narrowSlider = () =>
    page.evaluate(() => {
      const { left, right, top, bottom, width } = document
        .querySelector('.golf-revisions')
        .getBoundingClientRect();
      const stage = document.querySelector('#stage').getBoundingClientRect();
      return {
        left,
        right,
        top,
        bottom,
        width,
        stage: { width: stage.width, bottom: stage.bottom },
      };
    });
  await page
    .waitForFunction(
      () => {
        const box = document.querySelector('.golf-revisions').getBoundingClientRect();
        const stage = document.querySelector('#stage').getBoundingClientRect();
        return (
          box.width >= 400 &&
          Math.abs((box.left + box.right) / 2 - (stage.left + stage.right) / 2) < 2 &&
          stage.bottom - box.bottom < 80
        );
      },
      null,
      { timeout: 5000 },
    )
    .catch(async () => {
      throw new Error(
        `the narrow slider is not at the bottom centre: ${JSON.stringify(await narrowSlider())}`,
      );
    });
  await page.setViewportSize(wide);
  // While the changes show, the part the build left as it was, the pin, is hidden in the
  // assembly tree, where the user can show it again.
  const pinState = () =>
    page.evaluate(() => ({
      hidden: window.__viewer.models.find((model) => model.find('pin')).find('pin').hidden,
      eye: document
        .querySelector(
          '.golf-assembly-row:has(.golf-assembly-eye[aria-label$=" pin"]) .golf-assembly-eye',
        )
        ?.getAttribute('aria-label'),
    }));
  const pinOn = await pinState();
  check(
    pinOn.hidden === true && pinOn.eye === 'Show pin',
    `the unchanged pin is hidden in the tree while the changes show: ${JSON.stringify(pinOn)}`,
  );
  await shot('finished-build');
  const changesButton = page.locator('.golf-run-card [data-action="changes"]');
  const pinEyeOf = (label) => page.locator(`.golf-assembly-eye[aria-label="${label} pin"]`);
  // The user shows the pin again with its eye; turning the changes off leaves it shown.
  await pinEyeOf('Show').click({ force: true });
  await page.waitForFunction(
    () => !window.__viewer.models.find((model) => model.find('pin')).find('pin').hidden,
  );
  await changesButton.click();
  await page.waitForFunction(
    () =>
      !document.querySelector('.golf-revisions') &&
      document
        .querySelector('.golf-run-card [data-action="changes"]')
        ?.getAttribute('aria-pressed') === 'false',
    null,
    { timeout: 10000 },
  );
  const changesOff = await page.evaluate(() => {
    const models = window.__viewer.models;
    const saved = models.find((model) => model.find('pin'));
    return {
      block: saved.find('block').style()?.visible !== false,
      changes: models.filter((model) => model !== saved).every((model) => model.hidden),
    };
  });
  check(
    changesOff.block && changesOff.changes && (await pinState()).hidden === false,
    `with the changes off, the saved parts show and no change: ${JSON.stringify(changesOff)}`,
  );
  // A part the user hid stays hidden when the changes go on and off again.
  const changesShown = (on) =>
    page.waitForFunction(
      (want) => Boolean(document.querySelector('.golf-revisions')) === want,
      on,
      {
        timeout: 10000,
      },
    );
  await pinEyeOf('Hide').click({ force: true });
  await changesButton.click();
  await changesShown(true);
  await changesButton.click();
  await changesShown(false);
  const userHid = await pinState();
  check(
    userHid.hidden === true && userHid.eye === 'Show pin',
    `the pin the user hid stays hidden: ${JSON.stringify(userHid)}`,
  );
  await pinEyeOf('Show').click({ force: true });
  await changesButton.click();
  await page.waitForFunction(
    () =>
      document.querySelector('.golf-revisions') &&
      window.__viewer.models
        .find((model) => model.find('pin'))
        .find('block')
        .style()?.visible === false &&
      window.__viewer.models.find((model) => model.find('pin')).find('pin').hidden,
    null,
    { timeout: 10000 },
  );
  // The assembly tree marks what the build changed: the block changed, the bracket added.
  await page.waitForFunction(
    () => {
      const marks = {};
      for (const row of document.querySelectorAll('.golf-assembly-row'))
        marks[row.querySelector('.golf-assembly-name').textContent] = row.dataset.marks;
      return marks.block === 'changed' && marks.bracket === 'added' && marks.pin === undefined;
    },
    null,
    { timeout: 10000 },
  );
  // The changed block's row is not struck through: the user did not hide it. Its eye hides the block
  // and its change; showing it again draws the change, with the saved block still hidden under it.
  const nameRow = (name) =>
    page.locator('.golf-assembly-row', {
      has: page.locator('.golf-assembly-name', { hasText: new RegExp(`^${name}$`) }),
    });
  const showBlock = () => nameRow('block').locator('.golf-assembly-eye[aria-label="Show block"]');
  check(
    (await nameRow('block').getAttribute('aria-disabled')) === 'false' &&
      (await nameRow('block').locator('.golf-assembly-eye[aria-label="Hide block"]').count()) === 1,
    'the row of a part a change draws over shows the part as shown',
  );
  /** The saved block's state, and whether the model that draws its change is hidden. */
  const blockState = () =>
    page.evaluate(() => {
      const models = window.__viewer.models;
      const block = models.find((model) => model.find('pin'))?.find('block');
      const change = models.find((model) => model.find('kept[0]'));
      return {
        hidden: block?.hidden,
        shown: block?.shown,
        visible: block?.style()?.visible ?? true,
        pickable: block?.style()?.pickable ?? true,
        change: change ? change.hidden : null,
      };
    });
  await nameRow('block').locator('.golf-assembly-eye[aria-label="Hide block"]').click();
  await page.waitForFunction(
    () => window.__viewer.models.find((model) => model.find('kept[0]'))?.hidden === true,
    null,
    { timeout: 10000 },
  );
  let state = await blockState();
  check(
    state.hidden === true && state.change === true && state.pickable !== 'hidden',
    `a part the user hid is not drawn, nor its change, and takes no clicks: ${JSON.stringify(state)}`,
  );
  // A hidden row is aria-disabled, as Cinema JS's tree marks it, so the click skips that check. The
  // tree draws its rows again as models come and go: wait for the row it draws last.
  await showBlock().waitFor({ state: 'visible', timeout: 10000 });
  await showBlock().click({ force: true });
  await page.waitForFunction(
    () => window.__viewer.models.find((model) => model.find('kept[0]'))?.hidden === false,
    null,
    { timeout: 10000 },
  );
  state = await blockState();
  check(
    state.hidden === false &&
      state.shown === false &&
      state.visible === false &&
      state.pickable === 'hidden' &&
      state.change === false,
    `showing the part draws its change again, not the saved part over it: ${JSON.stringify(state)}`,
  );
  await nameRow('block').locator('.golf-assembly-isolate[aria-label="Isolate block"]').click();
  await page.waitForFunction(
    () => window.__viewer.models.find((model) => model.find('pin'))?.find('pin').hidden === true,
    null,
    { timeout: 10000 },
  );
  state = await blockState();
  check(
    !state.shown && state.visible === false && state.change === false,
    `isolating the changed part leaves its change drawn: ${JSON.stringify(state)}`,
  );
  await nameRow('block')
    .locator('.golf-assembly-isolate[aria-label="Show all, not only block"]')
    .click();
  await page.waitForFunction(
    () => window.__viewer.models.find((model) => model.find('pin'))?.find('pin').hidden === false,
    null,
    { timeout: 10000 },
  );
  // golf inspect of the changed block: its faces are coloured on the saved block, which shows in
  // place of the change while the colour lasts.
  const inspectedFace = await page.evaluate(
    () => window.__viewer.models.find((model) => model.find('pin')).find('block').faceIds[0],
  );
  const changedInspect = {
    id: 40,
    tool: 'inspect',
    started: now(),
    finished: null,
    arguments: { artifact: 'stand' },
    presentation: { artifact: 'stand', parts: ['stand.block'], faces: [inspectedFace] },
    error: false,
    result: null,
  };
  await send('activity_started', { activity: changedInspect });
  await send('activity_finished', {
    activity: { ...changedInspect, finished: now(), result: {} },
  });
  await page.waitForFunction(
    (id) => {
      const block = window.__viewer.models.find((model) => model.find('pin'))?.find('block');
      const change = window.__viewer.models.find((model) => model.find('kept[0]'));
      return (
        block?.faces([id]).style()?.color === '#2f74e0' &&
        block.style()?.visible !== false &&
        change?.hidden === true
      );
    },
    inspectedFace,
    { timeout: 10000 },
  );
  // The page follows: the inspect scan plays on the saved block, then ends.
  await page.waitForFunction(
    () => document.querySelector('.golf-scan-label')?.textContent === 'Agent Inspecting Geometry',
    null,
    { timeout: 10000 },
  );
  await page.waitForFunction(() => !document.querySelector('.golf-scan-line'), null, {
    timeout: 10000,
  });
  // A presentation colours a face of the saved block while the change draws it: the next run of
  // the stand, later, takes the changes away and leaves the colour.
  const presentedAfter = await page.evaluate(() => {
    const block = window.__viewer.models.find((model) => model.find('pin')).find('block');
    block.faces([block.faceIds[2]]).style({ color: '#654321' });
    return block.faceIds[2];
  });

  // A render while the page follows: the camera moves to the render's view and the scan plays.
  const start = await view();
  await send('activity_started', {
    activity: {
      id: 1,
      tool: 'render',
      started: now(),
      finished: null,
      arguments: { artifact: 'stand', views: ['top'] },
      presentation: {},
      error: false,
      result: null,
    },
  });
  await page.waitForFunction(() => document.querySelector('.golf-scan-line'), null, {
    timeout: 10000,
  });
  check(
    (await page.locator('.golf-scan-label').textContent()) === 'Agent Viewing Geometry',
    'the capture scan says the agent views the geometry',
  );
  await page.waitForFunction(() => !document.querySelector('.golf-scan-line'), null, {
    timeout: 10000,
  });
  const rendered = await view();
  check(turned(start, rendered) > 0.1, 'the camera moved to the render’s view');
  check(
    await page.evaluate(
      (id) =>
        window.__viewer.models
          .find((model) => model.find('pin'))
          .find('block')
          .faces([id])
          .style()?.color !== '#2f74e0',
      inspectedFace,
    ),
    'the render shows as its capture drew it, without the query’s colour',
  );
  check(
    Math.abs(Math.abs(rendered.direction[2]) - 1) < 1e-3,
    `the camera looks down for a top view: ${rendered.direction}`,
  );
  await send('activity_finished', {
    activity: {
      id: 1,
      tool: 'render',
      started: now() - 1,
      finished: now(),
      arguments: { artifact: 'stand', views: ['top'] },
      presentation: {},
      error: false,
      awaits_capture: false,
      result: { artifact: 'stand', model_fingerprint: 'b'.repeat(64) },
    },
  });

  // A section render while the page follows: the view shows what its capture drew, with the same
  // camera, section, hidden and faint parts and hidden edges, and the other models put away.
  const middle = await page.evaluate(() => {
    let block;
    window.__viewer.models
      .find((model) => model.find('pin'))
      .traverse((node) => {
        if ('faceIds' in node && node.name === 'block') block = node;
      });
    const { min, max } = block.bounds();
    return (min[0] + max[0]) / 2;
  });
  const sectionRequest = {
    artifact: 'stand',
    views: ['top'],
    section: [[1, 0, 0, middle]],
    hidden: ['pin'],
    faint: ['bracket'],
    show_hidden_edges: true,
  };
  await send('activity_started', {
    activity: {
      id: 20,
      tool: 'render',
      started: now(),
      finished: null,
      arguments: sectionRequest,
      presentation: {},
      error: false,
      result: null,
    },
  });
  await page.waitForFunction(() => document.querySelector('.golf-scan-line'), null, {
    timeout: 10000,
  });
  await page.waitForFunction(() => !document.querySelector('.golf-scan-line'), null, {
    timeout: 10000,
  });
  /** What the view shows against what `request`'s capture draws. */
  const shownAgainst = (request) =>
    page.evaluate(async (request) => {
      const { renderCamera, look } = await import('/dist/cinema.js');
      const viewer = window.__viewer;
      const saved = viewer.models.find((model) => model.find('pin'));
      const styles = {};
      saved.traverse((node) => {
        if ('faceIds' in node) styles[node.name] = node.style() ?? {};
      });
      const list = (v) => (Array.isArray(v) ? v : (v?.toArray?.() ?? [v.x, v.y, v.z]));
      const near = (a, b) => list(a).every((value, k) => Math.abs(value - list(b)[k]) < 1e-6);
      const camera = renderCamera(viewer, saved, request, request.views[0]);
      const view = viewer.getView();
      const length = Math.hypot(...request.section[0].slice(0, 3));
      return {
        sections: viewer.sections.map((section) => section.plane),
        sameSection:
          viewer.sections.length === request.section.length &&
          viewer.sections.every((section, k) =>
            section.plane.every(
              (value, i) => Math.abs(value - request.section[k][i] / length) < 1e-9,
            ),
          ),
        hiddenEdges: viewer.hiddenEdges,
        pin: styles.pin.visible,
        bracket: styles.bracket.opacity,
        faint: look.faintOpacity,
        others: viewer.models
          .filter((model) => model.name !== saved.name)
          .map((model) => [model.name, model.style()?.visible ?? true]),
        camera:
          near(camera.direction, view.direction) &&
          near(camera.target, view.target) &&
          Math.abs(camera.height - view.height) < 1e-6,
        bar: !document.querySelector('.golf-follow-replay').hidden,
      };
    }, request);
  const sectionView = await shownAgainst(sectionRequest);
  check(
    sectionView.sameSection &&
      sectionView.hiddenEdges === true &&
      sectionView.pin === false &&
      sectionView.bracket === sectionView.faint &&
      sectionView.others.every(([, visible]) => visible === false) &&
      sectionView.camera &&
      sectionView.bar,
    `the view shows the section render as its capture drew it: ${JSON.stringify(sectionView)}`,
  );
  check(
    (await page.locator('.golf-follow-replay').textContent()).includes('Showing render'),
    'the view says it shows a render',
  );
  await send('activity_finished', {
    activity: {
      id: 20,
      tool: 'render',
      started: now() - 1,
      finished: now(),
      arguments: sectionRequest,
      presentation: {},
      error: false,
      awaits_capture: false,
      result: { artifact: 'stand', model_fingerprint: 'b'.repeat(64) },
    },
  });

  // A script that is running queries faces of the block: the camera frames the block and the
  // inspect scan plays.
  const analysis = {
    id: 3,
    tool: 'analyse',
    started: now(),
    finished: null,
    arguments: { entry: 'checks.py:fit' },
    presentation: {},
    error: false,
    result: null,
  };
  await send('activity_started', { activity: analysis });
  // The saved block, which queries colour even while a change draws in its place.
  await page.evaluate(() => {
    window.__savedBlock = () =>
      window.__viewer.models.find((model) => model.find('pin'))?.find('block');
  });
  const blockFaces = await page.evaluate(() => window.__savedBlock().faceIds.slice(0, 2));
  check(blockFaces.length === 2, `the block has faces to query: ${blockFaces}`);
  let queryIndex = 0;
  const query = () =>
    send('query', {
      activity: 3,
      target: 'checks.py:fit',
      part: 'stand.block',
      faces: blockFaces,
      call: 'FaceList.highest',
      line: 'checks.py:7',
      index: queryIndex++,
    });
  const unqueried = await view();
  await query();
  await page.waitForFunction(
    () => document.querySelector('.golf-scan-label')?.textContent === 'Agent Inspecting Geometry',
    null,
    { timeout: 10000 },
  );
  await page.waitForFunction(() => !document.querySelector('.golf-scan-line'), null, {
    timeout: 10000,
  });
  check(
    JSON.stringify(unqueried) !== JSON.stringify(await view()),
    'the camera framed the queried part',
  );
  // The query took the place of the section render: the view shows the model as it was.
  const left = await page.evaluate(() => {
    const viewer = window.__viewer;
    const saved = viewer.models.find((model) => model.find('pin'));
    return {
      sections: viewer.sections.length,
      hiddenEdges: viewer.hiddenEdges,
      pin: saved.find('pin').style()?.visible ?? true,
      bracket: saved.find('bracket').style()?.opacity ?? 1,
      bar: !document.querySelector('.golf-follow-replay').hidden,
    };
  });
  check(
    left.sections === 0 &&
      left.hiddenEdges === false &&
      left.pin !== false &&
      left.bracket === 1 &&
      !left.bar,
    `the next query leaves the render: ${JSON.stringify(left)}`,
  );

  // The user presses on the view: the page still follows. A render that starts while the pointer
  // is down waits for it to come up before it moves the camera.
  const followButton = page.locator('.golf-follow-actions button', { hasText: 'Follow agent' });
  check((await followButton.getAttribute('aria-pressed')) === 'true', 'Follow agent shows as on');
  const box = await page.locator('#stage canvas').first().boundingBox();
  await page.mouse.move(box.x + 20, box.y + box.height - 20);
  await page.mouse.down();
  const pressed = await view();
  const front = {
    id: 4,
    tool: 'render',
    started: now(),
    finished: null,
    arguments: { artifact: 'stand', views: ['front'] },
    presentation: {},
    error: false,
    result: null,
  };
  await send('activity_started', { activity: front });
  await page.waitForTimeout(1000);
  check(turned(pressed, await view()) < 1e-6, 'no agent move while the pointer is down');
  await page.mouse.up();
  check(
    (await page.evaluate(() => document.querySelector('#stage').dataset.attention)) === 'following',
    'pressing on the view does not stop following',
  );
  await page.waitForFunction(() => document.querySelector('.golf-scan-line'), null, {
    timeout: 10000,
  });
  check(turned(pressed, await view()) > 0.1, 'the camera moves once the pointer is up');
  await page.waitForFunction(() => !document.querySelector('.golf-scan-line'), null, {
    timeout: 10000,
  });
  await send('activity_finished', {
    activity: {
      ...front,
      finished: now(),
      awaits_capture: false,
      result: { artifact: 'stand', model_fingerprint: 'b'.repeat(64) },
    },
  });

  // The user turns Follow agent off: a render leaves the camera where the user put it.
  await followButton.click();
  await page.waitForFunction(() => document.querySelector('#stage').dataset.attention === 'off');
  check((await followButton.getAttribute('aria-pressed')) === 'false', 'Follow agent shows as off');
  const held = await view();
  const user = {
    id: 2,
    tool: 'render',
    started: now(),
    finished: null,
    arguments: { artifact: 'stand', views: ['iso'] },
    presentation: {},
    error: false,
    result: null,
  };
  await send('activity_started', { activity: user });
  await page.waitForTimeout(1500);
  check(!(await page.locator('.golf-scan-line').count()), 'no scan plays while following is off');
  check(turned(held, await view()) < 1e-6, 'the camera stays where the user put it');
  await send('activity_finished', {
    activity: {
      ...user,
      finished: now(),
      awaits_capture: false,
      result: { artifact: 'stand', model_fingerprint: 'b'.repeat(64) },
    },
  });
  await openHistory();
  await page.waitForSelector('.golf-history-row[data-key="2"] .golf-history-thumb', {
    timeout: 10000,
  });
  check(turned(held, await view()) < 1e-6, 'the render’s picture shows; the camera stays');
  // The picture loads under the page's Content-Security-Policy, which refuses `blob:` pictures: it
  // is not a broken image.
  const blobRefused = await page.evaluate(async () => {
    const canvas = new OffscreenCanvas(1, 1);
    canvas.getContext('2d').fillRect(0, 0, 1, 1);
    const image = new Image();
    image.src = URL.createObjectURL(await canvas.convertToBlob());
    return image.decode().then(
      () => false,
      () => true,
    );
  });
  check(blobRefused, 'the page has golf-live’s Content-Security-Policy');
  const picture = page.locator('.golf-history-row[data-key="2"] .golf-history-thumb');
  await picture.evaluate((image) => image.decode());
  check(
    (await picture.evaluate((image) => image.naturalWidth)) === 160 &&
      (await picture.getAttribute('src')).startsWith('data:image/png'),
    'the render’s picture loads',
  );
  check(
    (await page.evaluate(() => document.querySelector('#stage').dataset.replay)) !== '2',
    'with following off, a render does not show on the view',
  );

  // A query while following is off: the faces of the saved block are coloured for a moment, with no
  // scan and no camera move.
  const colour = (face) =>
    page.evaluate((id) => {
      return JSON.stringify(window.__savedBlock().faces([id]).style()?.color ?? null);
    }, face);
  const plain = await colour(blockFaces[0]);
  const userView = await view();
  await query();
  await page.waitForFunction(
    ({ id, plain }) => {
      const out = JSON.stringify(window.__savedBlock().faces([id]).style()?.color ?? null);
      return out !== plain;
    },
    { id: blockFaces[0], plain },
    { timeout: 10000 },
  );
  check(!(await page.locator('.golf-scan-line').count()), 'no query scan while following is off');
  check(
    JSON.stringify(userView) === JSON.stringify(await view()),
    'a query leaves the user’s camera',
  );
  await page.waitForFunction(
    ({ id, plain }) => {
      const out = JSON.stringify(window.__savedBlock().faces([id]).style()?.color ?? null);
      return out === plain;
    },
    { id: blockFaces[0], plain },
    { timeout: 10000 },
  );
  await send('activity_finished', {
    activity: { ...analysis, finished: now(), result: {} },
  });

  const savedFace = (id) =>
    page.evaluate((id) => {
      const block = window.__savedBlock();
      return {
        shown: block.style()?.visible !== false,
        colour: block.faces([id]).style()?.color ?? null,
        hidden: block.faceIds.filter((face) => block.faces([face]).style()?.visible === false),
      };
    }, id);
  let face;

  // A query the stage keeps highlighted, then a build that streams the block and fails: the
  // highlight stays through the run and after it, the saved block showing it in place of the run's,
  // and the next query puts the face back.
  const inspected = (id, faces) => ({
    id,
    tool: 'inspect',
    started: now(),
    finished: null,
    arguments: { artifact: 'stand' },
    presentation: { artifact: 'stand', parts: ['stand.block'], faces },
    error: false,
    result: null,
  });
  const inspect = async (id, faces) => {
    const activity = inspected(id, faces);
    await send('activity_started', { activity });
    await send('activity_finished', {
      activity: { ...activity, finished: now(), result: {} },
    });
  };
  await inspect(5, [blockFaces[0]]);
  await page.waitForFunction(
    (id) => window.__savedBlock().faces([id]).style()?.color === '#2f74e0',
    blockFaces[0],
    { timeout: 10000 },
  );
  const failing = { ...build, id: 6, started: now() };
  await send('activity_started', { activity: failing });
  await send('part_shown', {
    activity: 6,
    target: 'stand',
    part: 'stand.block',
    index: 0,
    blob: sha.oldBlock,
    bytes: bytes.oldBlock.length,
  });
  // The saved block and the streamed one. golf live could not compute the change: the streamed
  // block shows with an outline.
  await page.waitForFunction(() => window.__viewer.models.length === 2, null, { timeout: 10000 });
  await change('stand.block', 'failed', { activity: 6, of: sha.oldBlock, reason: 'timeout: 15 s' });
  await page.waitForFunction(
    () => {
      const streamed = window.__viewer.models.find((model) => !model.find('pin'));
      return streamed?.find('block')?.style()?.outline === '#e0a100';
    },
    null,
    { timeout: 10000 },
  );
  const savedNow = await page.evaluate(() => window.__savedBlock().model.name);
  const during = await page.evaluate(() => window.__drawn());
  // The query's colour is on the saved block, so it shows in place of the run's block while the
  // colour lasts.
  check(
    during[savedNow].block.visible !== false &&
      (await page.evaluate(
        () => window.__viewer.models.find((model) => !model.find('pin'))?.hidden === true,
      )),
    `the highlighted saved block shows in place of the run's: ${JSON.stringify(during[savedNow].block)}`,
  );
  face = await savedFace(blockFaces[0]);
  check(face.colour === '#2f74e0', `the highlight stays on the saved block: ${face.colour}`);
  await send('activity_finished', {
    activity: {
      ...failing,
      finished: now(),
      error: true,
      result: { error: { message: 'stand.py:4: the block is too thin\nTraceback' } },
    },
  });
  await page.waitForFunction(() => window.__viewer.models.length === 1, null, { timeout: 10000 });
  // The run's changes went with the failed run that followed it: the saved block shows, with the
  // presentation's colour.
  face = await savedFace(presentedAfter);
  check(
    face.shown && face.colour === '#654321' && face.hidden.length === 0,
    `the saved block shows, with the presentation's colour: ${JSON.stringify(face)}`,
  );
  // The failed build's card: a cross, its error's first line, and Details, which opens its row in
  // the history.
  await page.waitForFunction(
    () => document.querySelector('.golf-run-card')?.dataset.state === 'failed',
  );
  const failedCards = await cards();
  check(
    failedCards.icon === 'failed' &&
      failedCards.error === 'stand.py:4: the block is too thin' &&
      failedCards.actions.some(([action]) => action === 'details'),
    `the failed build's card gives its error: ${JSON.stringify(failedCards)}`,
  );
  if (await page.locator('#history[data-open]').count())
    await page.locator('.golf-history-close').click();
  await page.locator('.golf-run-card [data-action="details"]').click();
  await page.waitForFunction(
    () =>
      document.querySelector('#history[data-open]') &&
      document.querySelector('.golf-history-row[data-key="6"]')?.dataset.revealed === '' &&
      document.querySelector('.golf-history-row[data-key="6"] .golf-history-details')?.open,
  );
  face = await savedFace(blockFaces[0]);
  check(
    face.shown && face.colour === '#2f74e0' && face.hidden.length === 0,
    `after the failed run the saved block shows, still highlighted: ${JSON.stringify(face)}`,
  );
  check(
    (await savedFace(presentedAfter)).colour === '#654321',
    'the presentation’s colour stays through the failed run',
  );
  await inspect(7, [blockFaces[1]]);
  await page.waitForFunction(
    (id) => window.__savedBlock().faces([id]).style()?.color === '#2f74e0',
    blockFaces[1],
    { timeout: 10000 },
  );
  face = await savedFace(blockFaces[0]);
  check(!face.colour, `the next query puts the first face back: ${face.colour}`);

  // An analysis script that records two queries: once it finishes, its card has a button for each,
  // which colours its faces again.
  const faces = await page.evaluate(() => window.__savedBlock().faceIds);
  const sizeCheck = {
    id: 8,
    tool: 'analyse',
    started: now(),
    finished: null,
    arguments: { entry: 'size', script: 'src/checks/size_check.py' },
    about: 'Checks the block is thick enough.',
    presentation: {},
    error: false,
    result: null,
  };
  await send('activity_started', { activity: sizeCheck });
  for (const [index, call] of [
    [2, 'faces'],
    [3, 'edges'],
  ])
    await send('query', {
      activity: 8,
      target: 'stand',
      part: 'stand.block',
      faces: [faces[index]],
      call,
      line: `size_check.py:${index}`,
    });
  await send('activity_finished', {
    activity: { ...sizeCheck, finished: now(), result: { passed: true } },
  });
  await page.waitForFunction(
    () => document.querySelectorAll('.golf-run-card [data-action="query"]').length === 2,
    null,
    { timeout: 10000 },
  );
  const analysed = await cards();
  check(
    analysed.name === 'analyse size_check' &&
      analysed.icon === 'done' &&
      JSON.stringify(analysed.actions.map(([, text]) => text)) ===
        JSON.stringify(['faces · block', 'edges · block']),
    `the analysis card offers its queries again: ${JSON.stringify(analysed)}`,
  );
  // The brief colours of the queries as they played are gone; the button colours its face.
  await page.waitForFunction(
    (ids) => ids.every((id) => window.__savedBlock().faces([id]).style()?.color !== '#2f74e0'),
    [faces[2], faces[3]],
    { timeout: 10000 },
  );
  await shot('finished-analysis');
  await page.locator('.golf-run-card [data-action="query"]', { hasText: 'edges' }).click();
  await page.waitForFunction(
    (id) => window.__savedBlock().faces([id]).style()?.color === '#2f74e0',
    faces[3],
    { timeout: 10000 },
  );

  // Commands that are not scripts, one after another, make one entry named after them: the status
  // card names it, and the run card lists each command as a button that shows it again.
  const command = (activityId, tool, parts, result) => ({
    id: activityId,
    tool,
    started: now(),
    finished: now(),
    arguments: tool === 'contacts' ? { parts } : { part: parts[0] },
    presentation: { artifact: 'stand', parts },
    error: false,
    result,
  });
  for (const activity of [
    command(9, 'contacts', ['stand.block', 'stand.pin'], { contacts: [{}] }),
    command(10, 'features', ['stand.pin'], { features: [{}, {}] }),
  ]) {
    await send('activity_started', { activity: { ...activity, finished: null, result: null } });
    await send('activity_finished', { activity });
  }
  await page.waitForFunction(
    () => document.querySelector('.golf-run-card')?.dataset.key === 'commands:9',
    null,
    { timeout: 10000 },
  );
  // Each command's finish reaches the card on its own: wait for both, not only for two steps.
  await page.waitForFunction(() => {
    const steps = [...document.querySelectorAll('.golf-run-card-step')];
    return steps.length === 2 && steps.every((step) => step.dataset.state !== 'building');
  });
  const grouped = await cards();
  check(
    grouped.name === 'contacts, features stand' &&
      grouped.kind === 'commands' &&
      JSON.stringify(grouped.steps) ===
        JSON.stringify([
          ['Contacts of stand.block, stand.pin · 1 contact', 'built', 'BUTTON'],
          ['Features of stand.pin · 2 features', 'built', 'BUTTON'],
        ]),
    `consecutive commands are one entry: ${JSON.stringify(grouped)}`,
  );
  await page.locator('.golf-run-card-step[data-key="10"]').click();
  await page.waitForFunction(
    () => {
      const pin = window.__viewer.models.find((model) => model.find('pin'))?.find('pin');
      return pin?.faceIds.every((id) => pin.faces([id]).style()?.color === '#2f74e0');
    },
    null,
    { timeout: 10000 },
  );
  // The history opens under the run card, right of the tree, newest first.
  await openHistory();
  const beside = await page.evaluate(() => {
    const box = (selector) => document.querySelector(selector).getBoundingClientRect();
    return {
      history: box('#history'),
      tree: box('.golf-assembly-tree'),
      card: box('.golf-run-card'),
      first: document.querySelector('.golf-history-row')?.dataset.key,
    };
  });
  check(
    Math.abs(beside.history.left - beside.card.left) < 1 &&
      beside.history.top >= beside.card.bottom &&
      beside.history.left >= beside.tree.right &&
      beside.first === '10',
    `the history is under the run card, right of the tree, the newest first: ${JSON.stringify(beside)}`,
  );
  await shot('history-open');

  // The history: one row a command, oldest first, the failed build marked. It draws at the next
  // animation frame, which a capture of the GPU can hold back.
  await page
    .waitForFunction(
      () =>
        document
          .querySelector('.golf-history-row[data-key="6"] .golf-history-line')
          ?.textContent.startsWith('Build stand failed') &&
        document.querySelector('.golf-history-row[data-key="7"]'),
      null,
      { timeout: 10000 },
    )
    .catch(() => {});
  const rows = await page.evaluate(() =>
    [...document.querySelectorAll('.golf-history-row')].map((row) => [
      row.dataset.key,
      row.querySelector('.golf-history-line').textContent,
    ]),
  );
  check(
    rows.at(-1)[0] === '0' && /\d+ parts?/.test(rows.at(-1)[1]),
    `the history lists the newest first and the build counts its parts: ${rows}`,
  );
  check(
    rows.some(([key, line]) => key === '6' && line.startsWith('Build stand failed')),
    `the failed build has its row: ${JSON.stringify(rows)}`,
  );
  // A query row puts back its faces' highlight.
  await page.locator('.golf-history-row[data-key="5"] .golf-history-main').click();
  await page.waitForFunction(
    (id) => window.__savedBlock().faces([id]).style()?.color === '#2f74e0',
    blockFaces[0],
    { timeout: 10000 },
  );
  // A render row shows the render as it drew it, whatever the Follow agent toggle says, once its
  // camera move has ended; Back to model puts back the view the user had.
  await page.evaluate(async () => {
    window.__cinema = await import('/dist/cinema.js');
  });
  const beforeRender = await view();
  await page.locator('.golf-history-row[data-key="2"] .golf-history-main').click();
  await page.waitForFunction(
    () => {
      const viewer = window.__viewer;
      if (document.querySelector('#stage').dataset.replay !== '2') return false;
      const saved = viewer.models.find((model) => model.find('pin'));
      const camera = window.__cinema.renderCamera(viewer, saved, { views: ['iso'] }, 'iso');
      const view = viewer.getView();
      const list = (v) => (Array.isArray(v) ? v : (v?.toArray?.() ?? [v.x, v.y, v.z]));
      return list(camera.direction).every(
        (value, k) => Math.abs(value - list(view.direction)[k]) < 1e-6,
      );
    },
    null,
    { timeout: 10000 },
  );
  check(await page.locator('.golf-follow-replay').isVisible(), 'the view says it shows the render');
  await page.locator('.golf-follow-replay button', { hasText: 'Back to model' }).click();
  await page.waitForFunction(
    (before) => {
      if (document.querySelector('#stage').dataset.replay !== undefined) return false;
      const view = window.__viewer.getView();
      return view.direction.every((value, k) => Math.abs(value - before.direction[k]) < 1e-6);
    },
    beforeRender,
    { timeout: 10000 },
  );

  // The assembly tree lists the saved model's parts. The user hides the pin there; a render the
  // page follows does not show it again.
  await nameRow('pin').waitFor({ timeout: 10000 });
  check(
    (await page
      .locator('.golf-assembly-row[aria-level="1"]', {
        has: page.locator('.golf-assembly-name', { hasText: /^stand$/ }),
      })
      .count()) === 1,
    'the tree has a row for the saved model',
  );
  // The page reads the project every second; the tree keeps its rows, so a click or the keyboard
  // focus on one stays.
  const pinEye = nameRow('pin').locator('.golf-assembly-eye[aria-label="Hide pin"]');
  await pinEye.focus();
  const eye = await pinEye.elementHandle();
  await page.waitForTimeout(2500);
  check(
    await eye.evaluate((element) => element.isConnected && document.activeElement === element),
    'the tree keeps its rows and the focus while the page reads the project',
  );
  await nameRow('pin').locator('.golf-assembly-eye[aria-label="Hide pin"]').click();
  check(
    await page.evaluate(() => window.__viewer.models.find((m) => m.find('pin')).find('pin').hidden),
    'the tree hides the pin',
  );
  await followButton.click();
  await page.waitForFunction(
    () => document.querySelector('#stage').dataset.attention === 'following',
  );
  await send('activity_started', {
    activity: {
      id: 25,
      tool: 'render',
      started: now(),
      finished: null,
      arguments: { artifact: 'stand', views: ['right'] },
      presentation: {},
      error: false,
      result: null,
    },
  });
  await page.waitForFunction(() => document.querySelector('#stage').dataset.replay === '25', null, {
    timeout: 10000,
  });
  check(
    await page.evaluate(() => window.__viewer.models.find((m) => m.find('pin')).find('pin').hidden),
    'following the agent does not show the part the user hid',
  );
  // On a phone the render's bar sits above the Follow agent button, not over it.
  const size = page.viewportSize();
  await page.setViewportSize({ width: 420, height: 800 });
  const boxes = () =>
    page.evaluate(() =>
      ['.golf-follow-replay', '.golf-follow-actions'].map((selector) => {
        const { left, right, top, bottom } = document
          .querySelector(selector)
          .getBoundingClientRect();
        return { left, right, top, bottom };
      }),
    );
  await page
    .waitForFunction(
      () => {
        const [bar, actions] = ['.golf-follow-replay', '.golf-follow-actions'].map((selector) =>
          document.querySelector(selector).getBoundingClientRect(),
        );
        return (
          bar.width > 0 &&
          (bar.bottom <= actions.top ||
            bar.top >= actions.bottom ||
            bar.right <= actions.left ||
            bar.left >= actions.right)
        );
      },
      null,
      { timeout: 5000 },
    )
    .catch(async () => {
      throw new Error(`the render's bar covers the buttons: ${JSON.stringify(await boxes())}`);
    });
  await page.setViewportSize(size);
  // Escape closes the history first, then leaves the render.
  await openHistory();
  await page.keyboard.press('Escape');
  await page.waitForFunction(() => !document.querySelector('#history[data-open]'));
  check(
    (await page.evaluate(() => document.querySelector('#stage').dataset.replay)) === '25',
    'closing the history leaves the render shown',
  );
  await page.keyboard.press('Escape');
  await page.waitForFunction(
    () => document.querySelector('#stage').dataset.replay === undefined,
    null,
    {
      timeout: 10000,
    },
  );

  // The user hides the block; a build sends a new block and golf live finds it changed: neither is
  // drawn, and a click where the block is does not select the hidden saved block.
  await page.waitForFunction(
    () =>
      new Promise((resolve) => {
        const before = JSON.stringify(window.__viewer.getView());
        requestAnimationFrame(() =>
          requestAnimationFrame(() =>
            resolve(JSON.stringify(window.__viewer.getView()) === before),
          ),
        );
      }),
    null,
    { timeout: 10000 },
  );
  const blockTop = await page.evaluate(() => {
    const { min, max } = window.__savedBlock().bounds();
    const p = window.__viewer.screenPosition([min[0] + 4, (min[1] + max[1]) / 2, max[2]]);
    const rect = document.querySelector('#stage canvas').getBoundingClientRect();
    return { x: rect.left + p.x, y: rect.top + p.y };
  });
  await nameRow('block').locator('.golf-assembly-eye[aria-label="Hide block"]').click();
  const modelCount = await page.evaluate(() => window.__viewer.models.length);
  // It started before the runs below, which the history and the page's target trees order by start.
  const hiddenRun = { ...build, id: 50, started: now() - 5 };
  await send('activity_started', { activity: hiddenRun });
  await send('part_shown', {
    activity: 50,
    target: 'stand',
    part: 'stand.block',
    index: 0,
    blob: sha.oldBlock,
    bytes: bytes.oldBlock.length,
  });
  await page.waitForFunction((count) => window.__viewer.models.length === count + 1, modelCount, {
    timeout: 10000,
  });
  await send('part_change', {
    activity: 50,
    target: 'stand',
    part: 'stand.block',
    change: 'changed',
    of: sha.oldBlock,
    blob: sha.blockChange,
    bytes: bytes.blockChange.length,
    method: 'exact',
    hidden: blockHidden,
  });
  await page.waitForFunction((count) => window.__viewer.models.length === count + 2, modelCount, {
    timeout: 10000,
  });
  const hiddenDrawn = await page.evaluate(() => {
    const block = window.__savedBlock();
    return {
      saved: block.hidden,
      pickable: block.style()?.pickable ?? true,
      followers: window.__viewer.models
        .filter((model) => model.name !== block.model.name)
        .map((model) => model.hidden),
    };
  });
  check(
    hiddenDrawn.saved &&
      hiddenDrawn.pickable !== 'hidden' &&
      hiddenDrawn.followers.length === 2 &&
      hiddenDrawn.followers.every(Boolean),
    `follow draws nothing of a part the user hid: ${JSON.stringify(hiddenDrawn)}`,
  );
  await page.mouse.click(blockTop.x, blockTop.y);
  const pickedHidden = await page.evaluate(() =>
    window.__viewer.selection.map((item) => (item.instance ?? item).name),
  );
  check(
    !pickedHidden.includes('block'),
    `a click does not select the hidden block: ${JSON.stringify(pickedHidden)}`,
  );
  await page.evaluate(() => window.__viewer.select([]));
  await send('activity_finished', { activity: { ...hiddenRun, finished: now(), error: true } });
  await page.waitForFunction((count) => window.__viewer.models.length === count, modelCount, {
    timeout: 10000,
  });
  // A hidden row is aria-disabled, as Cinema JS's tree marks it, so the click skips that check. The
  // tree draws its rows again as models come and go: wait for the row it draws last.
  await showBlock().waitFor({ state: 'visible', timeout: 10000 });
  await showBlock().click({ force: true });

  // Work on another target tree. With Follow agent off, the page keeps the models shown and the
  // history says so; turning it on shows only the new tree.
  await followButton.click();
  await page.waitForFunction(() => document.querySelector('#stage').dataset.attention === 'off');
  models = {
    stand: models.stand,
    // Many parts with many edges, for the out-of-date look below.
    shelf: { fingerprint: 'c'.repeat(64), geometry: '/saved/rack.golf-transfer' },
  };
  const finishedRun = (id, entry, targets) => ({
    activity: {
      id,
      tool: 'build',
      started: now() - 1,
      finished: now(),
      arguments: { entry },
      presentation: {},
      error: false,
      result: { artifact: entry },
      targets: targets.map((target) => ({ target, state: 'built' })),
    },
  });
  await send('activity_finished', finishedRun(30, 'stand', ['stand', 'frame']));
  await send('activity_finished', finishedRun(31, 'shelf', ['shelf']));
  await page.waitForFunction(() => document.querySelector('#stage').dataset.models === '2', null, {
    timeout: 10000,
  });
  await page.waitForFunction(
    () =>
      document.querySelector('.golf-history-row[data-key="31"] .golf-history-mark')?.textContent ===
      'Still shown: stand',
    null,
    { timeout: 10000 },
  );
  await followButton.click();
  await page.waitForFunction(
    () =>
      document.querySelector('#stage').dataset.models === '1' &&
      !window.__viewer.models.some((model) => model.find('pin')) &&
      [...document.querySelectorAll('.golf-assembly-row[aria-level="1"] .golf-assembly-name')]
        .map((name) => name.textContent)
        .join() === 'shelf' &&
      !document.querySelector('.golf-history-mark'),
    null,
    { timeout: 10000 },
  );

  // While following, the user shows the stand from its history row; the agent's next work on the
  // shelf shows the shelf's tree again.
  await openHistory();
  await page.locator('.golf-history-row[data-key="30"] .golf-history-main').click();
  await page.waitForFunction(
    () =>
      [...document.querySelectorAll('.golf-assembly-row[aria-level="1"] .golf-assembly-name')]
        .map((name) => name.textContent)
        .join() === 'stand',
    null,
    { timeout: 10000 },
  );
  const shelfRender = {
    id: 32,
    tool: 'render',
    started: now(),
    finished: null,
    arguments: { artifact: 'shelf', views: ['iso'] },
    presentation: {},
    error: false,
    result: null,
  };
  await send('activity_started', { activity: shelfRender });
  await page.waitForFunction(
    () =>
      [...document.querySelectorAll('.golf-assembly-row[aria-level="1"] .golf-assembly-name')]
        .map((name) => name.textContent)
        .join() === 'shelf',
    null,
    { timeout: 10000 },
  );
  await send('activity_finished', {
    activity: {
      ...shelfRender,
      finished: now(),
      awaits_capture: false,
      result: { artifact: 'shelf', model_fingerprint: 'c'.repeat(64) },
    },
  });

  // With GOLF_LOOK_SCREENSHOTS set, a model of many parts and edges out of date, for a person to
  // judge the look.
  if (screenshots) {
    // Leave the shelf's render, so the page shows the model again.
    const back = page.locator('.golf-follow-replay button', { hasText: 'Back to model' });
    if (await back.isVisible()) await back.click();
    // Close the history and look at the whole shelf from its home view.
    if (await page.locator('#history').isVisible())
      await page.locator('#history .golf-history-close').click();
    await page.evaluate(() => window.__viewer.home());
    await page.evaluate(() => new Promise((resolve) => setTimeout(resolve, 1200)));
    await send('model_state', {
      model: 'shelf',
      state: 'out_of_date',
      fingerprint: 'c'.repeat(64),
      reason: 'src/shelf.py changed',
    });
    await page.waitForFunction(
      () =>
        window.__viewer.models.find((model) => model.find('shelf0'))?.style().depthMode ===
        'underlay',
      null,
      { timeout: 10000 },
    );
    await look('ghost-complex');
  }

  // A build that changed no part: golf live finds each part as it was, and the run card says so
  // with no Changes toggle.
  const sameBuild = { ...build, id: 55, started: now() };
  await send('activity_started', { activity: sameBuild });
  await send('activity_finished', {
    activity: {
      ...sameBuild,
      finished: now(),
      result: { artifact: 'stand', fingerprint: models.stand.fingerprint },
      targets: [],
    },
  });
  for (const part of ['stand.block', 'stand.pin', 'stand.bracket'])
    await send('part_change', { activity: 55, target: 'stand', part, change: 'same' });
  await page
    .waitForFunction(
      () =>
        document
          .querySelector('.golf-run-card .golf-run-card-line')
          ?.textContent.endsWith(' · No geometry changed'),
      null,
      { timeout: 10000 },
    )
    .catch(async (error) => {
      throw new Error(`the run card says no geometry changed: ${JSON.stringify(await cards())}`, {
        cause: error,
      });
    });
  const unchanged = await cards();
  check(
    !unchanged.actions.some(([action]) => action === 'changes') &&
      (await page.evaluate(() => !document.querySelector('.golf-revisions'))),
    `a build that changed nothing has no Changes toggle or slider: ${JSON.stringify(unchanged)}`,
  );
  await shot('no-geometry-changed');

  // On a phone the view fills the screen. Over it only the run strip at the top; the run card, the
  // history and the assembly tree are in a sheet at the bottom, and Follow agent in a row above
  // its handle. Every control a finger works is at least 44 px.
  await page.setViewportSize({ width: 390, height: 844 });
  await page.waitForFunction(() => document.querySelector('#stage').dataset.phone !== undefined);
  const phoneBuild = { ...build, id: 60, started: now() };
  await send('activity_started', { activity: phoneBuild });
  await send('activity_targets', {
    activity: 60,
    targets: [
      { target: 'plate', state: 'built', started: now() - 2, finished: now() },
      { target: 'leg', state: 'building', started: now() },
      { target: 'top', state: 'queued' },
      { target: 'stand', state: 'queued' },
    ],
  });
  await page.waitForFunction(
    () => document.querySelector('.golf-run-strip-line')?.textContent === 'Building leg · 2 of 3',
    null,
    { timeout: 10000 },
  );
  const phone = await page.evaluate(() => {
    const box = (element) => element?.getBoundingClientRect();
    const canvas = box(document.querySelector('#stage canvas'));
    const centre = document.elementFromPoint(
      canvas.left + canvas.width / 2,
      canvas.top + canvas.height / 2,
    );
    const follow = box(document.querySelector('.golf-follow-actions button'));
    const theme = box(document.querySelector('#corner #theme'));
    const overlap = (a, b) =>
      a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom;
    return {
      strip: box(document.querySelector('.golf-run-strip')),
      name: document.querySelector('.golf-run-strip-name').textContent,
      centre: centre?.tagName,
      handle: box(document.querySelector('.golf-sheet-handle')),
      follow,
      theme,
      apart: !overlap(follow, theme),
      tree: getComputedStyle(document.querySelector('.golf-assembly-tree')).display,
      card: Boolean(document.querySelector('.golf-sheet .golf-run-card')),
      history: Boolean(document.querySelector('.golf-sheet #history')),
    };
  });
  check(
    phone.strip.top < 20 &&
      phone.strip.height >= 44 &&
      phone.name === 'build stand' &&
      phone.centre === 'CANVAS' &&
      phone.handle.height >= 44 &&
      phone.follow.height >= 44 &&
      phone.theme.height >= 44 &&
      phone.apart &&
      phone.follow.bottom <= phone.handle.top &&
      phone.tree === 'none' &&
      phone.card &&
      phone.history,
    `a phone shows the view with the strip, and the cards in the closed sheet: ${JSON.stringify(phone)}`,
  );
  await shot('phone-running');
  // A tap on the strip opens the sheet on its Run tab, about half the view.
  await page.locator('.golf-run-strip').click();
  const sheetState = () =>
    page.evaluate(() => {
      const box = (element) => element?.getBoundingClientRect();
      const sheet = document.querySelector('.golf-sheet');
      return {
        state: sheet.dataset.state,
        sheet: box(sheet),
        tabs: [...sheet.querySelectorAll('.golf-sheet-tabs button')].map((button) => [
          button.textContent,
          button.getAttribute('aria-selected'),
          Math.round(box(button).height),
        ]),
        card: box(sheet.querySelector('.golf-run-card')),
        history: box(sheet.querySelector('#history')),
        tree: box(document.querySelector('.golf-assembly-tree')),
        treeShown: getComputedStyle(document.querySelector('.golf-assembly-tree')).display,
        stage: box(document.querySelector('#stage')),
      };
    });
  await page.waitForFunction(() => {
    const sheet = document.querySelector('.golf-sheet');
    // Once its height has moved to half the stage's.
    const half = document.querySelector('#stage').getBoundingClientRect().height / 2;
    return (
      sheet.dataset.state === 'open' && Math.abs(sheet.getBoundingClientRect().height - half) < 2
    );
  });
  const opened = await sheetState();
  check(
    opened.tabs.map(([name]) => name).join() === 'Run,History,Tree' &&
      opened.tabs.every(([, , height]) => height >= 44) &&
      opened.tabs[0][1] === 'true' &&
      opened.card.height > 0 &&
      Math.abs(opened.sheet.height - opened.stage.height / 2) < 30,
    `the sheet opens on its Run tab: ${JSON.stringify(opened)}`,
  );
  await shot('phone-sheet-run');
  await page.locator('.golf-sheet-tabs button', { hasText: 'History' }).click();
  const historyTab = await sheetState();
  check(
    historyTab.history.height > 100 && historyTab.history.top >= historyTab.sheet.top,
    `the History tab shows the history in the sheet: ${JSON.stringify(historyTab)}`,
  );
  await shot('phone-sheet-history');
  await page.locator('.golf-sheet-tabs button', { hasText: 'Tree' }).click();
  await page.waitForFunction(
    () => getComputedStyle(document.querySelector('.golf-assembly-tree')).display !== 'none',
  );
  const treeTab = await sheetState();
  check(
    treeTab.tree.top >= treeTab.sheet.top &&
      treeTab.tree.bottom <= treeTab.sheet.bottom + 1 &&
      treeTab.tree.height > 100,
    `the Tree tab shows the assembly tree inside the sheet: ${JSON.stringify(treeTab)}`,
  );
  await shot('phone-sheet-tree');
  // A tap on the handle closes it.
  await page.locator('.golf-sheet-handle').click();
  await page.waitForFunction(
    () => document.querySelector('.golf-sheet').dataset.state === 'closed',
  );
  await send('activity_finished', {
    activity: {
      ...phoneBuild,
      finished: now(),
      result: { artifact: 'stand' },
      targets: ['plate', 'leg', 'top', 'stand'].map((target) => ({
        target,
        state: 'built',
        started: now() - 1,
        finished: now(),
      })),
    },
  });
  // Finished, the strip gives the run's summary line.
  await page.waitForFunction(
    () =>
      document.querySelector('.golf-run-strip')?.dataset.state === 'done' &&
      document.querySelector('.golf-run-strip-line')?.textContent === '3 targets: 3 built',
    null,
    { timeout: 10000 },
  );
  await shot('phone-done');

  await page.setViewportSize(desktop);
  await page.waitForFunction(() => document.querySelector('#stage').dataset.phone === undefined);
  // A build of the stand that places parts as its input targets gave them. Each record plays as it
  // comes, also while a query's scan plays: a part does not wait behind a scan. A part of an input
  // whose saved model the stand's was built from (`input`) shows as the saved part: nothing loads
  // and nothing pulses. A part of an input that changed, and one the script made, pulse until golf
  // live finds what they changed: `same` stops the pulse and the saved part shows.
  const inputBuild = { ...build, id: 80, started: now() };
  await send('activity_started', { activity: inputBuild });
  await send('activity_targets', {
    activity: 80,
    targets: [
      { target: 'pin', state: 'reused', started: now(), finished: now() },
      { target: 'block', state: 'built', started: now() - 1, finished: now() },
      { target: 'stand', state: 'building', started: now() },
    ],
  });
  await page.waitForFunction(
    () => window.__viewer.models.some((model) => model.find('pin') && model.find('block')),
    null,
    { timeout: 10000 },
  );
  const savedCount = await page.evaluate(() => window.__viewer.models.length);
  // A query finished: the page frames its part and scans it.
  const scannedInspect = {
    id: 81,
    tool: 'inspect',
    started: now(),
    finished: null,
    arguments: { artifact: 'stand' },
    presentation: { artifact: 'stand', parts: ['stand.block'], faces: [] },
    error: false,
    result: null,
  };
  await send('activity_started', { activity: scannedInspect });
  await send('activity_finished', { activity: { ...scannedInspect, finished: now(), result: {} } });
  await page.waitForFunction(() => document.querySelector('.golf-scan-line'), null, {
    timeout: 10000,
  });
  /**
   * Sends a record and gives how long, in ms, the page took to load a model for it, and whether a
   * scan was playing then; -1 when it loaded none in `most` ms.
   */
  const timed = (type, data, most = 3000) =>
    page.evaluate(
      async ({ record, most }) => {
        const start = performance.now();
        const count = window.__viewer.models.length;
        window.__followEvents.at(-1).send('progress', record);
        while (window.__viewer.models.length <= count) {
          if (performance.now() - start > most) return { ms: -1 };
          await new Promise((resolve) => setTimeout(resolve, 10));
        }
        return {
          ms: performance.now() - start,
          scanning: Boolean(document.querySelector('.golf-scan-line')),
        };
      },
      { record: { schema: 1, id: ++id, type, data }, most },
    );
  const reused = await timed(
    'part_shown',
    {
      activity: 80,
      target: 'stand',
      part: 'stand.pin',
      input: 'pin',
      index: 0,
      blob: sha.bolt,
      bytes: bytes.bolt.length,
    },
    600,
  );
  const rebuiltPart = await timed('part_shown', {
    activity: 80,
    target: 'stand',
    part: 'stand.block',
    index: 1,
    blob: sha.block,
    bytes: bytes.block.length,
  });
  const ownPart = await timed('part_shown', {
    activity: 80,
    target: 'stand',
    part: 'stand.extra',
    index: 2,
    blob: sha.bracket,
    bytes: bytes.bracket.length,
  });
  check(
    reused.ms === -1 &&
      rebuiltPart.ms >= 0 &&
      rebuiltPart.ms < 1000 &&
      ownPart.ms >= 0 &&
      ownPart.ms < 1000 &&
      (rebuiltPart.scanning || ownPart.scanning),
    `each part shows as its record comes, while the scan plays, but a reused input's part loads nothing: ${JSON.stringify({ reused, rebuiltPart, ownPart })}`,
  );
  // The streamed parts pulse over everything; the saved pin, of the reused input, does not.
  const looks = () =>
    page.evaluate(
      () =>
        new Promise((resolve) => {
          const streamed = window.__viewer.models.slice(-2);
          const pin = window.__viewer.models
            .find((model) => model.find('pin') && model.find('block'))
            .find('pin');
          const seen = streamed.map(() => new Set());
          const pinSeen = new Set();
          const timer = setInterval(() => {
            for (const [k, model] of streamed.entries()) seen[k].add(model.style().opacity);
            pinSeen.add(pin.style()?.opacity ?? 1);
          }, 50);
          setTimeout(() => {
            clearInterval(timer);
            resolve({
              streamed: streamed.map((model, k) => ({
                depthMode: model.style().depthMode,
                low: Math.min(...seen[k]),
                high: Math.max(...seen[k]),
              })),
              pin: [...pinSeen],
            });
          }, 1600);
        }),
    );
  const buildLooks = await looks();
  check(
    buildLooks.streamed.every(
      (look) => look.depthMode === 'overlay' && look.low < 0.5 && look.high > 0.9,
    ) && buildLooks.pin.length === 1,
    `the parts being built pulse, the reused input's part does not: ${JSON.stringify(buildLooks)}`,
  );
  check(
    (await page.evaluate(() => window.__viewer.models.length)) === savedCount + 2,
    'only the two parts being built loaded',
  );
  // golf live finds the block as it was: its pulse stops at once and the saved block shows.
  const sameAt = Date.now();
  await send('part_change', {
    activity: 80,
    target: 'stand',
    part: 'stand.block',
    change: 'same',
    of: sha.block,
  });
  await page.waitForFunction((count) => window.__viewer.models.length === count + 1, savedCount, {
    timeout: 3000,
  });
  check(Date.now() - sameAt < 1500, `the pulse of a part found the same stops at once`);
  const afterSame = await looks();
  check(
    afterSame.streamed[1].depthMode === 'overlay' && afterSame.streamed[1].high > 0.9,
    `the part the script made still pulses: ${JSON.stringify(afterSame)}`,
  );
  await send('activity_finished', {
    activity: {
      ...inputBuild,
      finished: now(),
      result: { artifact: 'stand', fingerprint: models.stand.fingerprint },
      targets: [],
    },
  });
  await page.waitForFunction((count) => window.__viewer.models.length === count, savedCount, {
    timeout: 15000,
  });

  await page.evaluate(() => {
    window.__result = { ok: true };
  });
}
