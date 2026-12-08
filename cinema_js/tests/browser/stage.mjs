// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import { createHash } from 'node:crypto';

// Exercise the shipped stage entry with the real feed and viewer, against a local feed.
export async function init(page) {
  await page.addInitScript(() => {
    window.__stageState = {
      generation: 'first',
      threads: [],
      versions: [],
      current_version: null,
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
  await page.route('**/components/viewer.js', async (route) => {
    const source = await (
      await page.request.get(`http://127.0.0.1:${new URL(route.request().url()).port}/viewer.js`)
    ).text();
    await route.fulfill({
      contentType: 'text/javascript',
      body: source.replace("'../cinema.js'", "'/dist/cinema.js'"),
    });
  });
  await page.route('**/render-capture.js', async (route) => {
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
  check((await page.locator('#stage canvas').count()) === 0, 'empty stage has no sample part');
  check((await page.locator('header, button, p').count()) === 0, 'stage has no surrounding UI');
  check(
    (await page.locator('#full-page').getAttribute('href')) ===
      new URL('/live.html', page.url()).href,
    'local link to full page',
  );
  // The stage says it is open every 2 seconds, with its own name, as the full page does.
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
    const thread = {
      id: 0,
      title: 'Renders',
      message: 'A render',
      links: {},
      closing_links: {},
      started: now - 3,
      closed: null,
      version: null,
      presentation: {},
      closing_version: null,
      summary: null,
      questions: [],
      activity: [],
    };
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
    stream.send('progress', { schema: 1, id: 1, type: 'thread_opened', data: thread });
    stream.send('progress', {
      schema: 1,
      id: 2,
      type: 'activity_finished',
      data: { thread: 0, activity },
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
  check(capture.thread === 0 && capture.activity === 0, 'the capture is for the render');
  check(capture.images.length === 2, `one image a view: ${capture.images.length}`);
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
  check((await page.locator('#stage canvas').count()) === 0, 'the stage still shows no model');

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
  const artifactPage = new URL(projectUrl);
  artifactPage.searchParams.set('projectArtifact', '1');
  const artifactUrl = artifactPage.href;
  await page.route(artifactUrl, projectPage);
  await page.addInitScript(() => {
    if (!new URL(location.href).searchParams.has('projectArtifact')) return;
    window.ackAttempts = 0;
    window.claude = {
      use: (kind) =>
        kind === 'room'
          ? {
              presence: ({ golf_selection }) => {
                window.projectSelection = golf_selection;
              },
              canSendToClaudeSession: () => 'available_if_opened',
            }
          : {
              collection: () => ({
                orderBy: () => ({
                  onSnapshot: (receive) => {
                    window.receiveCatalog = receive;
                  },
                }),
              }),
              doc: () => ({
                set: ({ golf_runtime }) => {
                  if (window.rejectAck) throw new Error('no write permission');
                  if (!window.ackAttempts++) throw new Error('temporary write failure');
                  window.catalogAck = golf_runtime;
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
      const path = '/golf/geometry/' + sha + '.golf-transfer';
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
        window.catalogAck.status === 'partial' &&
        window.catalogAck.models.stand === 'stand-before' &&
        !('bracket' in window.catalogAck.models),
    ),
    'partial load acknowledges only the displayed stand',
  );
  const canvas = await page.locator('#stage canvas').boundingBox();
  for (const y of [0.5, 0.4, 0.6, 0.3, 0.7]) {
    for (const x of [0.5, 0.4, 0.6, 0.3, 0.7]) {
      await page.mouse.click(canvas.x + canvas.width * x, canvas.y + canvas.height * y);
      if (await page.evaluate(() => window.projectSelection?.selection.length)) break;
    }
    if (await page.evaluate(() => window.projectSelection?.selection.length)) break;
  }
  check(
    await page.evaluate(() => {
      const pick = window.projectSelection?.selection[0];
      return (
        pick?.artifact === 'stand' &&
        pick.fingerprint === 'stand-before' &&
        typeof pick.occurrence === 'string'
      );
    }),
    'a picked occurrence identifies the displayed model and fingerprint',
  );
  // A left drag over the whole stage selects every face inside it, and the stage shares them.
  await page.mouse.move(canvas.x + 2, canvas.y + 2);
  await page.mouse.down();
  await page.mouse.move(canvas.x + canvas.width - 2, canvas.y + canvas.height - 2, { steps: 5 });
  await page.mouse.up();
  await page.waitForFunction(() => window.projectSelection?.selection.length > 1);
  check(
    await page.evaluate(() =>
      window.projectSelection.selection.every(
        (pick) => pick.artifact === 'stand' && pick.id?.startsWith('Face'),
      ),
    ),
    `the box selects faces of the stand: ${JSON.stringify(
      await page.evaluate(() => window.projectSelection.selection),
    )}`,
  );
  await page.evaluate((sha) => {
    const path = '/golf/geometry/' + sha + '.golf-transfer';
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
      () => window.projectSelection?.selection[0]?.fingerprint === 'stand-before',
    ),
    'a pick survives rebuilding the other model',
  );
  await page.evaluate((sha) => {
    const path = '/golf/geometry/' + sha + '.golf-transfer';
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
    () => window.catalogAck?.models?.stand === 'stand-edited' && !window.projectSelection,
  );
  const catalog = Buffer.from(
    JSON.stringify({
      models: {},
      reports: {
        cleared: {
          summary: { message: 'x'.repeat(230000) },
          stale_inputs: [],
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
  await page.waitForFunction((digest) => window.catalogAck?.catalog_id === digest, catalogDigest);
  check(
    (await page.locator('.golf-reports summary').textContent()) === 'cleared',
    'large catalog report restored',
  );
  check(
    await page.evaluate(() => !window.catalogAck.loaded),
    'empty catalog acknowledged after update',
  );
  await page.unroute(artifactUrl, projectPage);
  await page.unroute(projectUrl, projectPage);
  check(
    await page.evaluate(() => window.ackAttempts > 1),
    'temporary acknowledgement failure retried',
  );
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
  check(
    warnings.some((message) => message.includes('no write permission')),
    'permission denial reported',
  );
  check(
    await page.evaluate(() => window.catalogAck.catalog_id !== 'denied'),
    'denied checkpoint remains unacknowledged',
  );
  await page.evaluate(() => {
    window.__result = { ok: true };
  });
}
