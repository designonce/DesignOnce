// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import { createHash } from 'node:crypto';

// Serve a fixture of site.rs's public/ layout through the browser test driver.
export async function init(page) {
  let releaseModel;
  const requested = [];
  page.__siteFixture = { requested, release: () => releaseModel?.() };
  // The page copies a selection to the clipboard; the scenario reads what it wrote.
  await page.addInitScript(() => {
    window.__copied = [];
    // A context can be lost during GPU startup. Keep its recovery extension
    // from creation, since getExtension returns null while the context is lost.
    const getContext = HTMLCanvasElement.prototype.getContext;
    HTMLCanvasElement.prototype.getContext = function (...args) {
      const context = getContext.apply(this, args);
      if (args[0] === 'webgl2' && this.closest('#stage') && !window.__loss) {
        window.__loss = context.getExtension('WEBGL_lose_context');
        this.addEventListener('webglcontextlost', () => {
          if (!window.__testingLoss) setTimeout(() => window.__loss.restoreContext(), 100);
        });
      }
      return context;
    };
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: { writeText: async (text) => window.__copied.push(text) },
    });
  });
  const serve = async (route) => {
    const url = new URL(route.request().url());
    if (url.pathname === '/api/events') {
      await route.fulfill({ json: { events: [] } });
    } else if (url.pathname === '/golf/project.json') {
      await route.fulfill({
        json: {
          models: {
            stand: { geometry: '/golf/geometry/stand.golf-transfer', fingerprint: 'a'.repeat(64) },
          },
          reports: {},
        },
      });
    } else if (url.pathname === '/golf/geometry/stand.golf-transfer') {
      requested.push(url.pathname);
      await new Promise((resolve) => {
        releaseModel = resolve;
      });
      const response = await page.request.get(new URL('/dist/models/1.golf-transfer', url).href);
      await route.fulfill({ response });
    } else if (url.pathname === '/pages.json') {
      await route.fulfill({ json: [{ id: '2026-12-01-review', title: 'Bracket review' }] });
    } else if (url.pathname === '/viewer/components/viewer.js') {
      requested.push(url.pathname);
      const response = await page.request.get(new URL(`/dist${url.pathname}`, url).href);
      // The scenario reads the stage's viewer.
      await route.fulfill({
        response,
        body: (await response.text()).replace(
          'follow?.attach(viewer);',
          'follow?.attach(viewer); window.__viewer = viewer;',
        ),
      });
    } else if (/^\/(viewer\/|models\/|state\.json$)/.test(url.pathname)) {
      requested.push(url.pathname);
      const response = await page.request.get(new URL(`/dist${url.pathname}`, url).href);
      await route.fulfill({ response });
    } else {
      await route.continue();
    }
  };
  // The page can still ask for a file while the driver closes the browser. Fetching it then
  // fails; abort that request so the late failure does not end the test process.
  await page.route('**/*', (route) => serve(route).catch(() => route.abort().catch(() => {})));
}

