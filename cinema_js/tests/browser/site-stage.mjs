// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import { createHash } from 'node:crypto';

// Serve a fixture of site.rs's public/ layout through the browser test driver.
export async function init(page) {
  let releaseModel;
  const requested = [];
  page.__siteFixture = { requested, release: () => releaseModel?.() };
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
    } else if (/^\/(viewer\/|models\/|state\.json$|live\.html$)/.test(url.pathname)) {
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
  check(
    (await page.locator('#full-page').getAttribute('href')) === './live.html',
    'full UI link exists',
  );
  const fullPage = await page.request.get(new URL('/dist/live.html', page.url()).href);
  check(
    fullPage.ok() && (await fullPage.text()).includes('data-live-mode="site"'),
    'Site full UI link resolves to the rewritten page',
  );
  await page.waitForFunction(() => document.querySelector('#stage canvas') !== null);
  await page.waitForFunction(() => document.querySelector('#axis')?.checkVisibility() === false);
  check(page.__siteFixture.requested.includes('/state.json'), 'stage fetched the Site snapshot');
  check(
    page.__siteFixture.requested.includes('/viewer/components/viewer.js'),
    'relocated viewer component loads',
  );
  check(page.__siteFixture.requested.includes('/viewer/cinema.js'), 'viewer runtime loads');
  // Hold the real model fetch: the canvas before presentation must differ from the rendered model.
  await page.waitForTimeout(100);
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
