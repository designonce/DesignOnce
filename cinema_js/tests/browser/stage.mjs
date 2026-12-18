// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import { createHash } from 'node:crypto';
import { mkdirSync } from 'node:fs';
import { mkdir } from 'node:fs/promises';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

// Exercise the shipped stage entry with the real feed and viewer, against a local feed.
export async function init(page) {
  await page.addInitScript(() => {
    window.__stageState = {
      generation: 'first',
      activities: [],
      progress_id: 0,
    };
    window.__stageRequests = [];
    window.__stageEvents = [];
    window.EventSource = class {
      constructor() {
        this.handlers = {};
        window.__stageEvents.push(this);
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
  // The stage's modules import `./cinema.js` beside them; the driver serves Cinema JS at /dist/.
  await page.route(
    (url) => url.pathname === '/cinema.js',
    (route) =>
      route.fulfill({ contentType: 'text/javascript', body: "export * from '/dist/cinema.js';\n" }),
  );
  await page.route('**/components/viewer.js', async (route) => {
    const source = await (
      await page.request.get(`http://127.0.0.1:${new URL(route.request().url()).port}/viewer.js`)
    ).text();
    await route.fulfill({
      contentType: 'text/javascript',
      // The scenario reads the stage's viewer.
      body: source
        .replace("'../cinema.js'", "'/dist/cinema.js'")
        .replace('follow?.attach(viewer);', 'follow?.attach(viewer); window.__viewer = viewer;'),
    });
  });
  for (const module of ['**/render-capture.js', '**/follow.js'])
    await page.route(module, async (route) => {
      const response = await route.fetch();
      await route.fulfill({
        response,
        body: (await response.text()).replace("'./cinema.js'", "'/dist/cinema.js'"),
      });
    });
  await page.route('**/render-models/**', async (route) =>
    route.fulfill({
      body: await (
        await page.request.get(new URL('/assembly.golf-transfer', route.request().url()).href)
      ).body(),
    }),
  );
  await page.route('**/components/revisions.js', async (route) =>
    route.fulfill({
      response: await page.request.get(
        `http://127.0.0.1:${new URL(route.request().url()).port}/revisions.js`,
      ),
    }),
  );
  await page.route('**/components/assembly-comparison.js', async (route) =>
    route.fulfill({
      response: await page.request.get(
        `http://127.0.0.1:${new URL(route.request().url()).port}/assembly-comparison.js`,
      ),
    }),
  );
  await page.route('**/components/selection.js', async (route) =>
    route.fulfill({
      contentType: 'text/javascript',
      body: await (
        await page.request.get(
          `http://127.0.0.1:${new URL(route.request().url()).port}/selection.js`,
        )
      ).text(),
    }),
  );
  await page.route('**/state', async (route) =>
    route.fulfill({ json: await page.evaluate(() => window.__stageState) }),
  );
  await page.route('**/event', async (route) => {
    const body = route.request().postDataJSON();
    try {
      await page.evaluate((value) => window.__stageRequests.push(value), body);
    } catch (error) {
      // The local page may navigate to the artifact test while a ready event is in flight.
      if (!error.message.includes('Execution context was destroyed')) throw error;
    }
    await route.fulfill({ json: {} });
  });
  await page.route('**/golf/project.json', (route) =>
    route.fulfill({ json: { models: {}, reports: {} } }),
  );
}

export async function run(page) {
  const check = (condition, message) => {
    if (!condition) throw new Error(message);
  };
  check((await page.locator('#stage').count()) === 1, 'stage exists');
  check(await page.locator('#axis').isVisible(), 'empty stage has an axis marker');
  await page.waitForFunction(() =>
    window.__stageRequests.some(
      (value) => value.action === 'project_display' && value.renderer?.status === 'ready',
    ),
  );
  // The stage reports ready after it makes the viewer, so the canvas exists by then.
  check((await page.locator('#stage canvas').count()) > 0, 'empty stage initializes the renderer');
  check(
    await page.evaluate(() =>
      window.__stageRequests.some(
        (value) =>
          value.action === 'project_display' &&
          value.generation === 'first' &&
          value.page === 'stage' &&
          value.renderer.error === null,
      ),
    ),
    'empty stage reports ready',
  );
  // The controls sit over the view: the Follow agent toggle, the cube's theme button and history.
  check(
    await page.evaluate(() =>
      window.__stageRequests
        .filter((item) => item.action === 'project_display')
        .every((item) => Object.keys(item.renderer).sort().join(',') === 'error,status'),
    ),
    'local renderer report contains only status and error',
  );
  check(
    (await page.locator('body > header, body > button:visible, body > p').count()) === 0,
    'stage has no surrounding UI',
  );
  check(
    (await page
      .locator('.golf-follow-actions button:visible', { hasText: 'Follow agent' })
      .getAttribute('aria-pressed')) === 'true',
    'stage shows the Follow agent toggle on',
  );
  check((await page.locator('a[href*="live.html"]').count()) === 0, 'no link to another page');
  // The run card says the page is connected; its History button is off while nothing ran.
  check(
    (await page.locator('.golf-run-card-name').textContent()) === 'Connected' &&
      (await page.locator('.golf-run-card-history').isDisabled()) &&
      (await page.locator('.golf-run-card-history').getAttribute('aria-expanded')) === 'false' &&
      !(await page.locator('#history').isVisible()),
    'the run card says Connected and the history starts closed',
  );
  // The cube's theme button switches the page and its viewer, and the choice is kept.
  check((await page.locator('#corner #theme').count()) === 0, 'no duplicate corner theme button');
  await page.locator('.golf-view-cube [data-control=theme]:visible').click();
  check(
    (await page.locator('html').getAttribute('data-theme')) === 'dark',
    'the theme button makes the page dark',
  );
  check(
    (await page.evaluate(() => localStorage.getItem('golf-live-theme'))) === 'dark',
    'the theme is kept',
  );
  await page.locator('.golf-view-cube [data-control=theme]:visible').click();
  check((await page.locator('html').getAttribute('data-theme')) === 'light', 'and light again');
  const edges = page.locator('.golf-view-cube [data-control=hidden-edges]:visible');
  for (const [mode, active] of [
    ['hidden', 'true'],
    ['wireframe', 'true'],
    ['visible', 'false'],
  ]) {
    await edges.click();
    await page.waitForFunction(
      (expected) =>
        document.querySelector(
          '.golf-view-cube [data-control=hidden-edges]:not([style*="display: none"])',
        )?.dataset.mode === expected,
      mode,
    );
    check(
      (await page.evaluate(() => window.__viewer.edgeDisplay)) === mode &&
        (await edges.getAttribute('data-mode')) === mode &&
        (await page
          .locator('.golf-cube-toolbar [data-tool=hidden-edges]:visible')
          .getAttribute('data-active')) === active,
      `wheel selects ${mode} edges`,
    );
  }
  const brokenCatalog = (route) => route.fulfill({ status: 503, body: 'unavailable' });
  await page.route('**/golf/project.json', brokenCatalog);
  await page.waitForFunction(
    () =>
      window.__stageRequests.some(
        (value) =>
          value.action === 'project_display' &&
          value.renderer?.status === 'failed' &&
          value.renderer.error.includes('503'),
      ),
    null,
    { timeout: 10000 },
  );
  await page.unroute('**/golf/project.json', brokenCatalog);
  await page.waitForFunction(
    () => {
      const reports = window.__stageRequests.filter((value) => value.action === 'project_display');
      return reports.at(-1)?.renderer.status === 'ready';
    },
    null,
    { timeout: 10000 },
  );
  // The stage says it is open every 2 seconds, with its own name.
  await page.waitForFunction(
    () => window.__stageRequests.filter((value) => value.action === 'ready').length >= 2,
    null,
    { timeout: 10000 },
  );
  check(
    await page.evaluate(() => {
      const names = window.__stageRequests
        .filter((value) => value.action === 'ready')
        .map((value) => value.page);
      return typeof names[0] === 'string' && names[0].length > 0 && new Set(names).size === 1;
    }),
    'the stage names itself the same way in each readiness event',
  );

  // `golf render --model build/other`: the stage draws it out of sight and sends its images.
  await page.evaluate(() => {
    const stream = window.__stageEvents.at(-1);
    const now = Date.now() / 1000;
    const activity = {
      id: 0,
      tool: 'render',
      started: now - 2,
      finished: now - 1,
      arguments: {},
      presentation: {},
      error: false,
      awaits_capture: true,
      // Playwright's browser is headless: golf-live gives it renders no user's page drew.
      headless_capture: true,
      result: {
        artifact: 'build/other',
        model_fingerprint: 'f'.repeat(64),
        resolved_render: {
          parts: ['pin'],
          views: ['top', 'iso'],
          size: [200, 150],
          highlight: { pin: ['Face(1v1)'] },
        },
      },
    };
    stream.send('progress', {
      schema: 1,
      id: 1,
      type: 'activity_finished',
      data: { activity },
    });
  });
  await page.waitForFunction(
    () => window.__stageRequests.some((value) => value.action === 'capture'),
    null,
    { timeout: 30000 },
  );
  const capture = await page.evaluate(() =>
    window.__stageRequests.find((value) => value.action === 'capture'),
  );
  check(!capture.error, `the stage draws the render: ${capture.error}`);
  check(capture.activity === 0, 'the capture is for the render');
  check(capture.images.length === 2, `one image a view: ${capture.images.length}`);
  // golf-live records each image's tile and the camera that drew it, for golf pick.
  check(
    capture.capture?.recipe === 1 && capture.capture?.samples === 4,
    `the capture names its recipe: ${JSON.stringify(capture.capture)}`,
  );
  check(
    capture.capture.tiles.length === 2 &&
      capture.capture.tiles.every(
        (tiles) =>
          tiles.length === 1 &&
          JSON.stringify(tiles[0].rect) === JSON.stringify([0, 0, 200, 150]) &&
          tiles[0].camera.view.length === 16 &&
          tiles[0].camera.projectionMatrix.length === 16 &&
          tiles[0].camera.near < tiles[0].camera.far,
      ),
    `each image has one tile with its camera: ${JSON.stringify(capture.capture.tiles)}`,
  );
  check(
    JSON.stringify(capture.capture.tiles[0][0].camera.view) !==
      JSON.stringify(capture.capture.tiles[1][0].camera.view),
    'the top and iso tiles have their own cameras',
  );
  const pictures = await page.evaluate(async (images) => {
    const measure = async (image) => {
      const bitmap = await createImageBitmap(await (await fetch(image)).blob());
      const context = new OffscreenCanvas(bitmap.width, bitmap.height).getContext('2d');
      context.drawImage(bitmap, 0, 0);
      const { data } = context.getImageData(0, 0, bitmap.width, bitmap.height);
      let drawn = 0;
      for (let i = 0; i < data.length; i += 4)
        if ([0, 1, 2].some((k) => Math.abs(data[k] - data[i + k]) > 12)) drawn += 1;
      return { width: bitmap.width, height: bitmap.height, drawn };
    };
    return Promise.all(images.map(measure));
  }, capture.images);
  for (const picture of pictures) {
    check(
      picture.width === 200 && picture.height === 150,
      `each image is the size asked for: ${picture.width} × ${picture.height}`,
    );
    check(picture.drawn > 50, `the pin is drawn: ${picture.drawn} pixels`);
  }
  check(
    (await page.locator('#stage canvas').count()) > 0 &&
      (await page.locator('#stage').getAttribute('data-models')) === '0',
    'the stage has a renderer but still shows no project model',
  );
  await page.waitForFunction(
    () =>
      document.querySelector('.golf-history-row[data-kind="render"] .golf-history-line')
        ?.textContent === 'Viewed · top',
  );

  const projectUrl = page.url();
  const projectPage = async (route) => {
    const response = await page.request.get(route.request().url());
    await route.fulfill({
      response,
      body: (await response.text()).replace(
        '<html lang="en">',
        '<html lang="en" data-golf-project>',
      ),
    });
  };
  let models = {
    'stand:build': { fingerprint: 'a'.repeat(64), geometry: '/assembly.golf-transfer' },
    'bracket:build': { fingerprint: 'b'.repeat(64), geometry: '/assembly.golf-transfer?bracket' },
  };
  await page.route(projectUrl, projectPage);
  const reports = {
    clearance: {
      summary: { mm: 3 },
      stale_inputs: [],
      overlays: {
        marker: { model: 'stand', geometry: '/assembly.golf-transfer?marker' },
      },
    },
  };
  await page.route('**/golf/project.json', (route) => route.fulfill({ json: { models, reports } }));
  await page.goto(projectUrl);
  await page.waitForFunction(() => document.querySelector('#stage')?.dataset.models === '2');
  check(
    await page.locator('#stage canvas').isVisible(),
    'authored project displays both built models',
  );
  check(
    (await page.locator('.golf-reports summary').textContent()) === 'clearance',
    'report listed',
  );
  check((await page.locator('#stage').getAttribute('data-overlays')) === '1', 'marker loaded');
  // Real pointer input must not replace the row between press and release.
  await page.evaluate(() => {
    window.__treeMutations = 0;
    const list = document.querySelector('#stage .golf-assembly-list');
    window.__treeObserver = new MutationObserver((changes) => {
      window.__treeMutations += changes.filter((change) => change.type === 'childList').length;
    });
    window.__treeObserver.observe(list, { childList: true, subtree: true });
  });
  const treeRow = page.locator('#stage .golf-assembly-row[data-model]').first();
  const box = await treeRow.boundingBox();
  check(box, 'assembly tree row is visible');
  // The leading border is part of the row, rather than its label or an action button.
  await page.mouse.move(box.x + 1, box.y + box.height / 2);
  await page.waitForTimeout(120);
  check(
    (await page.evaluate(() => window.__treeMutations)) < 4,
    'stationary hover does not rebuild the assembly rows',
  );
  await page.mouse.down();
  await page.waitForTimeout(60);
  await page.mouse.up();
  check(
    (await page
      .locator('#stage .golf-assembly-row[data-model]')
      .first()
      .getAttribute('aria-selected')) === 'true',
    'real pointer press and release select the same row',
  );
  await page.evaluate(() => window.__treeObserver.disconnect());
  reports.revisions = {
    status: 'complete',
    error: null,
    stale_inputs: [],
    summary: {
      revision_slider: {
        schema: 1,
        created_at: Date.now(),
        stops: [
          {
            key: 'before',
            label: 'Before',
            input: 'before',
            // A Node of a loaded model, as the worker writes it: `viewer.models` returns new Model
            // objects, so the page must not compare them by identity.
            source: { artifact: 'stand:build', occurrence: '/0' },
            original: 'revision-0/original',
          },
          {
            key: 'after',
            label: 'After',
            input: 'after',
            source: { artifact: 'bracket:build', occurrence: '/0' },
            original: 'revision-1/original',
          },
        ],
        pairs: [
          {
            from: 'before',
            to: 'after',
            common: 'pair-0/common',
            removed: 'pair-0/removed',
            added: 'pair-0/added',
            method: 'exact',
            fallback: null,
            deviation: null,
            ignored: 0,
            totals: { common: 0, removed: 0, added: 12, net: 12 },
          },
        ],
      },
    },
    overlays: {
      'revision-0/original': {
        model: 'before',
        geometry: '/assembly.golf-transfer?standby-before',
      },
      'revision-1/original': { model: 'after', geometry: '/assembly.golf-transfer?standby-after' },
      'pair-0/common': { model: 'after', geometry: '/assembly.golf-transfer?common' },
      'pair-0/removed': { model: 'before', geometry: '/assembly.golf-transfer?removed' },
      'pair-0/added': { model: 'after', geometry: '/assembly.golf-transfer?added' },
    },
  };
  await page.waitForFunction(() => document.querySelector('#stage')?.dataset.overlays === '6');
  await page.waitForFunction(() => document.querySelector('.golf-revisions input'));
  check(
    await page.locator('.golf-revisions input').isVisible(),
    'revision report adds Cinema slider',
  );
  check(
    (await page.locator('.golf-revisions input').getAttribute('aria-valuetext')) === 'After',
    'real source at final stop',
  );
  check(
    JSON.stringify(await page.locator('.golf-reports summary').allTextContents()) ===
      '["clearance"]',
    'the slider presents the revision report; the report list leaves it out',
  );
  const slider = page.locator('.golf-revisions input');
  // Pixels that differ from the background corner: the scene is drawn, not only the controls.
  const drawn = () =>
    page.evaluate(async () => {
      await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      const canvas = [...document.querySelectorAll('#stage canvas')].sort(
        (a, b) => b.width * b.height - a.width * a.height,
      )[0];
      const copy = new OffscreenCanvas(canvas.width, canvas.height).getContext('2d');
      copy.drawImage(canvas, 0, 0);
      const { data } = copy.getImageData(0, 0, canvas.width, canvas.height);
      let count = 0;
      for (let i = 0; i < data.length; i += 4)
        if ([0, 1, 2].some((k) => Math.abs(data[k] - data[i + k]) > 30)) count += 1;
      return count;
    });
  const moveSlider = (value) =>
    slider.evaluate((input, at) => {
      input.value = String(at);
      input.dispatchEvent(new Event('input', { bubbles: true }));
      input.dispatchEvent(new Event('change', { bubbles: true }));
    }, value);
  const empty = await page.evaluate(() => {
    const canvas = [...document.querySelectorAll('#stage canvas')].sort(
      (a, b) => b.width * b.height - a.width * a.height,
    )[0];
    return canvas.width * canvas.height;
  });
  const stopB = await drawn();
  await moveSlider(0.5);
  const middle = await drawn();
  const badges = page.locator('.golf-revisions-badge');
  for (const name of ['Added', 'Removed', 'Shared']) await badges.filter({ hasText: name }).click();
  const edgesOnly = await drawn();
  for (const name of ['Added', 'Removed', 'Shared']) {
    const badge = badges.filter({ hasText: name });
    await badge.click();
    const surfaces = await drawn();
    check(
      surfaces > edgesOnly * 1.5,
      `${name} draws region surfaces, not just source edges: ${surfaces} versus ${edgesOnly}`,
    );
    await badge.click();
    check((await drawn()) === edgesOnly, `${name} hides its surfaces again`);
  }
  for (const name of ['Added', 'Removed', 'Shared']) await badges.filter({ hasText: name }).click();
  await moveSlider(0);
  const stopA = await drawn();
  for (const [name, count] of [
    ['stop B', stopB],
    ['the middle', middle],
    ['stop A', stopA],
  ])
    check(count > empty * 0.008, `the scene is drawn at ${name}: ${count} of ${empty} pixels`);
  // At a stop the slider draws only the stop's source: the clearance marker, which the slider
  // does not draw, stays hidden whatever the tree says, while the tree's eye still hides the stop's
  // source. Rows are rebuilt on each change, so each eye is found again for each click.
  const eye = (label) =>
    page
      .locator('#stage .golf-assembly-row[data-model]')
      .filter({ has: page.getByText(label, { exact: true }) })
      .locator('.golf-assembly-eye')
      .first();
  await eye('marker').dispatchEvent('click');
  check((await drawn()) === stopA, 'at a stop the slider hides the marker');
  await eye('marker').dispatchEvent('click');
  await eye('stand:build').dispatchEvent('click');
  const withoutStand = await drawn();
  check(withoutStand < stopA, `the tree hides the stop's source: ${withoutStand} < ${stopA}`);
  await eye('stand:build').dispatchEvent('click');
  // Turned off, the comparison leaves the scene to the tree: the marker shows and its eye hides it.
  const toggle = page.locator('.golf-revisions-toggle');
  await toggle.click();
  check(!(await slider.isVisible()), 'off, the slider is hidden');
  // Every fixture model is the same assembly in the same place, so the sources are hidden first.
  await eye('stand:build').dispatchEvent('click');
  await eye('bracket:build').dispatchEvent('click');
  const marker = await drawn();
  await eye('marker').dispatchEvent('click');
  const nothing = await drawn();
  check(nothing < marker, `off, the marker shows and its eye hides it: ${nothing} < ${marker}`);
  for (const label of ['marker', 'bracket:build', 'stand:build'])
    await eye(label).dispatchEvent('click');
  await toggle.click();
  const shownAgain = await drawn();
  check(
    Math.abs(shownAgain - stopA) <= stopA * 0.01,
    `on again, the stop is drawn alone: ${shownAgain} against ${stopA}`,
  );
  await slider.focus();
  await slider.press('Home');
  await page.waitForFunction(() =>
    window.__stageRequests.some(
      (event) =>
        event.action === 'selection' &&
        event.value?.revisions?.report === 'revisions' &&
        event.value.revisions.from === 'before' &&
        event.value.revisions.to === 'before' &&
        event.value.revisions.fraction === 0,
    ),
  );
  await slider.press('ArrowRight');
  await page.waitForFunction(() =>
    window.__stageRequests.some(
      (event) =>
        event.action === 'selection' &&
        event.value?.revisions?.from === 'before' &&
        event.value.revisions.to === 'after' &&
        event.value.revisions.fraction > 0,
    ),
  );
  delete reports.revisions;
  // The last selection sent, not the last request: the page also sends `ready` every 2 s.
  await page.waitForFunction(
    () =>
      window.__stageRequests.filter((event) => event.action === 'selection').at(-1)?.value
        ?.revisions == null,
  );
  await page.waitForFunction(() => !document.querySelector('.golf-revisions'));
  reports.clearance.overlays = {};
  reports.clearance.stale_inputs = ['stand'];
  reports.clearance.command = 'golf analyse stand.clearance:analyse --model build/stand';
  models = { 'stand:build': models['stand:build'] };
  await page.waitForFunction(() => document.querySelector('#stage')?.dataset.models === '1');
  await page.waitForFunction(() => {
    const displays = window.__stageRequests.filter((event) => event.action === 'project_display');
    return (
      displays.some(({ models }) => models['bracket:build'] === 'b'.repeat(64)) &&
      displays.at(-1)?.models['stand:build'] === 'a'.repeat(64) &&
      !('bracket:build' in displays.at(-1).models)
    );
  });
  check(
    (await page.locator('#stage').getAttribute('data-overlays')) === '0',
    'stale marker removed',
  );
  check(
    (await page.locator('.golf-reports pre').textContent()).includes(reports.clearance.command),
    'stale report shows its exact command',
  );
  // Share a toolbar-only section, update it through the API, then retain its off plane.
  const sharedSectionButton = page
    .locator('#stage .golf-view-cube')
    .last()
    .getByRole('button', { name: 'Section', exact: true });
  await sharedSectionButton.click();
  await page.waitForFunction(() =>
    window.__stageRequests.some(
      (event) =>
        event.action === 'selection' &&
        event.value?.format === 6 &&
        event.value.groups.length === 0 &&
        event.value.sections[0]?.on === true,
    ),
  );
  const initialSection = await page.evaluate(
    () =>
      window.__stageRequests.findLast((event) => event.action === 'selection').value.sections[0],
  );
  const newPlane = [...initialSection.plane];
  newPlane[3] += 1;
  await page.evaluate((plane) => {
    window.__viewer.sections.find((section) => section.name === 'user').set({ plane });
  }, newPlane);
  await page.waitForFunction((plane) => {
    const section = window.__stageRequests.findLast((event) => event.action === 'selection')?.value
      ?.sections[0];
    return section?.on && JSON.stringify(section.plane) === JSON.stringify(plane);
  }, newPlane);
  const movedSection = await page.evaluate(
    () =>
      window.__stageRequests.findLast((event) => event.action === 'selection').value.sections[0],
  );
  await sharedSectionButton.click();
  await page.waitForFunction(
    () =>
      window.__stageRequests.findLast((event) => event.action === 'selection')?.value?.sections[0]
        ?.on === false,
  );
  check(
    await page.evaluate(
      (plane) =>
        JSON.stringify(
          window.__stageRequests.findLast((event) => event.action === 'selection').value.sections[0]
            .plane,
        ) === JSON.stringify(plane),
      movedSection.plane,
    ),
    'off section shares the last updated plane',
  );

  // golf-live watches the files each saved model's build read. While the agent edits one, the
  // model pulses, its row in the assembly tree is marked and the view says so; once the edit stops
  // the model is out of date, drawn see-through and marked, until a rebuild saves it again.
  const send = (id, type, data) =>
    page.evaluate((record) => window.__stageEvents.at(-1).send('progress', record), {
      schema: 1,
      id,
      type,
      data,
    });
  const stand = 'a'.repeat(64);
  const opacity = () => page.evaluate(() => window.__viewer.models[0].style().opacity);
  const opaque = await opacity();
  // Each part's look, by its node path.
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
  const partsOpaque = await partLooks();
  await send(1, 'model_state', {
    model: 'stand:build',
    state: 'editing',
    fingerprint: stand,
    reason: 'src/stand.py changed',
    files: ['src/stand.py'],
  });
  await page.waitForFunction(
    () =>
      document.querySelector('.golf-status-label')?.textContent === 'Agent Editing Geometry' &&
      document.querySelector('.golf-assembly-mark[data-mark="editing"]')?.textContent ===
        'Editing' &&
      document
        .querySelector('.golf-assembly-mark[data-mark="editing"]')
        .title.includes('src/stand.py'),
    null,
    { timeout: 10000 },
  );
  // It pulses: its opacity goes down and up again.
  await page.waitForFunction(() => window.__viewer.models[0].style().opacity < 0.5, null, {
    timeout: 5000,
  });
  await page.waitForFunction(() => window.__viewer.models[0].style().opacity > 0.5, null, {
    timeout: 5000,
  });
  await send(2, 'model_state', {
    model: 'stand:build',
    state: 'out_of_date',
    fingerprint: stand,
    reason: 'src/stand.py changed',
    files: ['src/stand.py'],
  });
  await page.waitForFunction(
    () =>
      !document.querySelector('.golf-status-label') &&
      document.querySelector('.golf-assembly-mark[data-mark="out_of_date"]')?.textContent ===
        'Out of date' &&
      !document.querySelector('.golf-assembly-mark[data-mark="editing"]'),
    null,
    { timeout: 10000 },
  );
  check((await opacity()) === 0.18, `an out-of-date model is faint: ${await opacity()}`);
  // It is drawn under every other model, its faces and its edges see-through, so nothing is behind
  // it: drawn first in the opaque pass, blended, with no depth.
  const underlay = () =>
    page.evaluate(() => {
      const drawn = [];
      window.__viewer.three.scene.traverse((object) => {
        if (!object.isMesh || !object.visible || object.renderOrder >= 0) return;
        for (const material of [object.material].flat())
          drawn.push({
            edge: Boolean(material.uniforms?.opacity),
            opacity: material.uniforms?.opacity?.value ?? null,
            transparent: material.transparent,
            depthWrite: material.depthWrite,
          });
      });
      return { depthMode: window.__viewer.models[0].style().depthMode, drawn };
    });
  const ghost = await underlay();
  check(
    ghost.depthMode === 'underlay' &&
      ghost.drawn.some((item) => !item.edge) &&
      ghost.drawn.some((item) => item.edge && Math.abs(item.opacity - 0.18) < 1e-6) &&
      ghost.drawn.every((item) => !item.transparent && !item.depthWrite),
    `an out-of-date model and its see-through edges draw under the rest: ${JSON.stringify(ghost)}`,
  );
  const steady = await page.evaluate(
    () =>
      new Promise((resolve) => {
        const values = new Set();
        const timer = setInterval(() => values.add(window.__viewer.models[0].style().opacity), 100);
        setTimeout(() => {
          clearInterval(timer);
          resolve([...values]);
        }, 1600);
      }),
  );
  check(steady.length === 1, `it no longer pulses: ${steady}`);
  // A record that names the parts marks only those: the stand's first part, from an input that is
  // out of date, see-through and under the rest; its second, its own script's, pulsing while the
  // agent edits the script; its other parts and the stand itself as they were drawn.
  await send(3, 'model_state', {
    model: 'stand:build',
    state: 'editing',
    fingerprint: stand,
    reason: 'src/stand.py changed',
    files: ['src/stand.py'],
    parts: [
      { state: 'out_of_date', reason: 'its input plate is out of date', nodes: [[0, 1]] },
      { state: 'editing', reason: 'src/stand.py changed', nodes: [[1, 1]] },
    ],
  });
  await page.waitForFunction(
    () => {
      const texts = [...document.querySelectorAll('.golf-assembly-mark')].map(
        (mark) => mark.textContent,
      );
      return (
        window.__viewer.models[0].node('/0').style()?.depthMode === 'underlay' &&
        texts.includes('1 part out of date') &&
        texts.includes('1 part being edited') &&
        document.querySelector('.golf-status-label')?.textContent === 'Agent Editing Geometry'
      );
    },
    null,
    { timeout: 10000 },
  );
  const drawnName = await page.evaluate(() => window.__viewer.models[0].name);
  const partMarks = await page.evaluate(() =>
    [...document.querySelectorAll('.golf-assembly-mark')].map((mark) => [
      mark.closest('[data-key]')?.dataset.key,
      mark.dataset.mark,
      mark.textContent,
    ]),
  );
  check(
    partMarks.some(
      ([key, kind]) => key === JSON.stringify([drawnName, '/0']) && kind === 'out_of_date',
    ) &&
      partMarks.some(
        ([key, kind]) => key === JSON.stringify([drawnName, '/1']) && kind === 'editing',
      ),
    `each part's row is marked with its own state: ${JSON.stringify(partMarks)}`,
  );
  check(
    (await opacity()) === opaque && (await underlay()).depthMode === 'normal',
    'the stand itself is drawn as before',
  );
  await page.waitForFunction(
    () => window.__viewer.models[0].node('/1').style()?.opacity < 0.5,
    null,
    {
      timeout: 5000,
    },
  );
  await page.waitForFunction(
    () => window.__viewer.models[0].node('/1').style()?.opacity > 0.5,
    null,
    {
      timeout: 5000,
    },
  );
  const looks = await partLooks();
  check(
    looks['/0'].opacity === 0.18 &&
      Object.entries(looks)
        .filter(([path]) => path !== '/0' && path !== '/1')
        .every(([path, look]) => JSON.stringify(look) === JSON.stringify(partsOpaque[path])),
    `only the parts the record names are marked: ${JSON.stringify(looks)}`,
  );
  // The rebuild saves a new model; golf-live says it is current, and the marks go.
  models = { 'stand:build': { ...models['stand:build'], fingerprint: 'c'.repeat(64) } };
  await send(4, 'model_state', { model: 'stand:build', state: 'current', fingerprint: null });
  await page.waitForFunction(
    () =>
      !document.querySelector(
        '.golf-assembly-mark:is([data-mark="editing"], [data-mark="out_of_date"])',
      ) && !document.querySelector('.golf-status-label'),
    null,
    { timeout: 10000 },
  );
  check((await opacity()) === opaque, `the rebuilt model is drawn as before: ${await opacity()}`);
  const partsAfter = await partLooks();
  check(
    JSON.stringify(partsAfter) === JSON.stringify(partsOpaque),
    `the rebuilt model's parts are drawn as before: ${JSON.stringify(partsAfter)}`,
  );
  const rebuilt = await underlay();
  check(
    rebuilt.depthMode === 'normal' && !rebuilt.drawn.length,
    `the rebuilt model is drawn with the rest again: ${JSON.stringify(rebuilt)}`,
  );

  const artifactPage = new URL(projectUrl);
  artifactPage.searchParams.set('projectArtifact', '1');
  const artifactUrl = artifactPage.href;
  await page.route(artifactUrl, projectPage);
  await page.addInitScript(() => {
    if (!new URL(location.href).searchParams.has('projectArtifact')) return;
    window.ackAttempts = 0;
    window.runtimeDocuments = new URL(location.href).searchParams.has('failProbe')
      ? JSON.parse(sessionStorage.getItem('probeRuntime') ?? '{}')
      : {};
    window.claude = {
      use: (kind) =>
        kind === 'room'
          ? {
              presence: (data) => {
                window.projectSelection = structuredClone(data).golf_selection;
              },
              canSendToClaudeSession: () => 'available_if_opened',
            }
          : kind === 'user'
            ? { isOwner: () => true }
            : {
                collection: () => ({
                  orderBy: () => ({
                    onSnapshot: (receive, onError) => {
                      window.failCatalogSubscription = onError;
                      window.receiveCatalog = receive;
                    },
                  }),
                }),
                doc: (path) => ({
                  get: () => Promise.resolve({ data: () => window.runtimeDocuments[path] }),
                  set: (data) => {
                    const cloned = structuredClone(data);
                    if (path === 'golf_context/selection') {
                      window.projectContextSelection = cloned.golf_selection;
                      return;
                    }
                    if (!['golf_context/runtime', 'golf_context/runtime_failure'].includes(path))
                      throw new Error(`Unexpected document: ${path}`);
                    if (window.rejectAck) throw new Error('no write permission');
                    if (path === 'golf_context/runtime' && !window.ackAttempts++)
                      throw new Error('temporary write failure');
                    window.runtimeDocuments[path] = cloned;
                    if (new URL(location.href).searchParams.has('failProbe'))
                      sessionStorage.setItem(
                        'probeRuntime',
                        JSON.stringify(window.runtimeDocuments),
                      );
                    if (path === 'golf_context/runtime') window.catalogAck = cloned.golf_runtime;
                  },
                }),
              },
    };
  });
  const transfer = await (
    await page.request.get(new URL('/assembly.golf-transfer', projectUrl).href)
  ).body();
  const sha = createHash('sha256').update(transfer).digest('hex');
  await page.route('**/_blob/project-asset', (route) =>
    route.fulfill({ body: transfer.toString('base64') }),
  );
  await page.goto(artifactUrl);
  await page.waitForFunction(() => Boolean(window.receiveCatalog));
  await page.evaluate(
    ({ sha, length }) => {
      const path = `/golf/geometry/${sha}.golf-transfer`;
      const records = [
        {
          id: 'blob',
          schema: 1,
          type: 'blob_registered',
          data: {
            kind: 'project_geometry',
            path,
            asset: 'project-asset',
            bytes: length,
            sha256: sha,
          },
        },
        {
          id: 'saved',
          schema: 1,
          type: 'state_changed',
          data: {
            catalog_id: 'catalog-a',
            catalog: {
              models: {
                bracket: { geometry: '/missing.golf-transfer', fingerprint: 'bracket-before' },
                stand: { geometry: path, fingerprint: 'stand-before' },
              },
              reports: {},
            },
          },
        },
      ];
      window.receiveCatalog({
        docs: [
          { id: 'checkpoint', data: () => ({ generation: 'artifact-a', order: '01', records }) },
        ],
      });
    },
    { sha, length: transfer.length },
  );
  await page.waitForFunction(() => window.catalogAck?.catalog_id === 'catalog-a');
  check(
    await page.locator('#stage canvas').isVisible(),
    'artifact displays verified saved geometry',
  );
  check(
    await page.evaluate(
      () => window.catalogAck.loaded && window.catalogAck.generation === 'artifact-a',
    ),
    'artifact acknowledged catalog',
  );
  check(
    await page.evaluate(
      () =>
        window.catalogAck.status === 'failed' &&
        window.catalogAck.models.stand === 'stand-before' &&
        !('bracket' in window.catalogAck.models),
    ),
    'failed partial load records only the displayed stand',
  );
  const selectedFaces = () =>
    page.evaluate(() => window.projectSelection?.groups?.flatMap((group) => group.entities) ?? []);
  const canvas = await page.locator('#stage canvas').boundingBox();
  // The fitted stand covers the centre of the canvas. Wait for its shared selection
  // before using this coordinate for reference placement.
  const selectedAt = [canvas.x + canvas.width / 2, canvas.y + canvas.height / 2];
  await page.mouse.click(...selectedAt);
  await page.waitForFunction(() =>
    window.projectSelection?.groups?.some((group) =>
      group.entities.some(
        (face) => face.artifact === 'stand' && face.fingerprint === 'stand-before',
      ),
    ),
  );
  check(
    await page.evaluate(() => {
      const pick = window.projectSelection?.groups?.[0]?.entities[0];
      return (
        window.projectSelection?.format === 6 &&
        pick?.artifact === 'stand' &&
        pick.ids[0].id.startsWith('Face') &&
        pick.fingerprint === 'stand-before' &&
        typeof pick.occurrence === 'string'
      );
    }),
    'a picked occurrence identifies the displayed model and fingerprint',
  );
  const referenceButton = page
    .locator('#stage .golf-view-cube')
    .last()
    .getByRole('button', { name: 'References' });
  await referenceButton.click();
  check(
    (await referenceButton.getAttribute('aria-pressed')) === 'true',
    'stage reference tool is on',
  );
  await page.mouse.click(...selectedAt);
  await page.keyboard.press('Escape');
  await page
    .locator('#stage .golf-reference-ring')
    .getByRole('button', { name: 'Axis', exact: true })
    .click();
  await page.mouse.click(...selectedAt);
  try {
    await page.waitForFunction(
      () => {
        const hasSelection = (value) =>
          value?.groups?.some(
            (group) =>
              group.entities.length &&
              ['point', 'axis'].every((kind) =>
                group.references.some((reference) => reference.kind === kind),
              ),
          );
        return (
          hasSelection(window.projectSelection) && hasSelection(window.projectContextSelection)
        );
      },
      null,
      { timeout: 5000 },
    );
  } catch (error) {
    const state = await page.evaluate(
      ([x, y]) => ({
        projectSelection: window.projectSelection,
        projectContextSelection: window.projectContextSelection,
        target: document.elementFromPoint(x, y)?.outerHTML.slice(0, 300),
        referencePressed: document
          .querySelector('#stage [aria-label="References"]')
          ?.getAttribute('aria-pressed'),
      }),
      selectedAt,
    );
    throw new Error(`Stage reference selection timed out: ${JSON.stringify(state)}`, {
      cause: error,
    });
  }
  check(
    await page.evaluate(() => {
      const valid = (value) => {
        const group = value?.groups?.find((item) => item.entities.length);
        const point = group?.references.find((item) => item.kind === 'point');
        const axis = group?.references.find((item) => item.kind === 'axis');
        return (
          group.entities.some(
            (face) => face.artifact === 'stand' && face.fingerprint === 'stand-before',
          ) &&
          Array.isArray(point?.at) &&
          point.at.length === 3 &&
          point.at.every(Number.isFinite) &&
          Array.isArray(axis?.anchor) &&
          axis.anchor.length === 3 &&
          axis.anchor.every(Number.isFinite) &&
          Array.isArray(axis?.direction) &&
          axis.direction.length === 3 &&
          axis.direction.every(Number.isFinite)
        );
      };
      return valid(window.projectSelection) && valid(window.projectContextSelection);
    }),
    'stage artifact shares the picked face and plain point and axis coordinates in both destinations',
  );
  await referenceButton.click();
  // A left drag over the whole stage selects every face inside it, and the stage shares them.
  await page.mouse.move(canvas.x + 2, canvas.y + 2);
  await page.mouse.down();
  await page.mouse.move(canvas.x + canvas.width - 2, canvas.y + canvas.height - 2, { steps: 5 });
  await page.mouse.up();
  await page.waitForFunction(() =>
    window.projectSelection?.groups?.some((group) =>
      group.entities.some((set) => set.ids.length > 1),
    ),
  );
  check(
    await page.evaluate(() =>
      window.projectSelection.groups
        .flatMap((group) => group.entities)
        .every(
          (set) => set.artifact === 'stand' && set.ids.every((pick) => pick.id.startsWith('Face')),
        ),
    ),
    `the box selects faces of the stand: ${JSON.stringify(await selectedFaces())}`,
  );
  await page.evaluate((sha) => {
    const path = `/golf/geometry/${sha}.golf-transfer`;
    const records = [
      {
        id: 'both',
        schema: 1,
        type: 'state_changed',
        data: {
          catalog_id: 'catalog-b',
          catalog: {
            models: {
              stand: { geometry: path, fingerprint: 'stand-before' },
              bracket: { geometry: path, fingerprint: 'bracket-after' },
            },
            reports: {},
          },
        },
      },
    ];
    window.receiveCatalog({
      docs: [{ id: 'both', data: () => ({ order: '02', generation: 'artifact-a', records }) }],
    });
  }, sha);
  await page.waitForFunction(() => window.catalogAck?.catalog_id === 'catalog-b');
  check(
    await page.evaluate(
      () =>
        window.catalogAck.status === 'model_shown' &&
        window.catalogAck.models.stand === 'stand-before' &&
        window.catalogAck.models.bracket === 'bracket-after',
    ),
    'rebuilding one model preserves the other acknowledgement',
  );
  check(
    await page.evaluate(
      () => window.projectSelection?.groups?.[0]?.entities[0]?.fingerprint === 'stand-before',
    ),
    'a pick survives rebuilding the other model',
  );
  await page.evaluate((sha) => {
    const path = `/golf/geometry/${sha}.golf-transfer`;
    const records = [
      {
        id: 'edit',
        schema: 1,
        type: 'state_changed',
        data: {
          catalog_id: 'catalog-c',
          catalog: {
            models: {
              stand: { geometry: path, fingerprint: 'stand-edited' },
              bracket: { geometry: path, fingerprint: 'bracket-after' },
            },
            reports: {},
          },
        },
      },
    ];
    window.receiveCatalog({
      docs: [{ id: 'edit', data: () => ({ order: '03', generation: 'artifact-a', records }) }],
    });
  }, sha);
  await page.waitForFunction(
    () =>
      window.catalogAck?.models?.stand === 'stand-edited' &&
      !window.projectSelection?.groups?.some((group) => group.entities.length),
  );
  const beforeStorageError = await page.evaluate(() => JSON.stringify(window.catalogAck.renderer));
  await page.evaluate(() =>
    window.failCatalogSubscription(new Error('golf_sends subscription: permission denied')),
  );
  await page.waitForTimeout(100);
  check(
    await page.evaluate(
      (before) =>
        JSON.stringify(window.catalogAck.renderer) === before &&
        !window.catalogAck.renderer_message,
      beforeStorageError,
    ),
    'storage subscription errors do not become renderer failures',
  );
  const catalog = Buffer.from(
    JSON.stringify({
      models: {
        stand: { geometry: `/golf/geometry/${sha}.golf-transfer`, fingerprint: 'stand-edited' },
        bracket: { geometry: `/golf/geometry/${sha}.golf-transfer`, fingerprint: 'bracket-after' },
      },
      reports: {
        cleared: {
          status: 'complete',
          error: null,
          summary: { message: 'x'.repeat(230000) },
          stale_inputs: [],
          overlays: {},
        },
        revisions: {
          status: 'complete',
          error: null,
          stale_inputs: [],
          summary: {
            revision_slider: {
              schema: 1,
              created_at: 20,
              stops: [
                {
                  key: 'before',
                  label: 'Restored before',
                  input: 'before',
                  source: { artifact: 'stand' },
                  original: 'before',
                },
                {
                  key: 'after',
                  label: 'Restored after',
                  input: 'after',
                  source: { artifact: 'bracket' },
                  original: 'after',
                },
              ],
              pairs: [
                {
                  from: 'before',
                  to: 'after',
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
        },
      },
    }),
  );
  const catalogDigest = createHash('sha256').update(catalog).digest('hex');
  await page.route('**/_blob/catalog-asset', (route) =>
    route.fulfill({ body: catalog.toString('base64') }),
  );
  await page.evaluate(
    ({ digest, bytes }) => {
      const records = [
        {
          id: 'catalog-file',
          type: 'blob_registered',
          schema: 1,
          data: {
            kind: 'file',
            sha256: digest,
            bytes,
            asset: 'catalog-asset',
          },
        },
        {
          id: 'next',
          type: 'state_changed',
          schema: 1,
          data: { catalog_id: digest, catalog_file: digest },
        },
      ];
      window.receiveCatalog({
        docs: [{ id: 'updated', data: () => ({ order: '04', generation: 'artifact-a', records }) }],
      });
    },
    { digest: catalogDigest, bytes: catalog.length },
  );
  await page.waitForFunction(
    (digest) =>
      window.catalogAck?.catalog_id === digest &&
      window.catalogAck.loaded &&
      document.querySelector('.golf-revisions input') &&
      document.querySelector('#stage')?.dataset.models === '2',
    catalogDigest,
  );
  check(
    (await page.locator('.golf-revisions').textContent()).includes('Restored before') &&
      (await page.locator('.golf-revisions').textContent()).includes('Restored after'),
    'the large catalog report was restored and shown in the slider',
  );
  check(
    (await page.locator('.golf-reports').count()) === 0,
    'an artifact does not list the restored ordinary report',
  );
  // A corrupt catalog, unlike a missing model transfer, fails before the viewer can load it.
  const repairedCatalog = Buffer.from(JSON.stringify({ models: {}, reports: {} }));
  const repairedDigest = createHash('sha256').update(repairedCatalog).digest('hex');
  const corruptCatalog = (route) =>
    route.fulfill({ body: Buffer.from('corrupt').toString('base64') });
  await page.route('**/_blob/catalog-broken', corruptCatalog);
  const sendCatalog = async () =>
    page.evaluate(
      ({ digest, bytes }) => {
        const records = [
          {
            id: 'broken-file',
            schema: 1,
            type: 'blob_registered',
            data: { kind: 'file', sha256: digest, bytes, asset: 'catalog-broken' },
          },
          {
            id: 'broken-publication',
            schema: 1,
            type: 'state_changed',
            data: { catalog_id: digest, catalog_file: digest },
          },
        ];
        window.receiveCatalog({
          docs: [
            {
              id: 'catalog-retry',
              data: () => ({ order: '04a', generation: 'artifact-a', records }),
            },
          ],
        });
      },
      { digest: repairedDigest, bytes: repairedCatalog.length },
    );
  await sendCatalog();
  await page.waitForFunction(
    () =>
      window.catalogAck?.renderer?.status === 'failed' &&
      /catalog|checksum|size|length/i.test(window.catalogAck.renderer.error),
  );
  check(
    await page.evaluate(() => window.catalogAck.renderer_message?.includes('The 3D view failed.')),
    'corrupt catalog sends general failure advice',
  );
  await page.unroute('**/_blob/catalog-broken', corruptCatalog);
  await page.route('**/_blob/catalog-broken', (route) =>
    route.fulfill({ body: repairedCatalog.toString('base64') }),
  );
  await sendCatalog();
  await page.waitForFunction(
    (digest) =>
      window.catalogAck?.catalog_id === digest && window.catalogAck?.renderer?.status === 'ready',
    repairedDigest,
  );
  check(
    await page.evaluate(() => window.ackAttempts > 1),
    'temporary acknowledgement failure retried',
  );
  const probePage = new URL(artifactUrl);
  probePage.searchParams.set('failProbe', '1');
  await page.route(probePage.href, projectPage);
  await page.addInitScript(() => {
    if (!new URL(location.href).searchParams.has('failProbe')) return;
    window.failProbe = sessionStorage.getItem('probeDisabled') !== '1';
    const original = HTMLCanvasElement.prototype.getContext;
    HTMLCanvasElement.prototype.getContext = function (kind, options) {
      if (kind === 'webgl2' && !this.isConnected && window.failProbe) {
        const error = new Event('webglcontextcreationerror');
        Object.defineProperty(error, 'statusMessage', { value: 'WebGL 2 blocked' });
        this.dispatchEvent(error);
        window.probeOptions = options;
        return null;
      }
      return original.call(this, kind, options);
    };
  });
  let stillRequests = 0;
  await page.route('**/stills/**', (route) => {
    stillRequests++;
    return route.abort();
  });
  let geometryRequests = 0;
  await page.route('**/_blob/probe-model', (route) => {
    geometryRequests++;
    return route.fulfill({ body: transfer.toString('base64') });
  });
  await page.goto(probePage.href);
  await page.waitForFunction(
    () =>
      window.runtimeDocuments?.['golf_context/runtime_failure'] &&
      window.catalogAck?.status === 'failed',
  );
  check(
    (await page.locator('.golf-renderer-failure, .golf-stills').count()) === 0 &&
      stillRequests === 0,
    'failed probe shows no alert or stills and requests no stills',
  );
  check(
    await page.evaluate(() => window.catalogAck.renderer_message?.includes('browser with WebGL 2')),
    'artifact failure record gives host advice',
  );
  check(
    await page.evaluate(
      () =>
        window.catalogAck.status === 'failed' &&
        window.runtimeDocuments['golf_context/runtime_failure'].golf_runtime.phase ===
          'context_create' &&
        window.catalogAck.webgl2.available === false &&
        window.catalogAck.webgl2.status_message === 'WebGL 2 blocked' &&
        /^(Chrome|Chromium) \/ Linux$/.test(window.catalogAck.client) &&
        /^[0-9a-f-]{36}$/.test(window.catalogAck.viewer_id) &&
        window.probeOptions.failIfMajorPerformanceCaveat === false,
    ),
    'failed probe records client, phase and reason',
  );
  await page.evaluate(
    ({ sha, length }) =>
      window.receiveCatalog({
        docs: [
          {
            id: 'probe-catalog',
            data: () => ({
              generation: 'artifact-a',
              order: '01',
              records: [
                {
                  id: 'probe-blob',
                  schema: 1,
                  type: 'blob_registered',
                  data: {
                    kind: 'project_geometry',
                    path: `/golf/geometry/${sha}.golf-transfer`,
                    asset: 'probe-model',
                    bytes: length,
                    sha256: sha,
                  },
                },
                {
                  id: 'probe',
                  schema: 1,
                  type: 'state_changed',
                  data: {
                    catalog_id: 'probe',
                    catalog: {
                      models: {
                        stand: {
                          geometry: `/golf/geometry/${sha}.golf-transfer`,
                          fingerprint: sha,
                        },
                        bracket: {
                          geometry: `/golf/geometry/${sha}.golf-transfer`,
                          fingerprint: 'bracket-unchanged',
                        },
                      },
                      reports: {
                        revisions: {
                          status: 'complete',
                          stale_inputs: [],
                          inputs: { before: 'input-old' },
                          overlays: {
                            original: {
                              geometry: `/golf/geometry/${sha}.golf-transfer`,
                              fingerprint: 'overlay-old',
                            },
                          },
                        },
                      },
                    },
                  },
                },
              ],
            }),
          },
        ],
      }),
    { sha, length: transfer.length },
  );
  await page.waitForFunction(() => window.catalogAck?.catalog_id === 'probe');
  check(
    await page.evaluate(
      () =>
        window.catalogAck.status === 'failed' &&
        document.querySelectorAll('.golf-renderer-failure, .golf-stills').length === 0,
    ),
    'failed artifact records failure without showing an alert or stills',
  );
  await page.evaluate(
    (sha) =>
      window.receiveCatalog({
        docs: [
          {
            id: 'changed-stills',
            data: () => ({
              generation: 'artifact-a',
              order: '01a',
              records: [
                {
                  id: 'changed',
                  schema: 1,
                  type: 'state_changed',
                  data: {
                    catalog_id: 'probe-changed',
                    catalog: {
                      models: {
                        stand: {
                          geometry: `/golf/geometry/${sha}.golf-transfer`,
                          fingerprint: 'new-stand',
                        },
                        bracket: {
                          geometry: `/golf/geometry/${sha}.golf-transfer`,
                          fingerprint: 'bracket-unchanged',
                        },
                      },
                      reports: {
                        revisions: {
                          status: 'complete',
                          stale_inputs: [],
                          inputs: { before: 'input-new' },
                          overlays: {
                            original: {
                              geometry: `/golf/geometry/${sha}.golf-transfer`,
                              fingerprint: 'overlay-old',
                            },
                          },
                        },
                      },
                    },
                  },
                },
              ],
            }),
          },
        ],
      }),
    sha,
  );
  await page.waitForFunction(
    () =>
      window.catalogAck?.catalog_id === 'probe-changed' && window.catalogAck.status === 'failed',
  );
  check(
    (await page.locator('.golf-renderer-failure, .golf-stills').count()) === 0 &&
      stillRequests === 0,
    'changed catalog keeps failure in records and does not request stills',
  );
  check(geometryRequests === 0, 'failed probe requests no geometry despite a model');
  const failedViewer = await page.evaluate(() =>
    structuredClone(window.runtimeDocuments['golf_context/runtime_failure']),
  );
  await page.evaluate(() => {
    window.failProbe = false;
  });
  await page.evaluate(
    ({ sha, length }) =>
      window.receiveCatalog({
        docs: [
          {
            id: 'probe-retry',
            data: () => ({
              generation: 'artifact-a',
              order: '02',
              records: [
                {
                  id: 'probe-blob',
                  schema: 1,
                  type: 'blob_registered',
                  data: {
                    kind: 'project_geometry',
                    path: `/golf/geometry/${sha}.golf-transfer`,
                    asset: 'probe-model',
                    bytes: length,
                    sha256: sha,
                  },
                },
                {
                  id: 'probe',
                  schema: 1,
                  type: 'state_changed',
                  data: {
                    catalog_id: 'probe-retry',
                    catalog: {
                      models: {
                        stand: {
                          geometry: `/golf/geometry/${sha}.golf-transfer`,
                          fingerprint: sha,
                        },
                      },
                      reports: {},
                    },
                  },
                },
              ],
            }),
          },
        ],
      }),
    { sha, length: transfer.length },
  );
  await page.waitForFunction(() => window.catalogAck?.status === 'model_shown');
  check(
    (await page.locator('.golf-renderer-failure, .golf-stills').count()) === 0,
    'recovery adds no alert or stills',
  );
  await page.waitForFunction(
    () => window.runtimeDocuments['golf_context/runtime_failure']?.golf_runtime.recovered_at,
  );
  check(
    await page.evaluate(
      () =>
        window.runtimeDocuments['golf_context/runtime_failure'].golf_runtime.viewer_id ===
        window.catalogAck.viewer_id,
    ),
    'own successful frame marks recovery',
  );
  await page.evaluate(() =>
    document
      .querySelector('#stage canvas')
      .dispatchEvent(new Event('webglcontextlost', { cancelable: true })),
  );
  await page.waitForFunction(
    () =>
      window.runtimeDocuments['golf_context/runtime_failure']?.golf_runtime.phase ===
      'context_lost',
  );
  check(
    (await page.locator('.golf-renderer-failure, .golf-stills').count()) === 0 &&
      (await page.evaluate(
        () =>
          document.querySelector('#stage').dataset.renderer === 'failed' &&
          document
            .querySelector('#stage')
            .dataset.rendererMessage?.includes('lost its WebGL context'),
      )),
    'context loss records failure without adding an alert or stills',
  );
  await page.evaluate(() =>
    document.querySelector('#stage canvas').dispatchEvent(new Event('webglcontextrestored')),
  );
  await page.waitForFunction(
    () => window.runtimeDocuments['golf_context/runtime_failure']?.golf_runtime.recovered_at,
  );
  check(
    (await page.locator('.golf-renderer-failure, .golf-stills').count()) === 0 &&
      (await page.evaluate(
        () => document.querySelector('#stage').dataset.rendererMessage === undefined,
      )),
    'restored frame clears failure message without adding an alert or stills',
  );
  check(
    await page.evaluate(
      (old) => window.catalogAck.viewer_id === old.golf_runtime.viewer_id,
      failedViewer,
    ),
    'recovery belongs to the failed viewer',
  );
  await page.evaluate(() =>
    document
      .querySelector('#stage canvas')
      .dispatchEvent(new Event('webglcontextlost', { cancelable: true })),
  );
  await page.waitForFunction(
    () =>
      window.runtimeDocuments['golf_context/runtime_failure']?.golf_runtime.phase ===
        'context_lost' &&
      !window.runtimeDocuments['golf_context/runtime_failure'].golf_runtime.recovered_at,
  );
  const otherFailure = await page.evaluate(() =>
    structuredClone(window.runtimeDocuments['golf_context/runtime_failure']),
  );
  await page.evaluate(() => sessionStorage.setItem('probeDisabled', '1'));
  await page.goto(probePage.href);
  await page.waitForFunction(() => Boolean(window.receiveCatalog));
  await page.evaluate(() =>
    window.receiveCatalog({
      docs: [
        {
          id: 'second-viewer',
          data: () => ({
            generation: 'artifact-a',
            order: '01',
            records: [
              {
                id: 'second',
                schema: 1,
                type: 'state_changed',
                data: { catalog_id: 'second', catalog: { models: {}, reports: {} } },
              },
            ],
          }),
        },
      ],
    }),
  );
  await page.waitForFunction(
    () =>
      window.catalogAck?.catalog_id === 'second' && window.catalogAck.status === 'ready_no_model',
  );
  check(
    await page.evaluate(
      (old) =>
        window.catalogAck.viewer_id !== old.golf_runtime.viewer_id &&
        JSON.stringify(window.runtimeDocuments['golf_context/runtime_failure']) ===
          JSON.stringify(old),
      otherFailure,
    ),
    'another viewer drawing a frame does not close an open failure',
  );
  await page.unroute(probePage.href, projectPage);
  await page.unroute(artifactUrl, projectPage);
  await page.unroute(projectUrl, projectPage);
  const warnings = [];
  page.on('console', (message) => {
    if (message.type() === 'warning') warnings.push(message.text());
  });
  await page.evaluate(() => {
    window.rejectAck = true;
    const data = { catalog_id: 'denied', catalog: { models: {}, reports: {} } };
    const records = [{ id: 'denied', schema: 1, type: 'state_changed', data }];
    window.receiveCatalog({
      docs: [{ id: 'denied', data: () => ({ order: '05', generation: 'artifact-a', records }) }],
    });
  });
  await page.waitForFunction(() => document.querySelector('.golf-reports summary') == null);
  for (
    let n = 0;
    n < 40 && !warnings.some((message) => message.includes('no write permission'));
    n++
  )
    await page.waitForTimeout(50);
  check(
    warnings.some((message) => message.includes('no write permission')),
    'permission denial reported',
  );
  check(
    await page.evaluate(() => window.catalogAck.catalog_id !== 'denied'),
    'denied checkpoint remains unacknowledged',
  );
  // Two boxes overlap in the top view. The larger face has visible pixels around the smaller box.
  await page.evaluate(async () => {
    const { createViewer } = await import('/dist/cinema.js');
    const { loadGolf } = await import('/dist/internals.js');
    const golf = await loadGolf();
    const large = golf.Part.cuboid(20, 20, 2);
    const small = golf.Part.cuboid(4, 4, 2, golf.Location.translation(0, 0, 8));
    large.set_name('large');
    small.set_name('small');
    const stage = document.createElement('div');
    stage.id = 'box-fixture';
    stage.style.cssText = 'position:fixed;top:0;left:0;width:400px;height:300px;z-index:100';
    document.body.append(stage);
    const viewer = createViewer(stage, {
      kernel: 'worker',
      preloadKernel: false,
      assemblyTree: false,
    });
    const model = await viewer.load(
      golf.export_transfer(new golf.Group('root').with_part(large).with_part(small), 0.1, 15),
    );
    viewer.camera.setView('top');
    viewer.camera.fit();
    window.__boxFixture = {
      viewer,
      hoverOverlay: () => viewer.three.scene.getObjectByName(`hover\u0000${model.name}`),
      large: model.find('large'),
      small: model.find('small'),
      largeTop: large.faces().highest(large, golf.Axis.Z).to_array()[0].debug_record_key().text(),
      largeBottom: large.faces().lowest(large, golf.Axis.Z).to_array()[0].debug_record_key().text(),
      smallTop: small.faces().highest(small, golf.Axis.Z).to_array()[0].debug_record_key().text(),
    };
  });
  // Exercise real WebGL frame failures, including the redraw requested by restoration.
  await page.evaluate(() => {
    const viewer = window.__boxFixture.viewer;
    const renderer = viewer.three.renderer;
    const render = renderer.render.bind(renderer);
    window.__frameHealth = [];
    viewer.on('draw', ({ error }) => window.__frameHealth.push(error?.message ?? 'ready'));
    renderer.render = () => {
      renderer.render = render;
      throw Error('first frame failed');
    };
    viewer.redraw();
  });
  await page.waitForFunction(() => window.__frameHealth.includes('first frame failed'));
  await page.evaluate(() => {
    const viewer = window.__boxFixture.viewer;
    const renderer = viewer.three.renderer;
    const render = renderer.render.bind(renderer);
    const canvas = document.querySelector('#box-fixture canvas');
    canvas.dispatchEvent(new Event('webglcontextlost', { cancelable: true }));
    renderer.render = () => {
      renderer.render = render;
      throw Error('restored frame failed');
    };
    canvas.dispatchEvent(new Event('webglcontextrestored'));
  });
  await page.waitForFunction(() => window.__frameHealth.includes('restored frame failed'));
  await page.evaluate(() => window.__boxFixture.viewer.redraw());
  await page.waitForFunction(() => window.__frameHealth.at(-1) === 'ready');
  // The hidden fallback wheel comes first; the rendered ViewCube is the second wheel.
  const cube = page.locator('#box-fixture .golf-view-cube').last();
  const referencePath = cube.locator('[data-tool="references"]');
  check(
    (await referencePath.count()) === 1 && (await cube.isVisible()),
    'rendered ViewCube wheel has references after measurement',
  );
  const edgeButton = cube.locator('[data-control="hidden-edges"]');
  await edgeButton.click();
  await edgeButton.click();
  check(
    await page.evaluate(() => {
      const viewer = window.__boxFixture.viewer;
      const point = viewer.screenPosition([-10, 0, 2]);
      const rect = document.querySelector('#box-fixture canvas').getBoundingClientRect();
      return (
        viewer.edgeDisplay === 'wireframe' &&
        viewer
          .pickAt({ clientX: rect.left + point.x, clientY: rect.top + point.y })
          .some((hit) => hit.kind === 'edge')
      );
    }),
    'wireframe keeps CAD edges pickable',
  );
  // A cylinder has curved contours that ordinary CAD edges cannot supply. The view-wide mode
  // must enable those contours even when the part has no borderCurves style.
  check(
    await page.evaluate(async () => {
      const { createViewer } = await import('/dist/cinema.js');
      const { loadGolf } = await import('/dist/internals.js');
      const golf = await loadGolf();
      const stage = document.createElement('div');
      stage.style.cssText = 'position:fixed;top:0;left:0;width:320px;height:240px';
      document.body.append(stage);
      const viewer = createViewer(stage, { kernel: 'worker', preloadKernel: false });
      try {
        await viewer.load(
          golf.export_transfer(
            new golf.Group('root').with_part(golf.Part.cylinder(10, 30)),
            0.1,
            15,
          ),
        );
        viewer.camera.fit();
        const contours = () => {
          const found = [];
          viewer.three.scene.traverse((object) => {
            if (
              object.visible &&
              object.material?.uniforms?.contourRadius?.value > 0 &&
              object.geometry?.instanceCount > 0
            )
              found.push(object);
          });
          return found;
        };
        const drawn = () =>
          new Promise((resolve) => {
            const stop = viewer.on('draw', () => {
              stop();
              resolve();
            });
            viewer.redraw();
          });
        await drawn();
        if (contours().length) return false;
        for (const [theme, color] of [
          ['light', '1a1a1f'],
          ['dark', 'd5dce5'],
        ]) {
          viewer.set({ theme });
          viewer.setEdgeDisplay('wireframe');
          await drawn();
          const lines = contours();
          const edges = [];
          viewer.three.scene.traverse((object) => {
            if (
              object.visible &&
              object.material?.uniforms?.depthOffset &&
              !object.material.uniforms.contourRadius?.value &&
              object.geometry?.instanceCount > 0
            )
              edges.push(object);
          });
          if (
            !edges.length ||
            edges.some((edge) => edge.material.uniforms.color.value.getHexString() !== color) ||
            !lines.length ||
            lines.some(
              (line) =>
                line.material.uniforms.color.value.getHexString() !== color ||
                line.material.defines?.CONTOUR_DEPTH,
            )
          )
            return false;
        }
        viewer.setEdgeDisplay('visible');
        await drawn();
        return contours().length === 0;
      } finally {
        viewer.dispose();
        stage.remove();
      }
    }),
    'wireframe draws unstyled cylinder contours in both themes and restores authored styles',
  );
  await edgeButton.click();
  check(
    await page.evaluate(() => window.__boxFixture.viewer.edgeDisplay === 'visible'),
    'the ViewCube returns to visible edges',
  );
  const modelCanvas = await page.locator('#box-fixture canvas').boundingBox();
  await page.mouse.move(
    modelCanvas.x + modelCanvas.width / 2,
    modelCanvas.y + modelCanvas.height / 2,
  );
  await page.waitForFunction(() => window.__boxFixture.viewer.hovered !== null);
  await page.waitForFunction(() => {
    const viewer = window.__boxFixture.viewer;
    return (
      viewer.hovered && viewer.three.scene.getObjectByName(`hover\u0000${viewer.hovered.model}`)
    );
  });
  check(
    await page.evaluate(() => {
      const scene = window.__boxFixture.viewer.three.scene;
      const overlay = window.__boxFixture.hoverOverlay();
      const edgeOrders = [];
      scene.traverse((object) => {
        // Ordinary edge layers; preview contours draw at the preview order, like the preview edges.
        if (object.material?.uniforms?.depthOffset && object.material.depthTest) {
          edgeOrders.push(object.renderOrder);
        }
      });
      const fills = overlay?.children.filter((child) => child.material.isMeshBasicMaterial);
      const lines = overlay?.children.filter((child) => child.material.isLineMaterial);
      return (
        fills?.length > 0 &&
        lines?.length > 0 &&
        fills.every(
          (fill) =>
            fill.material.depthTest &&
            fill.material.polygonOffset &&
            !fill.material.depthWrite &&
            fill.material.opacity === 0.5,
        ) &&
        lines.every(
          (line) =>
            !line.material.depthTest &&
            line.material.transparent &&
            line.renderOrder > Math.max(...edgeOrders, 0) &&
            line.renderOrder > Math.max(...fills.map((fill) => fill.renderOrder)),
        )
      );
    }),
    'hover fill tests depth with an offset, while its edges draw on top',
  );
  await referencePath.dispatchEvent('click');
  check(
    await page.evaluate(() => window.__boxFixture.viewer.referenceTool.on),
    'ViewCube enables references',
  );
  check(
    await page.evaluate(() => !window.__boxFixture.hoverOverlay()),
    'ViewCube clears the face hover highlight immediately',
  );
  const hints = page.locator('#box-fixture .golf-controls-hint');
  await page.evaluate(() => {
    const hint = window.__boxFixture.viewer.addHint({ keys: 'K', text: 'custom', highlight: true });
    const row = document.querySelector('#box-fixture .golf-controls-hint').lastElementChild;
    if (row.textContent !== 'K: custom' || !row.style.color)
      throw new Error('highlighted hint missing');
    hint.set({ text: 'updated' });
    if (
      document.querySelector('#box-fixture .golf-controls-hint').lastElementChild.textContent !==
      'K: updated'
    )
      throw new Error('hint update missing');
    hint.remove();
  });
  check((await hints.getByText('K: updated').count()) === 0, 'removed page hint disappears');
  check(
    (await hints.getByText('Left click: Place reference', { exact: true }).isVisible()) &&
      (await hints
        .getByText('Point / Axis / Plane: Choose reference', { exact: true })
        .isVisible()),
    'reference choice and placement hints appear',
  );
  check(
    (await page.locator('#box-fixture .golf-reference-panel').count()) === 0,
    'no reference panel',
  );
  const at = (dx = 0) => [
    modelCanvas.x + modelCanvas.width / 2 + dx,
    modelCanvas.y + modelCanvas.height / 2,
  ];
  await page.mouse.move(...at());
  check(
    await page.evaluate(
      () => !!window.__boxFixture.viewer.three.scene.getObjectByName('reference-preview'),
    ),
    'point preview follows the cursor',
  );
  await page.mouse.click(...at());
  await page.keyboard.down('Shift');
  await page.mouse.click(...at(16));
  await page.keyboard.up('Shift');
  check(
    await page.evaluate(() => window.__boxFixture.viewer.references.some((r) => r.kind === 'line')),
    'Shift click chains points',
  );
  const choiceRing = page.locator('#box-fixture .golf-reference-ring');
  const axisButton = choiceRing.getByRole('button', { name: 'Axis', exact: true });
  check(
    (await choiceRing
      .getByRole('button', { name: 'Point', exact: true })
      .getAttribute('aria-pressed')) === 'true',
    'Point is the default choice',
  );
  const axisBox = await axisButton.boundingBox();
  const cubeBox = await cube.boundingBox();
  const toolBox = await cube.getByRole('button', { name: 'References', exact: true }).boundingBox();
  check(
    axisBox.width === toolBox.width && axisBox.height === toolBox.height,
    'reference choices have the same icon button dimensions as the wheel',
  );
  check(
    await page.evaluate(() => {
      const ring = document.querySelector('#box-fixture');
      const tool = ring.querySelector('.golf-view-cube [data-tool=references]');
      const choice = ring.querySelector('.golf-reference-ring [data-reference=axis]');
      const shape = (path) => {
        const match = /M([\d.,-]+) A([\d.]+) \2 0 0 1 ([\d.,-]+) L[\d.,-]+ A([\d.]+) \4/.exec(
          path.getAttribute('d'),
        );
        if (!match) return null;
        const [x, y] = match[1].split(',').map(Number);
        const [endX, endY] = match[3].split(',').map(Number);
        return {
          arc:
            Number(match[2]) * (Math.atan2(endY - 104, endX - 104) - Math.atan2(y - 104, x - 104)),
          thickness: Number(match[2]) - Number(match[4]),
        };
      };
      const a = shape(tool),
        b = shape(choice);
      return a && b && Math.abs(a.arc - b.arc) < 0.01 && a.thickness === b.thickness;
    }),
    'reference ring has the wheel segment arc length and thickness',
  );
  check(
    axisBox.y + axisBox.height / 2 > cubeBox.y + cubeBox.height,
    'Axis receives real hits below the cube',
  );
  await axisButton.click();
  check((await axisButton.getAttribute('aria-pressed')) === 'true', 'Axis is pressed');
  await page.mouse.click(...at(32));
  check(
    await page.evaluate(
      () => window.__boxFixture.viewer.references.filter((r) => r.kind === 'axis').length === 1,
    ),
    'the Axis button places one axis without Alt',
  );
  await page.keyboard.press('Escape'); // Dismiss its larger ring before placing another datum.
  const planeButton = choiceRing.getByRole('button', { name: 'Plane', exact: true });
  await planeButton.focus();
  await page.keyboard.press('Enter');
  check(
    (await planeButton.getAttribute('aria-pressed')) === 'true',
    'keyboard activation chooses Plane',
  );
  await page.keyboard.down('Shift');
  await page.mouse.click(...at(-32));
  await page.keyboard.up('Shift');
  check(
    await page.evaluate(
      () => window.__boxFixture.viewer.references.filter((r) => r.kind === 'plane').length === 1,
    ),
    'the Plane button places one plane, ignoring Shift',
  );
  check(
    await page.evaluate(() => {
      const stage = document.querySelector('#box-fixture');
      const badges = stage.querySelector('.golf-reference-badges').getBoundingClientRect();
      const bottom = Math.max(
        ...[...stage.querySelectorAll('.golf-reference-ring path')].map(
          (p) => p.getBoundingClientRect().bottom,
        ),
      );
      return badges.top >= bottom;
    }),
    'badges are below outer ring hit areas',
  );
  await referencePath.dispatchEvent('click');
  check(await choiceRing.isHidden(), 'closing references hides paths and buttons');
  check(
    await page.evaluate(() => !window.__boxFixture.viewer.referenceTool.on),
    'ViewCube disables references',
  );
  check(
    (await hints.getByText('Point / Axis / Plane: Choose reference', { exact: true }).count()) ===
      0,
    'reference hints close',
  );
  // The section toolbar, panel and reference choices are independent of page-authored controls.
  await referencePath.dispatchEvent('click');
  const sectionButton = cube.getByRole('button', { name: 'Section', exact: true });
  await sectionButton.click();
  check(
    (await page.locator('#box-fixture .golf-section-panel').count()) === 0,
    'Section does not open a panel',
  );
  check(
    await page.evaluate(() => {
      const { viewer } = window.__boxFixture;
      const user = viewer.sections.find((s) => s.name === 'user');
      return (
        user?.options.handle === true &&
        user.options.color === 'part' &&
        !user.options.hatch &&
        !user.options.ghost &&
        user.options.show &&
        viewer.referenceTool.on
      );
    }),
    'user defaults with a part-coloured cap and reference-style handles',
  );
  // A named presentation leaves the user section unchanged.

  check(
    await page.evaluate(async () => {
      const { createPresenter } = await import('/dist/cinema.js');
      const { viewer } = window.__boxFixture;
      const user = viewer.sections.find((s) => s.name === 'user');
      const plane = JSON.stringify(user.plane);
      const presenter = createPresenter(
        viewer,
        {
          model: () => {
            throw Error('unexpected load');
          },
        },
        viewer.models[0],
      );
      await presenter.present(
        { sections: [{ name: 'inspection', plane: [1, 0, 0, 0], handle: true, union: true }] },
        null,
        { skipCamera: true },
      );
      const agent = presenter.sections[0];
      await presenter.present(
        { sections: [{ name: 'inspection', plane: [0, 1, 0, 0], handle: true, union: true }] },
        null,
        { skipCamera: true },
      );
      const updated = presenter.sections[0] === agent && agent.options.handle === true;
      await presenter.present({}, null, { skipCamera: true });
      const removed = presenter.sections.length === 0 && !viewer.sections.includes(agent);
      presenter.dispose();
      return (
        updated && removed && viewer.sections.includes(user) && JSON.stringify(user.plane) === plane
      );
    }),
    'named presentation update and removal preserve the user plane',
  );
  await sectionButton.click();
  check(
    await page.evaluate(() => window.__boxFixture.viewer.userSectionState?.on === false),
    'off state remembers the user section',
  );
  await sectionButton.click();
  check(
    (await sectionButton.getAttribute('aria-pressed')) === 'true',
    'the section button restores the user section without a panel',
  );
  await sectionButton.click();
  await page.evaluate(() => {
    window.__boxFixture.viewer.references.forEach((r) => {
      r.remove();
    });
  });
  await referencePath.dispatchEvent('click');

  // Inspection uses the same selected faces and model highlights as select mode.
  await page.evaluate(() => {
    const { viewer } = window.__boxFixture;
    const hit = viewer.pickAt({ clientX: 200, clientY: 150 }).find((item) => item.kind === 'face');
    if (!hit) throw new Error('fixture has no face at center');
    viewer.select(hit);
  });
  const measureButton = cube.locator('[aria-label="Measure surfaces"]');
  await measureButton.dispatchEvent('click');
  check(
    await hints.getByText('Left click: Measure face', { exact: true }).isVisible(),
    'measure hint replaces selection hint',
  );
  check(
    await page.evaluate(() => {
      const v = window.__boxFixture.viewer;
      return v.measureTool.on && v.selection.length > 0;
    }),
    'measure keeps the selected face',
  );
  check(
    await page.evaluate(() => window.__boxFixture.viewer.activeReference === null),
    'measure dismisses the datum gizmo',
  );
  await page.mouse.click(...at(32));
  check(
    await page.evaluate(() => window.__boxFixture.viewer.selection.length === 2),
    'measure click adds the face to the one already selected, for a pair to measure',
  );
  await page.waitForFunction(
    () =>
      document.querySelector(
        '#box-fixture [aria-label="Surface inspection"] .golf-inspection-content',
      ).children.length > 0,
  );
  check(
    await page.evaluate(() => {
      const stage = document.querySelector('#box-fixture');
      const hint = stage.querySelector('.golf-controls-hint').getBoundingClientRect();
      const panel = stage
        .querySelector('[aria-label="Surface inspection"]')
        .getBoundingClientRect();
      return hint.right <= panel.left || hint.bottom <= panel.top;
    }),
    'inspection panel does not cover the controls hint',
  );
  const screenshots = process.env.TOOLS_UI_SCREENSHOTS;
  if (screenshots) {
    await mkdir(screenshots, { recursive: true });
    await page
      .locator('#box-fixture')
      .screenshot({ path: join(screenshots, 'tools-ui-measure.png') });
  }
  await referencePath.dispatchEvent('click');
  check(
    await page.evaluate(
      () =>
        !window.__boxFixture.viewer.measureTool.on && window.__boxFixture.viewer.referenceTool.on,
    ),
    'reference disables measure',
  );
  if (screenshots)
    await page
      .locator('#box-fixture')
      .screenshot({ path: join(screenshots, 'tools-ui-badges.png') });
  check(
    await page.evaluate(
      () => document.querySelector('#box-fixture .golf-reference-badges').hidden === false,
    ),
    'badges return when measure closes',
  );
  check(
    (await measureButton.getAttribute('aria-pressed')) === 'false',
    'measure button is released',
  );
  check(
    (await cube.locator('[aria-label="References"]').getAttribute('aria-pressed')) === 'true',
    'reference button is pressed',
  );
  await referencePath.dispatchEvent('click');
  await measureButton.dispatchEvent('click');
  check(
    await page.evaluate(() => {
      const stage = document.querySelector('#box-fixture');
      const badges = stage.querySelector('.golf-reference-badges').getBoundingClientRect();
      const panel = stage
        .querySelector('[aria-label="Surface inspection"]')
        .getBoundingClientRect();
      return (
        panel.width > 0 &&
        (badges.width === 0 ||
          badges.right <= panel.left ||
          panel.right <= badges.left ||
          badges.bottom <= panel.top ||
          panel.bottom <= badges.top)
      );
    }),
    'badges do not overlap the inspection panel',
  );
  await measureButton.dispatchEvent('click');
  await page.evaluate(() => {
    window.__boxFixture.viewer.references.forEach((r) => {
      r.remove();
    });
  });
  const fixture = await page.locator('#box-fixture canvas').boundingBox();
  const dragFixture = async () => {
    await page.mouse.move(fixture.x + 1, fixture.y + 1);
    await page.mouse.down();
    await page.mouse.move(fixture.x + fixture.width - 1, fixture.y + fixture.height - 1, {
      steps: 5,
    });
    await page.mouse.up();
  };
  await page.mouse.move(fixture.x + 1, fixture.y + 1);
  await page.mouse.down();
  await page.mouse.move(fixture.x + fixture.width - 1, fixture.y + fixture.height - 1);
  await page.waitForFunction(() => {
    const scene = window.__boxFixture.viewer.three.scene;
    const overlay = scene.getObjectByName('box-preview');
    return overlay?.children.length > 0;
  });
  const previewLines = () =>
    page.evaluate(
      () =>
        window.__boxFixture.viewer.three.scene
          .getObjectByName('box-preview')
          ?.children.reduce((sum, child) => sum + (child.geometry?.instanceCount ?? 0), 0) ?? 0,
    );
  const visibleLines = await previewLines();
  check(
    (await page.locator('#box-fixture .golf-controls-hint').innerText()).trim().split('\n')[0] ===
      'Shift: Add to selection',
    'the hint lists the box selection keys while the box is drawn',
  );
  await page.keyboard.down('Alt');
  await page.waitForFunction((before) => {
    const overlay = window.__boxFixture.viewer.three.scene.getObjectByName('box-preview');
    return (
      overlay?.children.reduce((sum, child) => sum + (child.geometry?.instanceCount ?? 0), 0) >
      before
    );
  }, visibleLines);
  await page.keyboard.up('Alt');
  await page.waitForFunction((before) => {
    const overlay = window.__boxFixture.viewer.three.scene.getObjectByName('box-preview');
    return (
      overlay?.children.reduce((sum, child) => sum + (child.geometry?.instanceCount ?? 0), 0) ===
      before
    );
  }, visibleLines);
  check(
    await page.evaluate(() => {
      const scene = window.__boxFixture.viewer.three.scene;
      const overlay = scene.getObjectByName('box-preview');
      const edgeOrders = [];
      scene.traverse((object) => {
        // Ordinary edge layers; preview contours draw at the preview order, like the preview edges.
        if (object.material?.uniforms?.depthOffset && object.material.depthTest) {
          edgeOrders.push(object.renderOrder);
        }
      });
      return (
        overlay?.children.length > 0 &&
        overlay.children.every(
          (line) =>
            !line.material.depthTest &&
            line.material.transparent &&
            line.renderOrder > Math.max(...edgeOrders, 0),
        )
      );
    }),
    'box preview edges draw without a depth test',
  );
  await page.mouse.up();
  check(
    (await page.locator('#box-fixture .golf-controls-hint').innerText()).includes(
      'Left click: Select face',
    ),
    'the hint returns to the controls when the box ends',
  );
  check(
    await page.evaluate(
      () => !window.__boxFixture.viewer.three.scene.getObjectByName('box-preview'),
    ),
    'box preview is removed on release',
  );
  check(
    await page.evaluate(() => {
      const { viewer, large, small, largeTop, smallTop } = window.__boxFixture;
      return (
        viewer.selection.length === 2 &&
        viewer.selection.some(
          (s) => s.instance.path === large.path && s.ids.length === 1 && s.ids[0] === largeTop,
        ) &&
        viewer.selection.some(
          (s) => s.instance.path === small.path && s.ids.length === 1 && s.ids[0] === smallTop,
        )
      );
    }),
    'the ID pass selects exactly the two visible top faces, including the large face around the small one',
  );
  check((await page.locator('#box-fixture .golf-xray-select').count()) === 0, 'no x-ray button');
  await page.evaluate(() => {
    window.__boxFixture.viewer.xraySelect = true;
  });
  await dragFixture();
  check(
    await page.evaluate(() => {
      const { viewer, large, largeBottom } = window.__boxFixture;
      return viewer.selection.some(
        (s) => s.instance.path === large.path && s.ids.includes(largeBottom),
      );
    }),
    'x-ray box selects the hidden back face',
  );
  await page.evaluate(() => {
    window.__boxFixture.viewer.xraySelect = false;
  });
  await dragFixture();
  check(
    await page.evaluate(() => {
      const { viewer, largeBottom } = window.__boxFixture;
      return viewer.selection.every((s) => !s.ids.includes(largeBottom));
    }),
    'the same box does not select the hidden back face with x-ray off',
  );
  check(
    (await page.locator('#box-fixture .golf-inclusive-select').count()) === 0,
    'no inclusive button',
  );
  const crossFixture = async () => {
    const x = fixture.x + fixture.width / 2;
    const y = fixture.y + fixture.height / 2;
    await page.mouse.move(x - 4, y - 4);
    await page.mouse.down();
    await page.mouse.move(x + 4, y + 4);
    await page.mouse.up();
  };
  await crossFixture();
  check(
    await page.evaluate(() => window.__boxFixture.viewer.selection.length === 0),
    'contained box does not select a face it only crosses',
  );
  await page.evaluate(() => {
    window.__boxFixture.viewer.inclusiveSelect = true;
  });
  await crossFixture();
  check(
    await page.evaluate(() => {
      const { viewer, small, smallTop } = window.__boxFixture;
      return viewer.selection.some(
        (s) => s.instance.path === small.path && s.ids.includes(smallTop),
      );
    }),
    'inclusive box selects a face it crosses without enclosing it',
  );
  await page.evaluate(() => {
    window.__boxFixture.viewer.inclusiveSelect = false;
  });
  await dragFixture();
  check(
    await page.evaluate(() => {
      const scene = window.__boxFixture.viewer.three.scene;
      const meshes = [];
      scene.traverse((object) => {
        if (
          object.material?.uniforms?.depthOffset &&
          !object.material.uniforms.contourRadius?.value
        )
          meshes.push(object);
      });
      const coloured = meshes.filter((mesh) => mesh.renderOrder === 3);
      const segments = (mesh) => {
        const start = mesh.geometry.getAttribute('instanceStart');
        const end = mesh.geometry.getAttribute('instanceEnd');
        return Array.from({ length: mesh.geometry.instanceCount }, (_, i) =>
          [start.getX(i), start.getY(i), start.getZ(i), end.getX(i), end.getY(i), end.getZ(i)].join(
            ',',
          ),
        );
      };
      return (
        coloured.length > 0 &&
        coloured.every((highlight) => {
          const plain = meshes.filter(
            (mesh) =>
              mesh !== highlight && mesh.renderOrder < 3 && mesh.matrix.equals(highlight.matrix),
          );
          return (
            plain.length === 2 &&
            plain[0].geometry === plain[1].geometry &&
            segments(highlight).every((segment) =>
              plain.every((mesh) => !segments(mesh).includes(segment)),
            )
          );
        })
      );
    }),
    'selected edges replace the normal and hidden edges of their instance',
  );
  await page.evaluate(() => window.__boxFixture.viewer.setSection([0, 0, 1, 2]));
  await dragFixture();
  check(
    await page.evaluate(() => {
      const { viewer, small, smallTop } = window.__boxFixture;
      return (
        viewer.selection.length === 1 &&
        viewer.selection[0].instance.path === small.path &&
        viewer.selection[0].ids.length === 1 &&
        viewer.selection[0].ids[0] === smallTop
      );
    }),
    'the section cuts away the large top face before the ID pass',
  );
  // The cap over the retained bottom face must hide its ID; the small box is cut away.
  await page.evaluate(() => {
    const viewer = window.__boxFixture.viewer;
    viewer.setSection(null);
    viewer.addSection({ plane: [0, 0, -1, 0] });
  });
  await dragFixture();
  check(
    await page.evaluate(() => {
      return window.__boxFixture.viewer.selection.length === 0;
    }),
    'an opaque section cap hides the retained bottom face from the ID pass',
  );
  // Two uses of one part of two cubes, each drawing one. A box picks only faces a use draws, also
  // after one use's cube is replaced and the other's choice is emptied.
  await page.evaluate(async () => {
    const { createViewer } = await import('/dist/cinema.js');
    const stage = document.createElement('div');
    stage.id = 'subsets-fixture';
    stage.style.cssText = 'position:fixed;top:0;left:0;width:400px;height:300px;z-index:101';
    document.body.append(stage);
    const viewer = createViewer(stage, {
      kernel: 'worker',
      preloadKernel: false,
      assemblyTree: false,
    });
    const file = async (name) => new Uint8Array(await (await fetch(`/${name}.golf`)).arrayBuffer());
    const model = await viewer.load(await file('subsets'));
    viewer.camera.setView('top');
    viewer.camera.fit();
    window.__subsets = { viewer, model, file };
  });
  const subsetsCanvas = await page.locator('#subsets-fixture canvas').boundingBox();
  /** The faces each use draws and those a box over the whole stage picks, by instance path. */
  const boxPicks = async (xray) => {
    await page.evaluate((on) => {
      window.__subsets.viewer.xraySelect = on;
    }, xray);
    await page.mouse.move(subsetsCanvas.x + 1, subsetsCanvas.y + 1);
    await page.mouse.down();
    await page.mouse.move(
      subsetsCanvas.x + subsetsCanvas.width - 1,
      subsetsCanvas.y + subsetsCanvas.height - 1,
      { steps: 5 },
    );
    await page.mouse.up();
    return page.evaluate(() => {
      const { viewer, model } = window.__subsets;
      const shown = {};
      model.traverse((node) => {
        if ('faceIds' in node && node.faceIds.length > 0)
          shown[node.path] = [...node.faceIds].sort();
      });
      const picked = {};
      for (const { instance, ids } of viewer.selection)
        picked[instance.path] = [...(picked[instance.path] ?? []), ...ids].sort();
      return { shown, picked };
    });
  };
  for (const [change, uses] of [
    [null, 2],
    ['subsets-replaced', 2],
    ['subsets-emptied', 1],
  ]) {
    if (change)
      await page.evaluate(async (name) => {
        const { model, file } = window.__subsets;
        await model.applyChange(await file(name));
      }, change);
    const visible = await boxPicks(false);
    check(
      Object.keys(visible.shown).length === uses &&
        Object.keys(visible.shown).every((path) => visible.picked[path]?.length > 0) &&
        Object.entries(visible.picked).every(([path, ids]) =>
          ids.every((id) => visible.shown[path]?.includes(id)),
        ),
      `after ${change ?? 'loading'} the box picks only faces the uses draw: ${JSON.stringify(visible)}`,
    );
    const through = await boxPicks(true);
    check(
      JSON.stringify(through.picked) === JSON.stringify(through.shown),
      `after ${change ?? 'loading'} the x-ray box picks every face the uses draw: ${JSON.stringify(through)}`,
    );
  }
  await page.evaluate(() => {
    window.__subsets.viewer.dispose();
    document.querySelector('#subsets-fixture').remove();
    delete window.__subsets;
  });
  // Orbit for 60 frames with selection highlighting disabled and enabled.
  const orbitTimes = await page.evaluate(async () => {
    const { viewer } = window.__boxFixture;
    const canvas = document.querySelector('#box-fixture canvas');
    const bounds = canvas.getBoundingClientRect();
    const centreX = bounds.left + bounds.width / 2;
    const centreY = bounds.top + bounds.height / 2;
    const pointer = (type, x, buttons, button) =>
      canvas.dispatchEvent(
        new PointerEvent(type, {
          bubbles: true,
          pointerType: 'mouse',
          pointerId: 1,
          clientX: x,
          clientY: centreY,
          buttons,
          button,
        }),
      );
    const frame = () => new Promise((resolve) => requestAnimationFrame(resolve));
    const run = async (selectOnClick) => {
      viewer.set({ selectOnClick });
      pointer('pointermove', centreX, 0, -1);
      await frame();
      const button = 2;
      const buttons = 2;
      pointer('pointerdown', centreX, buttons, button);
      const times = [];
      let previous = await frame();
      for (let i = 0; i < 60; i++) {
        pointer('pointermove', centreX + 10 * Math.sin(i / 10), buttons, -1);
        const now = await frame();
        times.push(now - previous);
        previous = now;
      }
      pointer('pointerup', centreX, 0, button);
      if (window.__boxFixture.hoverOverlay()) throw Error('orbit left a face hover highlight');
      return times.sort((a, b) => a - b)[30];
    };
    const off = await run(false);
    const on = await run(true);
    return { off, on };
  });
  check(
    orbitTimes.on <= orbitTimes.off * 1.5 || orbitTimes.on - orbitTimes.off <= 5,
    `hover raised the 60-frame orbit median more than 50% and 5 ms: ${JSON.stringify(orbitTimes)}`,
  );
  // Edit datums over the translated small instance with real canvas pointer events.
  await page.evaluate(async () => {
    const { Vec3 } = await import('/dist/cinema.js');
    const { viewer } = window.__boxFixture;
    viewer.setSection(null);
    viewer.camera.setView('iso');
    const plane = viewer.addReference({
      kind: 'plane',
      model: viewer.models[0].name,
      group: 'orange',
      origin: new Vec3(-5, 0, 12),
      normal: new Vec3(0, 0, 1),
    });
    const axis = viewer.addReference({
      kind: 'axis',
      model: viewer.models[0].name,
      group: 'orange',
      anchor: new Vec3(0, -6, 12),
      direction: new Vec3(0, 0, 1),
    });
    window.__datums = { plane: plane.name, axis: axis.name };
  });
  const datum = (name) =>
    page.evaluate((name) => {
      const { viewer } = window.__boxFixture;
      const r = viewer.references.find((item) => item.name === window.__datums[name]);
      return {
        origin: [...(r.options.origin ?? r.options.anchor)],
        normal: [...(r.options.normal ?? r.options.direction)],
      };
    }, name);
  const screen = (point) =>
    page.evaluate((point) => {
      const { viewer } = window.__boxFixture;
      const p = viewer.screenPosition(point);
      const rect = document.querySelector('#box-fixture canvas').getBoundingClientRect();
      return { x: rect.left + p.x, y: rect.top + p.y };
    }, point);
  const selectDatum = async (name) => {
    await page.keyboard.press('Escape'); // The previous datum's large handles must not take the click.
    const { origin, normal } = await datum(name);
    const p = await screen(origin.map((v, i) => v + normal[i] * 0.6));
    await page.mouse.click(p.x, p.y);
    check(
      await page.evaluate(
        (name) => window.__boxFixture.viewer.activeReference === window.__datums[name],
        name,
      ),
      `${name} can be selected at ${JSON.stringify(p)}`,
    );
    await page.evaluate(
      () => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))),
    );
    return { origin, normal };
  };
  const dragDatum = async (from, to, label, name, field) => {
    const before = await page.evaluate(() => ({
      camera: window.__boxFixture.viewer.camera.toJSON(),
      selection: window.__boxFixture.viewer.selection.map((s) => [s.instance.path, ...s.ids]),
    }));
    let changes = 0;
    await page.evaluate(() => {
      window.__datumChanges = 0;
      window.__stopDatum = window.__boxFixture.viewer.on(
        'referencechange',
        () => window.__datumChanges++,
      );
    });
    await page.mouse.move(from.x, from.y);
    await page.mouse.down();
    await page.mouse.move(to.x, to.y, { steps: 8 });
    await page.mouse.up();
    changes = await page.evaluate(() => {
      window.__stopDatum();
      return window.__datumChanges;
    });
    const after = await datum(name);
    check(
      changes === 1,
      `${label} updates the store once, got ${changes}; pointer ${JSON.stringify({ from, to, beforeDatum, after })}`,
    );
    check(
      Math.hypot(...after[field].map((v, i) => v - beforeDatum[field][i])) > 0.01,
      `${label} changes ${field}: ${JSON.stringify(after)}`,
    );
    check(
      await page.evaluate(({ camera, selection }) => {
        const viewer = window.__boxFixture.viewer;
        return (
          JSON.stringify(viewer.camera.toJSON()) === JSON.stringify(camera) &&
          JSON.stringify(viewer.selection.map((s) => [s.instance.path, ...s.ids])) ===
            JSON.stringify(selection) &&
          !document.querySelector('#box-fixture .golf-selection-box')
        );
      }, before),
      `${label} does not orbit or select`,
    );
    return after;
  };
  await page.evaluate(() => {
    const port = window.__boxFixture.viewer.port;
    const original = port.setOverlay.bind(port);
    window.__datumDrawing = null;
    port.setOverlay = (name, shapes) => {
      if (name === 'references') window.__datumDrawing = structuredClone(shapes);
      return original(name, shapes);
    };
  });
  let beforeDatum = await selectDatum('plane');
  // Hovering either depth pass takes the pointer away from the placement preview.
  await page.evaluate(() => {
    const { viewer } = window.__boxFixture;
    const renderer = viewer.three.renderer;
    const original = renderer.render.bind(renderer);
    window.__handleRings = [];
    renderer.render = (scene, camera) => {
      const rings = [];
      scene.traverse((object) => {
        if (object.userData.axis && object.geometry?.type === 'TorusGeometry' && object.visible)
          rings.push({ axis: object.userData.axis, color: object.material.color.getHex() });
      });
      if (rings.length) window.__handleRings = rings;
      return original(scene, camera);
    };
    window.__restoreHandleRender = () => {
      renderer.render = original;
    };
    viewer.referenceTool.on = true;
  });
  let previewPoint;
  for (const dx of [0, -25, 25, -45, 45]) {
    const [x, y] = at(dx);
    await page.mouse.move(x, y);
    if (
      await page.evaluate(
        () => !!window.__boxFixture.viewer.three.scene.getObjectByName('reference-preview'),
      )
    ) {
      previewPoint = { x, y };
      break;
    }
  }
  check(!!previewPoint, 'a model point outside the gizmo shows the placement preview');
  const centrePlane = await screen(beforeDatum.origin);
  await page.mouse.move(centrePlane.x + 48, centrePlane.y);
  await page.waitForFunction(() => window.__handleRings.some((ring) => ring.color === 0xffff00));
  check(
    await page.evaluate(
      () =>
        window.__handleRings.length === 4 &&
        window.__handleRings.filter((ring) => ring.color === 0xffff00).length === 2 &&
        !window.__boxFixture.viewer.three.scene.getObjectByName('reference-preview'),
    ),
    'two effective rings draw; both passes highlight and the placement preview hides on hover',
  );
  await page.mouse.move(previewPoint.x, previewPoint.y);
  await page.waitForFunction(
    () => !!window.__boxFixture.viewer.three.scene.getObjectByName('reference-preview'),
  );
  check(
    await page.evaluate(() => window.__handleRings.every((ring) => ring.color !== 0xffff00)),
    'leaving a ring restores its colour and the placement preview',
  );
  const arrowPoint = await screen(beforeDatum.origin.map((v, i) => v + beforeDatum.normal[i] * 2));
  await page.mouse.move(arrowPoint.x, arrowPoint.y);
  check(
    await page.evaluate(
      () => !window.__boxFixture.viewer.three.scene.getObjectByName('reference-preview'),
    ),
    'hovering the plane normal arrow hides the placement preview',
  );
  await page.evaluate(() => {
    window.__boxFixture.viewer.referenceTool.on = false;
  });
  const screenshotDir = fileURLToPath(
    new URL('../../../../buck-out/gizmo-screenshots/', import.meta.url),
  );
  mkdirSync(screenshotDir, { recursive: true });
  await page.locator('#box-fixture').screenshot({ path: `${screenshotDir}/rings-front.png` });
  const worldStep = await page.evaluate(() => window.__boxFixture.viewer.camera.height / 8);
  let start = await screen(beforeDatum.origin.map((v, i) => v + beforeDatum.normal[i] * worldStep));
  let end = await screen(
    beforeDatum.origin.map((v, i) => v + beforeDatum.normal[i] * worldStep * 2),
  );
  const translated = await dragDatum(start, end, 'plane translation', 'plane', 'origin');
  check(
    Math.abs(translated.origin[0] - beforeDatum.origin[0]) < 1e-5 &&
      Math.abs(translated.origin[1] - beforeDatum.origin[1]) < 1e-5 &&
      Math.abs(translated.origin[2] - beforeDatum.origin[2]) > 1,
    'plane translation follows only its normal',
  );
  beforeDatum = await datum('plane');
  start = { x: (await screen(beforeDatum.origin)).x + 48, y: (await screen(beforeDatum.origin)).y };
  end = { x: start.x, y: start.y + 35 };
  const beforeDrawing = await page.evaluate(() => JSON.stringify(window.__datumDrawing));
  await page.evaluate(() => {
    window.__datumChanges = 0;
    window.__stopDatum = window.__boxFixture.viewer.on(
      'referencechange',
      () => window.__datumChanges++,
    );
  });
  await page.mouse.move(start.x, start.y);
  await page.mouse.down();
  await page.mouse.move(end.x, end.y, { steps: 8 });
  check(
    await page.evaluate(
      (previous) =>
        JSON.stringify(window.__datumDrawing) !== previous && window.__datumChanges === 0,
      beforeDrawing,
    ),
    'plane drawing changes during drag without a store notification',
  );
  check(
    (await datum('plane')).normal.every((v, i) => v === beforeDatum.normal[i]),
    'store stays unchanged during the drag',
  );
  await page.mouse.up();
  check(
    await page.evaluate(() => {
      window.__stopDatum();
      return window.__datumChanges === 1;
    }),
    'release commits one store revision',
  );
  const rotatedPlane = await datum('plane');
  check(
    Math.hypot(...rotatedPlane.normal.map((v, i) => v - beforeDatum.normal[i])) > 0.01,
    'plane rotation commits on release',
  );
  check(
    Math.hypot(...rotatedPlane.origin.map((v, i) => v - beforeDatum.origin[i])) < 1e-5,
    `plane rotation keeps its origin: ${JSON.stringify({ beforeDatum, rotatedPlane, start, end })}`,
  );
  beforeDatum = await selectDatum('axis');
  check(
    await page.evaluate(
      () =>
        window.__handleRings.length === 4 &&
        window.__handleRings.every((ring) => ring.axis === 'X' || ring.axis === 'Y'),
    ),
    'the axis also has exactly two effective rings in both depth passes',
  );
  await page.evaluate(() => window.__restoreHandleRender());
  start = { x: (await screen(beforeDatum.origin)).x + 48, y: (await screen(beforeDatum.origin)).y };
  end = { x: start.x, y: start.y + 35 };
  const drawingBeforeCancel = await page.evaluate(() => JSON.stringify(window.__datumDrawing));
  await page.mouse.move(start.x, start.y);
  await page.mouse.down();
  await page.mouse.move(end.x, end.y, { steps: 8 });
  check(
    await page.evaluate(
      (previous) => JSON.stringify(window.__datumDrawing) !== previous,
      drawingBeforeCancel,
    ),
    'axis drawing previews its rotation',
  );
  await page.keyboard.press('Escape');
  await page.mouse.up();
  check(
    await page.evaluate(
      (previous) => JSON.stringify(window.__datumDrawing) === previous,
      drawingBeforeCancel,
    ),
    'Escape restores the original datum drawing',
  );
  check(
    (await datum('axis')).normal.every((v, i) => v === beforeDatum.normal[i]),
    'Escape does not write the reference store',
  );
  const rotatedAxis = await dragDatum(start, end, 'axis rotation', 'axis', 'normal');
  check(
    rotatedAxis.origin.every((v, i) => v === beforeDatum.origin[i]),
    'axis rotation keeps its anchor',
  );
  await page.keyboard.press('Escape');
  check(
    await page.evaluate(() => window.__boxFixture.viewer.activeReference === null),
    'Escape dismisses the gizmo',
  );
  await selectDatum('axis');
  await page.mouse.click(fixture.x + fixture.width - 6, fixture.y + fixture.height - 6);
  check(
    await page.evaluate(() => window.__boxFixture.viewer.activeReference === null),
    'clicking away dismisses the gizmo',
  );
  await page.evaluate(() => {
    const camera = window.__boxFixture.viewer.camera;
    camera.projection = 'perspective';
    camera.height *= 0.85;
  });
  beforeDatum = await selectDatum('axis');
  start = { x: (await screen(beforeDatum.origin)).x + 48, y: (await screen(beforeDatum.origin)).y };
  end = { x: start.x, y: start.y + 35 };
  await dragDatum(start, end, 'perspective axis rotation after zoom', 'axis', 'normal');
  // Observe the rendered overlay scene: it is separate from viewer.three.scene.
  await page.evaluate(() => {
    const renderer = window.__boxFixture.viewer.three.renderer;
    const render = renderer.render.bind(renderer);
    window.__tickDrawn = false;
    renderer.render = (scene, camera) => {
      if (scene !== window.__boxFixture.viewer.three.scene) {
        window.__ticksPresent = !!scene.getObjectByName('reference-rotation-ticks');
        if (window.__ticksPresent) window.__tickDrawn = true;
      }
      return render(scene, camera);
    };
    window.__restoreRender = () => {
      renderer.render = render;
    };
  });
  beforeDatum = await datum('axis');
  start = { x: (await screen(beforeDatum.origin)).x + 48, y: (await screen(beforeDatum.origin)).y };
  end = { x: start.x, y: start.y + 65 };
  await page.mouse.move(start.x, start.y);
  await page.mouse.down();
  await page.keyboard.down('Control');
  await page.waitForFunction(() => window.__tickDrawn);
  await page.keyboard.up('Control');
  await page.waitForFunction(() => window.__ticksPresent === false);
  await page.evaluate(() => {
    window.__tickDrawn = false;
  });
  await page.keyboard.down('Control');
  await page.waitForFunction(() => window.__tickDrawn);
  await page.mouse.move(end.x, end.y, { steps: 8 });
  await page.mouse.up();
  await page.keyboard.up('Control');
  const snapped = await datum('axis');
  const dot = snapped.normal.reduce((sum, value, i) => sum + value * beforeDatum.normal[i], 0);
  const angle = Math.acos(Math.max(-1, Math.min(1, dot)));
  check(
    angle > 0.2 && Math.abs(angle / (Math.PI / 12) - Math.round(angle / (Math.PI / 12))) < 1e-4,
    `Ctrl commits a 15 degree rotation from the start: ${angle}`,
  );
  check(
    await page.evaluate(() => {
      return window.__ticksPresent === false;
    }),
    'rotation ticks disappear after the drag',
  );
  await page.evaluate(() => window.__restoreRender());
  check(
    await page.evaluate(async () => {
      const { record } = await import('/selection.js');
      const viewer = window.__boxFixture.viewer;
      const feed = { host: 'artifact', state: { generation: 'fixture' } };
      const presenter = {
        version: 1,
        identify: (model) => ({ artifact: model.name, fingerprint: 'fixture' }),
        current: () => 'fixture',
      };
      const shared = record(viewer, feed, presenter);
      const refs = shared?.groups.flatMap((group) => group.references) ?? [];
      const owner = viewer.references[0]?.model;
      if (!owner) return false;
      const owned = viewer.references.filter((item) => item.model.tokenValue === owner.tokenValue);
      const before = owned.filter((item) => refs.some((entry) => entry.name === item.name)).length;
      owner.hidden = true;
      const hidden = record(viewer, feed, presenter);
      owner.hidden = false;
      const restored = record(viewer, feed, presenter);
      const hiddenNames =
        hidden?.groups.flatMap((group) => group.references.map((item) => item.name)) ?? [];
      const restoredNames =
        restored?.groups.flatMap((group) => group.references.map((item) => item.name)) ?? [];
      if (
        !before ||
        owned.some((item) => hiddenNames.includes(item.name)) ||
        owned.some((item) => !restoredNames.includes(item.name))
      )
        return false;
      return viewer.references.every((item) => {
        const entry = refs.find((ref) => ref.name === item.name);
        return (
          entry &&
          JSON.stringify(entry.normal ?? entry.direction) ===
            JSON.stringify(item.options.normal ?? item.options.direction) &&
          JSON.stringify(entry.origin ?? entry.anchor) ===
            JSON.stringify(item.options.origin ?? item.options.anchor)
        );
      });
    }),
    'the shared selection record contains the edited plane and axis',
  );
  // The ring geometry is a full torus in both passes, including the half nearer the camera.
  // The second pass is tested against the model's depth instead of hiding that half.
  await page.evaluate(async () => {
    const { Vec3 } = await import('/dist/cinema.js');
    const { viewer } = window.__boxFixture;
    const behind = viewer.addReference({
      kind: 'plane',
      group: 'orange',
      model: viewer.models[0].name,
      origin: new Vec3(0, 0, 0),
      normal: new Vec3(0, 0, 1),
    });
    window.__behindDatum = behind.name;
    const render = viewer.three.renderer.render.bind(viewer.three.renderer);
    window.__ringPasses = null;
    window.__arrowPasses = [];
    viewer.three.renderer.render = (scene, camera) => {
      const rings = [];
      const arrows = [];
      scene.traverse((object) => {
        if (object.userData.axis && object.geometry?.type === 'TorusGeometry') rings.push(object);
        if (
          object.type === 'Mesh' &&
          object.geometry?.type !== 'TorusGeometry' &&
          object.material?.isMeshBasicMaterial &&
          object.visible &&
          object.parent?.visible
        )
          arrows.push({ depth: object.material.depthFunc, opacity: object.material.opacity });
      });
      if (rings.length === 4) {
        if (arrows.length) window.__arrowPasses.push(arrows);
        window.__ringPasses = rings.map((ring) => ({
          axis: ring.userData.axis,
          depth: ring.material.depthFunc,
          opacity: ring.material.opacity,
          vertices: ring.geometry.getAttribute('position').count,
          position: ring.getWorldPosition(camera.position.clone()).toArray(),
        }));
      }
      return render(scene, camera);
    };
    viewer.redraw();
  });
  await page.waitForFunction(() => window.__ringPasses?.length === 4);
  check(
    await page.evaluate(() => {
      const rings = window.__ringPasses;
      return ['X', 'Y'].every(
        (axis, i) =>
          rings[i * 2].axis === axis &&
          rings[i * 2 + 1].axis === axis &&
          rings[i * 2].vertices > 500 &&
          rings[i * 2 + 1].vertices === rings[i * 2].vertices &&
          rings[i * 2].depth === 3 &&
          rings[i * 2 + 1].depth === 6 &&
          rings[i * 2].opacity === 1 &&
          rings[i * 2 + 1].opacity === 0.3,
      );
    }),
    `both halves of each full circle draw solid or faint against model depth: ${JSON.stringify(await page.evaluate(() => window.__ringPasses))}`,
  );
  check(
    await page.evaluate(
      () =>
        window.__arrowPasses.some((pass) =>
          pass.some((arrow) => arrow.depth === 3 && arrow.opacity === 1),
        ) &&
        window.__arrowPasses.some((pass) =>
          pass.some((arrow) => arrow.depth === 6 && arrow.opacity === 0.3),
        ),
    ),
    'normal arrow also has solid and faint passes',
  );
  await page.locator('#box-fixture').screenshot({ path: `${screenshotDir}/rings-covered.png` });
  const coveredCentre = await screen([0, 0, 0]);
  await page.evaluate(() => {
    window.__coveredChanges = 0;
    window.__stopCovered = window.__boxFixture.viewer.on(
      'referencechange',
      () => window.__coveredChanges++,
    );
  });
  await page.mouse.move(coveredCentre.x + 48, coveredCentre.y);
  await page.mouse.down();
  await page.mouse.move(coveredCentre.x + 48, coveredCentre.y + 30, { steps: 8 });
  await page.mouse.up();
  check(
    await page.evaluate(() => {
      window.__stopCovered();
      return window.__coveredChanges === 1;
    }),
    'a ring covered by the model can be dragged',
  );
  // The square at z=0 crosses the right edge of the large box. Its inside pixels are
  // covered by the box's top face, while the pixels beyond x=10 are in front of the background.
  const planePixels = await page.evaluate(async () => {
    const { Vec3 } = await import('/dist/cinema.js');
    const { viewer } = window.__boxFixture;
    viewer.references.forEach((r) => {
      r.remove();
    });
    for (const section of viewer.sections) section.remove();
    viewer.camera.setView('top');
    viewer.camera.fit();
    const positions = [
      [7, 0, 0],
      [11, 0, 0],
    ];
    const sample = async () => {
      const blob = await viewer.capture({ width: 400, height: 300, dpr: 1 });
      const image = await createImageBitmap(blob);
      const canvas = document.createElement('canvas');
      canvas.width = image.width;
      canvas.height = image.height;
      const context = canvas.getContext('2d');
      context.drawImage(image, 0, 0);
      const colors = positions.map((point) => {
        const p = viewer.screenPosition(point);
        return [...context.getImageData(Math.round(p.x), Math.round(p.y), 1, 1).data].slice(0, 3);
      });
      image.close();
      return colors;
    };
    const before = await sample();
    const plane = viewer.addReference({
      kind: 'plane',
      model: viewer.models[0].name,
      group: 'orange',
      origin: new Vec3(9, 0, 0),
      normal: new Vec3(0, 0, 1),
    });
    const after = await sample();
    const difference = before.map((color, i) =>
      color.reduce((sum, channel, j) => sum + Math.abs(channel - after[i][j]), 0),
    );
    return { before, after, difference, name: plane.name };
  });
  check(
    planePixels.difference[0] > 3 && planePixels.difference[1] > planePixels.difference[0] * 1.6,
    `covered plane is faint; outside plane is strong, and the box remains visible: ${JSON.stringify(planePixels)}`,
  );
  await page.locator('#box-fixture').screenshot({ path: `${screenshotDir}/plane-crossing.png` });
  const outside = await screen([16, 0, 0]);
  await page.mouse.click(outside.x, outside.y);
  const covered = await screen([7, 0, 0]);
  await page.mouse.click(covered.x, covered.y);
  check(
    (await page.evaluate(() => window.__boxFixture.viewer.activeReference)) === planePixels.name,
    'clicking the covered part of a plane still picks it',
  );
  // A point inside the large box shows faintly through its top face; one beside the box and one
  // lying on the top face show at full strength.
  const pointPixels = await page.evaluate(async (plane) => {
    const { Vec3 } = await import('/dist/cinema.js');
    const { viewer } = window.__boxFixture;
    viewer.references.find((r) => r.name === plane)?.remove();
    const positions = [
      [7, 0, 0],
      [13, 0, 0],
      [7, 4, 1],
    ];
    const sample = async () => {
      const blob = await viewer.capture({ width: 400, height: 300, dpr: 1 });
      const image = await createImageBitmap(blob);
      const canvas = document.createElement('canvas');
      canvas.width = image.width;
      canvas.height = image.height;
      const context = canvas.getContext('2d');
      context.drawImage(image, 0, 0);
      const colors = positions.map((point) => {
        const p = viewer.screenPosition(point);
        return [...context.getImageData(Math.round(p.x), Math.round(p.y), 1, 1).data].slice(0, 3);
      });
      image.close();
      return colors;
    };
    const before = await sample();
    const added = positions.map((at) =>
      viewer.addReference({
        kind: 'point',
        model: viewer.models[0].name,
        group: 'orange',
        at: new Vec3(...at),
      }),
    );
    const after = await sample();
    for (const point of added) point.remove();
    const difference = before.map((color, i) =>
      color.reduce((sum, channel, j) => sum + Math.abs(channel - after[i][j]), 0),
    );
    return { before, after, difference };
  }, planePixels.name);
  check(
    pointPixels.difference[0] > 3 &&
      pointPixels.difference[1] > pointPixels.difference[0] * 1.6 &&
      pointPixels.difference[2] > pointPixels.difference[0] * 1.6,
    `a covered point is faint; points outside the box or on its face are strong: ${JSON.stringify(pointPixels)}`,
  );
  const modePixels = await page.evaluate(async () => {
    const { viewer, large } = window.__boxFixture;
    const points = [
      [-7, 0, 0],
      [16, 0, 0],
    ];
    const sample = async () => {
      const image = await createImageBitmap(
        await viewer.capture({ width: 400, height: 300, dpr: 1 }),
      );
      const canvas = new OffscreenCanvas(image.width, image.height);
      const context = canvas.getContext('2d', { willReadFrequently: true });
      context.drawImage(image, 0, 0);
      const colors = points.map((point) => {
        const position = viewer.screenPosition(point);
        return [
          ...context.getImageData(Math.round(position.x), Math.round(position.y), 1, 1).data,
        ].slice(0, 3);
      });
      const full = context.getImageData(0, 0, image.width, image.height).data;
      image.close();
      return { colors, full };
    };
    const baseline = await sample();
    const cut = viewer.addSection({ plane: [1, 0, 0, 8] });
    const clipped = await sample();
    cut.remove();
    large.style({ depthMode: 'xray' });
    const xray = await sample();
    large.style({ depthMode: 'normal', opacity: 0.4 });
    const seeThrough = await sample();
    const difference = (pixels, index) =>
      pixels.colors[index].reduce(
        (sum, channel, k) => sum + Math.abs(channel - baseline.colors[index][k]),
        0,
      );
    // X-ray reveals back edges, rather than changing the centre of the small box.
    // Count changed pixels within the large box, including its boundary edges.
    const corners = [
      [-10, -10, 0],
      [10, 10, 0],
    ].map((point) => viewer.screenPosition(point));
    const left = Math.floor(Math.min(...corners.map((point) => point.x))) - 5;
    const right = Math.ceil(Math.max(...corners.map((point) => point.x))) + 5;
    const top = Math.floor(Math.min(...corners.map((point) => point.y))) - 5;
    const bottom = Math.ceil(Math.max(...corners.map((point) => point.y))) + 5;
    let xrayChanged = 0;
    let xrayPixelDifference = 0;
    for (let y = Math.max(top, 0); y < Math.min(bottom, 300); y++) {
      for (let x = Math.max(left, 0); x < Math.min(right, 400); x++) {
        const offset = (y * 400 + x) * 4;
        const amount = [0, 1, 2].reduce(
          (sum, k) => sum + Math.abs(xray.full[offset + k] - baseline.full[offset + k]),
          0,
        );
        if (amount > 20) xrayChanged++;
        xrayPixelDifference = Math.max(xrayPixelDifference, amount);
      }
    }
    return {
      clippedFace: difference(clipped, 0),
      xrayChanged,
      xrayPixelDifference,
      translucentFace: difference(seeThrough, 0),
      background: [clipped, xray, seeThrough].map((pixels) => difference(pixels, 1)),
    };
  });
  check(
    modePixels.clippedFace > 20 &&
      modePixels.xrayChanged > 100 &&
      modePixels.xrayPixelDifference > 50 &&
      modePixels.translucentFace > 20 &&
      modePixels.background.every((difference) => difference < 5),
    `clipping removes a face, x-ray reveals back edges, and opacity changes a face without changing the background: ${JSON.stringify(modePixels)}`,
  );
  await page.evaluate(() => {
    window.__boxFixture.viewer.dispose();
    document.querySelector('#box-fixture').remove();
  });

  // A project made before the history keeps the old `stage.html` as `pages/index.html`: its style
  // hides what is not the view, and it has no corner. The page sets its own layout, so the history
  // and the corner show. With more than 200 commands, the history shows the newest 200 and a button
  // for the older ones.
  const oldStage = new URL('old-stage.html', projectUrl).href;
  await page.route(oldStage, (route) =>
    route.fulfill({
      contentType: 'text/html',
      body: `<!doctype html><html lang="en"><head><meta charset="utf-8"><title>Golf stage</title>
<style>
html, body, #stage { width: 100%; height: 100%; margin: 0; overflow: hidden; }
body { background: #f2f4f6; }
#stage { position: relative; }
#full-page { position: absolute; top: 12px; right: 12px; }
</style></head><body>
<div id="stage" aria-label="3D model"><div id="axis" aria-hidden="true"><span></span></div></div>
<script type="module" src="./stage.js"></script></body></html>`,
    }),
  );
  await page.addInitScript(() => {
    if (!location.pathname.endsWith('/old-stage.html')) return;
    const start = Date.now() / 1000 - 1000;
    window.__stageState.activities = Array.from({ length: 205 }, (_, id) => ({
      id,
      tool: 'build',
      started: start + id,
      finished: start + id + 1,
      error: false,
      arguments: { entry: 'stand:build' },
      presentation: {},
      result: { artifact: 'stand:build' },
    }));
  });
  await page.goto(oldStage);
  await page.waitForFunction(() => document.querySelectorAll('.golf-history-row').length === 200);
  await page.locator('.golf-run-card-history').click();
  const oldLayout = await page.evaluate(() => {
    const box = (selector) => document.querySelector(selector)?.getBoundingClientRect();
    return {
      history: box('#history'),
      card: box('.golf-run-card'),
      tree: box('.golf-assembly-tree'),
      stage: box('#stage'),
      older: document.querySelector('.golf-history-older button')?.textContent,
    };
  });
  check(
    oldLayout.history?.width >= 250 &&
      oldLayout.history.height > 200 &&
      oldLayout.history.top >= oldLayout.card.bottom &&
      Math.abs(oldLayout.history.left - oldLayout.card.left) < 1 &&
      (!oldLayout.tree || oldLayout.history.left >= oldLayout.tree.right) &&
      oldLayout.older === 'Show older (5)',
    `an old stage.html shows the history under the run card and Show older: ${JSON.stringify(oldLayout)}`,
  );
  // Newest first, Show older at the end.
  check(
    (await page.evaluate(
      () =>
        document.querySelector('.golf-history-rows > :last-child')?.className ===
          'golf-history-older' &&
        Number(document.querySelector('.golf-history-row').dataset.key) >
          Number([...document.querySelectorAll('.golf-history-row')].at(-1).dataset.key),
    )) === true,
    'the history lists the newest run first and Show older last',
  );
  await page.locator('.golf-history-older button').click();
  await page.waitForFunction(
    () =>
      document.querySelectorAll('.golf-history-row').length === 205 &&
      !document.querySelector('.golf-history-older'),
  );
  // Its close button closes it.
  await page.locator('#history .golf-history-close').click();
  check(
    !(await page.locator('#history').isVisible()) &&
      (await page.locator('.golf-run-card-history').getAttribute('aria-expanded')) === 'false',
    'the close button closes the history',
  );

  // A Claude artifact whose viewer is signed out reads the snapshot published with it. The run
  // card and the history are golf-live's: the artifact shows them only when its page asks with
  // `data-run-card` on the stage. Then the history shows its runs, with their saved counts, and
  // says the page is not live.
  const signedOut = new URL(projectUrl);
  signedOut.searchParams.set('signedOut', '1');
  await page.addInitScript(() => {
    const params = new URL(location.href).searchParams;
    if (!params.has('signedOut')) return;
    window.claude = { use: async () => undefined };
    if (!params.has('runCard')) return;
    // The page's own markup, set before the stage's module runs.
    document.addEventListener('readystatechange', () => {
      if (document.readyState === 'interactive')
        document.querySelector('#stage')?.setAttribute('data-run-card', '');
    });
  });
  const started = Date.now() / 1000 - 60;
  await page.route('**/state.json', (route) =>
    route.fulfill({
      json: {
        generation: 'saved',
        progress_id: 3,
        activities: [
          {
            id: 0,
            tool: 'build',
            started,
            finished: started + 4,
            error: false,
            arguments: { entry: 'stand' },
            about: 'Builds the stand.',
            presentation: {},
            result: { artifact: 'stand', streamed: { parts: 2, queries: 1 } },
            targets: [
              { target: 'leg', state: 'reused', started, finished: started },
              { target: 'top', state: 'built', started, finished: started + 3 },
              { target: 'stand', state: 'built', started: started + 3, finished: started + 4 },
            ],
          },
          {
            id: 1,
            tool: 'build',
            started: started + 10,
            finished: started + 12,
            error: false,
            arguments: { entry: 'options' },
            about: 'Which bracket should I keep?',
            asks: true,
            presentation: {},
            result: { artifact: 'options' },
          },
        ],
      },
    }),
  );
  // On a phone the model fills the view: a strip at the top names the newest run, and a sheet at the
  // bottom holds the run card with its question and the history, under tabs.
  await page.setViewportSize({ width: 420, height: 800 });
  await page.goto(signedOut.href);
  await page.waitForFunction(() => document.querySelector('#stage canvas') !== null);
  check(
    (await page
      .locator('.golf-run-card, .golf-run-strip, .golf-sheet, .golf-history, #history')
      .count()) === 0,
    'an artifact page that does not ask for them has no run card, history or sheet',
  );
  signedOut.searchParams.set('runCard', '1');
  await page.goto(signedOut.href);
  await page.waitForFunction(
    () =>
      document.querySelector('#history .golf-history-status')?.textContent ===
        'Not live: sign in to claude.ai to see updates.' &&
      document.querySelector('.golf-run-card')?.dataset.key === '1',
  );
  const phone = async () =>
    page.evaluate(() => {
      const box = (selector) => document.querySelector(selector)?.getBoundingClientRect();
      return {
        sheet: document.querySelector('.golf-sheet')?.dataset.state,
        name: document.querySelector('.golf-run-strip-name').textContent,
        ask: document.querySelector('.golf-run-card-ask')?.textContent,
        strip: box('.golf-run-strip'),
        history: box('#history'),
        card: box('.golf-run-card'),
        stage: box('#stage'),
      };
    });
  const closed = await phone();
  check(
    closed.sheet === 'closed' &&
      closed.name === 'build options' &&
      closed.strip.top - closed.stage.top < 20 &&
      closed.strip.width >= closed.stage.width - 30 &&
      closed.card.height === 0,
    `a phone shows the run as a strip across the top: ${JSON.stringify(closed)}`,
  );
  await page.locator('.golf-run-strip').click();
  // Once the sheet has moved to half the view.
  await page.waitForFunction(() => {
    const sheet = document.querySelector('.golf-sheet');
    const half = document.querySelector('#stage').getBoundingClientRect().height / 2;
    return (
      sheet.dataset.state === 'open' && Math.abs(sheet.getBoundingClientRect().height - half) < 2
    );
  });
  const run = await phone();
  check(
    run.ask === 'Answer in chat' && run.card.height > 0 && run.card.width >= run.stage.width - 30,
    `the sheet's Run tab shows the run card: ${JSON.stringify(run)}`,
  );
  await page.locator('.golf-sheet-tabs button', { hasText: 'History' }).click();
  const opened = await phone();
  check(
    opened.history.height > 0 && opened.history.width >= opened.stage.width - 30,
    `the sheet's History tab shows the history across the view: ${JSON.stringify(opened)}`,
  );
  // The older run, listed second, is one line, the newest is whole; a click on the older one opens
  // it.
  const folds = () =>
    page.evaluate(() =>
      [...document.querySelectorAll('.golf-history-row')].map((row) => ({
        folded: row.dataset.folded !== undefined,
        height: row.querySelector('.golf-history-main').getBoundingClientRect().height,
        thumb: Boolean(row.querySelector('.golf-history-thumb')?.offsetParent),
      })),
    );
  const folded = await folds();
  check(
    folded.length === 2 &&
      folded[1].folded &&
      // One line, as high as a finger needs on a phone.
      folded[1].height <= 44 &&
      !folded[0].folded &&
      !(await page.locator('.golf-history-targets').first().isVisible()),
    `a finished row other than the newest is one line: ${JSON.stringify(folded)}`,
  );
  const older = '.golf-history-row:last-of-type';
  await page.locator(older).locator('.golf-history-main').click();
  await page.waitForFunction(
    (selector) => document.querySelector(selector)?.dataset.folded === undefined,
    older,
  );
  check(
    await page.locator('.golf-history-targets').first().isVisible(),
    'the open history lists a run’s sub-targets',
  );
  await page.locator(older).locator('.golf-history-fold').click();
  await page.waitForFunction(
    (selector) => document.querySelector(selector)?.dataset.folded !== undefined,
    older,
  );
  await page.locator(older).locator('.golf-history-fold').click();
  await page.waitForFunction(
    (selector) => document.querySelector(selector)?.dataset.folded === undefined,
    older,
  );
  const saved = await page.evaluate(() =>
    [...document.querySelectorAll('.golf-history-row')]
      .map((row) => ({
        line: row.querySelector('.golf-history-line').textContent,
        question: row.dataset.question !== undefined,
        ask: row.querySelector('.golf-history-ask')?.textContent ?? '',
        targets: row.querySelector('.golf-history-targets summary')?.textContent ?? '',
        open: row.querySelector('.golf-history-targets')?.open ?? null,
        items: [...row.querySelectorAll('.golf-history-targets li')].map(
          (item) => item.textContent,
        ),
      }))
      .reverse(),
  );
  // A saved run lists the other targets it resolved, closed once none builds.
  check(
    saved[0]?.targets === '2 targets · 1 built · 1 reused' &&
      saved[0].open === false &&
      saved[0].items.join('|') === 'legReused0 s|topBuilt3 s' &&
      saved[1]?.targets === '',
    `the saved run lists its sub-targets: ${JSON.stringify(saved)}`,
  );
  check(
    saved.length === 2 && saved[0].line === 'Built stand · 4 s · 2 parts · 1 query',
    `the signed-out artifact shows the saved runs: ${JSON.stringify(saved)}`,
  );
  check(
    saved[1].question && saved[1].ask === 'Answer in chat',
    `a run that asks is marked for an answer in chat: ${JSON.stringify(saved)}`,
  );
  check(
    (await page.locator('textarea, input[type="text"]').count()) === 0,
    'the page has no answer box',
  );
  // Exploration alone should make History available, even without any CLI activities.
  await page.route('**/state.json', (route) =>
    route.fulfill({
      json: {
        generation: 'saved',
        progress_id: 5,
        activities: [],
        exploration: [
          { id: 4, model: 'stand', kind: 'pick', groups: [{ hits: [] }] },
          { id: 5, model: 'stand', kind: 'pick', session: 'test', hits: [{}] },
        ],
      },
    }),
  );
  await page.setViewportSize({ width: 1000, height: 800 });
  await page.goto(signedOut.href);
  await page.locator('.golf-run-card-history').click({ timeout: 5000 });
  const picks = page.locator('#history .golf-history-exploration button');
  check(
    (await picks.first().isVisible()) &&
      (await picks.allTextContents()).join('|') ===
        'stand · Browser pick · 1 picked|stand · CLI pick · miss',
    'artifact history shows browser and CLI picks newest first',
  );
  // Both a rejected asset and a fetch that never settles must fail the current catalog, without
  // a draw event from another model writing a false ready acknowledgement.
  await page.addInitScript(() => {
    if (!new URL(location.href).searchParams.has('overlayScenario')) return;
    const fetchOriginal = window.fetch.bind(window);
    window.fetch = (input, options) => {
      if (String(input).includes('/_blob/overlay-stall')) return new Promise(() => {});
      return fetchOriginal(input, options);
    };
  });
  await page.route('**/_blob/overlay-reject', (route) =>
    route.fulfill({ status: 404, body: 'missing' }),
  );
  for (const scenario of ['reject', 'stall']) {
    const url = new URL(artifactUrl);
    url.searchParams.set('overlayScenario', scenario);
    await page.route(url.href, projectPage);
    await page.goto(url.href);
    await page.waitForFunction(() => Boolean(window.receiveCatalog));
    await page.evaluate((kind) => {
      const path = `/golf/geometry/overlay-${kind}.golf-transfer`;
      window.receiveCatalog({
        docs: [
          {
            id: 'overlay',
            data: () => ({
              generation: `overlay-${kind}`,
              order: '01',
              records: [
                {
                  id: 'asset',
                  schema: 1,
                  type: 'blob_registered',
                  data: {
                    kind: 'project_geometry',
                    path,
                    asset: `overlay-${kind}`,
                    bytes: 1,
                    sha256: 'a'.repeat(64),
                  },
                },
                {
                  id: 'catalog',
                  schema: 1,
                  type: 'state_changed',
                  data: {
                    catalog_id: `overlay-${kind}`,
                    catalog: {
                      models: {},
                      reports: {
                        check: {
                          status: 'complete',
                          stale_inputs: [],
                          summary: {},
                          overlays: {
                            region: { geometry: path, fingerprint: 'a'.repeat(64) },
                          },
                        },
                      },
                    },
                  },
                },
              ],
            }),
          },
        ],
      });
    }, scenario);
    try {
      await page.waitForFunction(
        (kind) =>
          window.runtimeDocuments['golf_context/runtime_failure']?.golf_runtime.phase ===
            'overlay_load' &&
          window.runtimeDocuments['golf_context/runtime_failure'].golf_runtime.catalog_id ===
            `overlay-${kind}`,
        scenario,
        { timeout: 23000 },
      );
    } catch (error) {
      throw new Error(
        `Overlay ${scenario} acknowledgement: ${JSON.stringify(
          await page.evaluate(() => ({
            documents: window.runtimeDocuments,
            ack: window.catalogAck,
            renderer: document.querySelector('#stage')?.dataset.renderer,
          })),
        )}`,
        { cause: error },
      );
    }
    check(
      (await page.locator('.golf-renderer-failure, .golf-stills').count()) === 0,
      `${scenario} overlay failure shows no alert or stills`,
    );
    const failure = await page.evaluate(() => ({
      record: window.runtimeDocuments['golf_context/runtime_failure'].golf_runtime,
      message: document.querySelector('#stage').dataset.rendererMessage,
    }));
    check(
      failure.record.renderer.error.includes('region'),
      `${scenario} record identifies the overlay`,
    );
    check(failure.message.includes('region'), `${scenario} stage records the overlay message`);
    if (scenario === 'stall') {
      check(
        failure.record.renderer.error.includes('timed out') &&
          !failure.record.renderer.error.includes('superseded'),
        'the stalled overlay reports timeout rather than cancellation',
      );
    }
    check(
      await page.evaluate(
        (kind) =>
          !Object.values(window.runtimeDocuments).some(
            (doc) =>
              doc?.golf_runtime?.catalog_id === `overlay-${kind}` &&
              doc.golf_runtime.renderer?.status === 'ready',
          ),
        scenario,
      ),
      `${scenario} overlay did not acknowledge ready`,
    );
  }
  // Real Rust-emitted packed checkpoint: two .golf-index models and their shared part in one pack.
  // Across both model loads the page must make exactly one /_blob/ request.
  const packedFixture = await (
    await page.request.get(new URL('/packed-stage-fixture.json', projectUrl).href)
  ).json();
  const packedBlobRequests = [];
  const servePackedBlob = (route) => {
    const url = route.request().url();
    const id = url.split('/_blob/')[1];
    if (Object.hasOwn(packedFixture.blobs, id)) {
      packedBlobRequests.push(url);
      return route.fulfill({ body: packedFixture.blobs[id] });
    }
    return route.continue();
  };
  await page.route('**/_blob/*', servePackedBlob);
  const packedUrl = new URL(artifactUrl);
  packedUrl.searchParams.set('packedFixture', '1');
  await page.route(packedUrl.href, projectPage);
  await page.goto(packedUrl.href);
  await page.waitForFunction(() => Boolean(window.receiveCatalog));
  const packedCatalogId = packedFixture.document.records.at(-1).data.catalog_id;
  await page.evaluate((doc) => {
    window.receiveCatalog({ docs: [{ id: 'packed-checkpoint', data: () => doc }] });
  }, packedFixture.document);
  await page.waitForFunction(
    (expectedId) =>
      window.catalogAck?.catalog_id === expectedId &&
      window.catalogAck?.renderer?.status === 'ready',
    packedCatalogId,
    { timeout: 30000 },
  );
  const packedResult = await page.evaluate(async () => {
    const models = Object.keys(window.catalogAck?.models ?? {}).sort();
    const drawn = window.__viewer?.models ?? [];
    const assembly = drawn.find((m) => m.children.length >= 2) ?? drawn[0];
    let faceTarget;
    assembly?.traverse?.((node) => {
      if (!faceTarget && node.faceIds?.length) faceTarget = node;
    });
    const inspected = faceTarget
      ? await window.__viewer.inspect(faceTarget.faces([faceTarget.faceIds[0]]))
      : null;
    return {
      models,
      drawnCount: drawn.length,
      measuredKeys: Object.keys(inspected?.values ?? {}),
    };
  });
  check(
    JSON.stringify(packedResult.models) === JSON.stringify(['assembly', 'part']),
    `both packed split models are acknowledged: ${JSON.stringify(packedResult)}`,
  );
  check(
    packedResult.drawnCount === 2,
    `both packed split models are drawn: ${packedResult.drawnCount}`,
  );
  check(
    packedBlobRequests.length === 1 && packedBlobRequests[0].endsWith('/_blob/fx0000'),
    `expected 1 /_blob/ request across both split model loads, got ${JSON.stringify(packedBlobRequests)}`,
  );
  check(
    packedResult.measuredKeys.length > 0,
    `kernel inspects a face on a packed split assembly: ${JSON.stringify(packedResult)}`,
  );
  await page.unroute('**/_blob/*', servePackedBlob);
  await page.evaluate(() => {
    window.__result = { ok: true };
  });
}