export async function run(page) {
  const check = (value, message) => {
    if (!value) throw new Error(message);
  };
  check(
    (await page.locator('html').getAttribute('data-live-mode')) === 'site',
    'root index chooses Site mode',
  );
  check(
    (await page.locator('script[type="module"]').getAttribute('src')) === './viewer/stage.js',
    'Site index loads relocated stage module',
  );
  check((await page.locator('a[href*="live.html"]').count()) === 0, 'no link to another page');
  const fullPage = await page.request.get(new URL('/dist/live.html', page.url()).href);
  check(!fullPage.ok(), 'the Site has no full live page');
  // The Site's other pages are listed in the corner.
  await page.waitForSelector('#site-pages summary');
  check(
    (await page.locator('#site-pages summary').textContent()) === 'Pages (1)' &&
      (await page.locator('#site-pages a').getAttribute('href')) === './2026-12-01-review/',
    'the Site lists its pages',
  );
  await page.waitForFunction(() => document.querySelector('#stage canvas') !== null);
  // The run card and the history are golf-live's: a Site stage shows neither, though its
  // snapshot holds a run, unless the page asks for them.
  check(
    (await page.locator('.golf-run-card, .golf-run-strip, .golf-history, #history').count()) === 0,
    'the Site stage has no run card or history',
  );
  await page.waitForFunction(() => document.querySelector('#axis')?.checkVisibility() === false);
  check(page.__siteFixture.requested.includes('/state.json'), 'stage fetched the Site snapshot');
  check(
    page.__siteFixture.requested.includes('/viewer/components/viewer.js'),
    'relocated viewer component loads',
  );
  check(page.__siteFixture.requested.includes('/viewer/cinema.js'), 'viewer runtime loads');
  // Hold the real model fetch: the canvas before presentation must differ from the rendered model.
  await page.waitForTimeout(100);
  await page.waitForFunction(
    () => !document.querySelector('#stage canvas').getContext('webgl2').isContextLost(),
  );
  const before = await page.locator('#stage canvas').screenshot();
  check(
    page.__siteFixture.requested.includes('/golf/geometry/stand.golf-transfer'),
    'snapshot model is requested',
  );
  page.__siteFixture.release();
  let presented = false;
  for (let attempt = 0; attempt < 80; attempt++) {
    await page.waitForTimeout(100);
    const after = await page.locator('#stage canvas').screenshot();
    if (!before.equals(after)) {
      presented = true;
      break;
    }
  }
  check(presented, 'real snapshot model is drawn on the Site stage');
  await page.waitForFunction(
    () => document.querySelector('#stage').dataset.renderer === 'ready',
    null,
    { timeout: 10000 },
  );
  // A face the user selects on a Site is copied as a line to paste into the chat.
  const picked = await page.evaluate(() => {
    let part;
    window.__viewer.models[0].traverse((node) => {
      if (!part && node.faceIds?.some((id) => id.startsWith('Face('))) part = node;
    });
    const face = part.faceIds[0];
    window.__viewer.select(part.faces([face]));
    return { name: part.name, face };
  });
  await page.waitForFunction(() =>
    document.querySelector('.golf-controls-hint')?.textContent.includes('Ctrl + C: Copy selection'),
  );
  await page.keyboard.press('Control+c');
  await page.waitForFunction(() => window.__copied.length > 0);
  const copied = await page.evaluate(() => window.__copied[0]);
  check(
    copied.includes(picked.face),
    `the copied line names the picked face: ${copied} (${JSON.stringify(picked)})`,
  );
  await page.evaluate(() => {
    window.__testingLoss = true;
    window.__loss.loseContext();
  });
  await page.waitForFunction(() => document.querySelector('#stage').dataset.renderer === 'failed');
  check(
    (await page.evaluate(() =>
      document.querySelector('#stage').dataset.rendererMessage?.includes('lost its WebGL context'),
    )) && (await page.locator('.golf-renderer-failure, .golf-stills').count()) === 0,
    'Site records context loss without adding an alert or still images',
  );
  await page.evaluate(() => window.__loss.restoreContext());
  await page.waitForFunction(() => document.querySelector('#stage').dataset.renderer === 'ready');
  check(
    (await page.evaluate(
      () => document.querySelector('#stage').dataset.rendererMessage === undefined,
    )) && (await page.locator('.golf-renderer-failure, .golf-stills').count()) === 0,
    'Site recovery clears the failure message without adding an alert',
  );
  const model = await page.request.get(new URL('/dist/models/1.golf-transfer', page.url()).href);
  const bytes = await model.body();
  const digest = createHash('sha256').update(bytes).digest('hex');
  const path = `/golf/geometry/${digest}.golf-transfer`;
  const catalog = { default: 'stand', models: { stand: { geometry: path } }, reports: {} };
  await page.route('**/api/events?**', (route) =>
    route.fulfill({
      json: {
        events: new URL(route.request().url()).searchParams.has('after')
          ? []
          : [
              {
                id: 'project:seed:0:1',
                schema: 1,
                cursor: 1,
                type: 'state_changed',
                data: { progress_id: 0, catalog, project_files: { [path]: digest } },
              },
            ],
      },
    }),
  );
  await page.route(`**/api/blobs/${digest}`, (route) => route.fulfill({ body: bytes }));
  await page.route('**/viewer/golf-host.json', (route) =>
    route.fulfill({ json: { golf_host: 'site' } }),
  );
  await page.route('**/custom/report/authored.html', (route) =>
    route.fulfill({
      contentType: 'text/html',
      body: '<html><div id="stage"></div><script type="module" src="/viewer/stage.js"></script></html>',
    }),
  );
  await page.goto(new URL('/custom/report/authored.html', page.url()).href);
  await page.waitForFunction(() => document.querySelector('#stage')?.dataset.models === '1');
  check(
    (await page.locator('#stage canvas').count()) === 1,
    'Site drew the saved model from its Worker blob',
  );
  await page.evaluate(() => {
    window.__result = { ok: true };
  });
}
