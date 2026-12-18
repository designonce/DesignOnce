// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import { createRequire } from 'node:module';
import { resolve } from 'node:path';

const require = createRequire(import.meta.url);
const { chromium } = require(resolve(process.env.PLAYWRIGHT_MODULE));
const browser = await chromium.launch({ headless: true });
async function checkPair() {
  const page = await browser.newPage({ viewport: { width: 800, height: 400 } });
  await page.goto(process.env.GOLF_EXPLORER_URL);
  const selection = await page.evaluate(async ({ expected, through, visible }) => {
    const { viewer, model } = await window.golf.ready;
    viewer.camera.setView('top');
    const frame = await viewer.captureFrame();
    const hits = expected.map((value) => {
      const instance = model.resolveSelection(value).instance;
      const centre = viewer.screenPosition(instance.centre());
      const [hit] = frame.pick(Math.floor(centre.x), Math.floor(centre.y));
      if (
        hit?.id !== value.id ||
        model.resolveSelection(hit.selection).instance.path !== instance.path
      )
        throw new Error('CPU and browser disagree on the placed face');
      return hit;
    });
    const colours = frame.colours([...hits, hits[0]]);
    if (colours[0] === colours[1] || colours[0] !== colours[2])
      throw new Error('Preview colours do not identify the placed entity');
    const right = model.resolveSelection(expected[1]).instance;
    const [x, y, z] = right.centre();
    const pixel = (dx, dy) => {
      const p = viewer.screenPosition([x + dx, y + dy, z]);
      return [Math.floor(p.x), Math.floor(p.y)];
    };
    const crossings = frame.pick(...pixel(0, 0), { all: true });
    if (crossings.length !== 2 || crossings.some((hit, i) => hit.id !== through[i]))
      throw new Error('CPU and browser disagree on the crossing order');
    for (const kind of ['edge', 'vertex']) {
      const [hit] = frame.pick(...pixel(5, kind === 'vertex' ? 5 : 0), {
        kind,
      });
      if (
        !visible[kind].includes(hit?.id) ||
        model.resolveSelection(hit.selection).instance.path !== right.path
      )
        throw new Error(
          'CPU and browser disagree on the visible ' +
            kind +
            ': ' +
            JSON.stringify([visible[kind], hit?.id]),
        );
    }
    viewer.select(hits[1]);
    const { values } = await viewer.inspect(hits[0], hits[1]);
    if (Math.abs(values.minimumDistance - 10) > 1e-6 || !Number.isFinite(values.minimumDistance))
      throw new Error('Unexpected separation of placed faces');
    await window.golf.flush();
    const state = await (await fetch('./state')).json();
    const picks = state.exploration.filter(
      (event) => event.kind === 'pick' && event.fingerprint === expected[1].fingerprint,
    );
    if (
      !picks.some((event) => event.groups?.length === 2) ||
      picks.filter((event) => event.session).length !== 5
    )
      throw new Error('Expected CLI picks and five browser picks in the same history');
    return hits[1].selection;
  }, JSON.parse(process.env.GOLF_TEST_PAIR));
  console.log(JSON.stringify(selection));
  await new Promise((resolve) => process.stdin.once('data', resolve));
  process.stdin.pause();
  await page.evaluate(async () => {
    const { viewer, model } = await window.golf.ready;
    const old = await viewer.captureFrame();
    old.pick(1, 1);
    const next = await model.refresh();
    try {
      old.pick(1, 1);
      throw new Error('Stale frame survived rebuild');
    } catch (error) {
      if (!error.message.includes('model changed')) throw error;
    }
    viewer.camera.fit();
    const frame = await viewer.captureFrame();
    const hits = ['spacer', 'spacer_2'].map((name) => {
      const p = viewer.screenPosition(next.find(name).centre());
      return frame.pick(Math.floor(p.x), Math.floor(p.y))[0];
    });
    const { values } = await viewer.inspect(...hits);
    if (!(Math.abs(values.minimumDistance - 20) < 1e-6))
      throw new Error('Refresh missed the new placement');
    await window.golf.flush();
  });
}

try {
  if (process.env.GOLF_TEST_PAIR) await checkPair();
  else await checkStage();
} finally {
  await browser.close();
}

async function checkStage() {
  const page = await browser.newPage({ viewport: { width: 800, height: 600 } });
  const errors = [];
  page.on('pageerror', (error) => errors.push(error.message));
  const posts = [];
  const replies = [];
  page.on('response', (response) => {
    if (
      new URL(response.url()).pathname === '/event' &&
      response.request().postDataJSON()?.action === 'selection'
    )
      replies.push(response.status());
  });
  page.on('request', (request) => {
    if (new URL(request.url()).pathname !== '/event' || !request.postData()) return;
    const event = request.postDataJSON();
    if (event.action === 'selection') posts.push(event.value);
  });
  if (process.env.GOLF_TEST_REMOVE_GENERATION === '1') {
    await page.route('**/state', async (route) => {
      const response = await route.fetch();
      const state = await response.json();
      delete state.generation;
      await route.fulfill({ response, json: state });
    });
  }
  await page.route('**/components/viewer.js*', async (route) => {
    const response = await route.fetch();
    const body = (await response.text()).replace(
      'follow?.attach(viewer);',
      `
      follow?.attach(viewer);
      window.stageViewer = viewer;
      window.explored = [];
      const draw = viewer.setExploration.bind(viewer);
      viewer.setExploration = (views, hits) => {
        draw(views, hits);
        if (views.length && hits.length) window.explored.push(hits.map(h => h.selection.ids));
      };
    `,
    );
    await route.fulfill({ response, body });
  });
  await page.goto(process.argv[2]);
  await page.waitForFunction(() => document.querySelector('#stage')?.dataset.models === '1', null, {
    timeout: 30000,
  });
  const initialView = await page.evaluate(() => JSON.stringify(window.stageViewer.getView()));
  const explorer = await browser.newPage({
    viewport: { width: 640, height: 480 },
    deviceScaleFactor: 1.5,
  });
  await explorer.goto(process.env.GOLF_EXPLORER_URL);
  await explorer.evaluate(async () => {
    const { viewer, model } = await window.golf.ready;
    if (location.hash) throw new Error('Explorer credential still in URL');
    const frame = await viewer.captureFrame();
    const [hit] = frame.pick(Math.floor(frame.width / 2), Math.floor(frame.height / 2));
    if (!hit?.selection || hit.selection.occurrence !== null)
      throw new Error('Missing saved standalone selection');
    const x = Math.floor(frame.width / 2),
      y = Math.floor(frame.height / 2);
    const crossings = frame.pick(x, y, { all: true });
    const preview = await frame.preview(crossings);
    if (!preview.through?.size || !preview.legend[1]?.occluded || preview.omitted)
      throw new Error('Missing through-pick preview');
    if (crossings.length !== 2) throw new Error('Expected front and rear faces');
    // In the isometric view the centre is a corner. Sample inside the same face.
    const inside = [[-40, 20], [40, 20], [0, -40], [0, 40]].find(
      ([dx, dy]) => frame.pick(x + dx, y + dy, { record: false })[0]?.id === crossings[0].id,
    );
    if (!inside) throw new Error('No interior pixel on the picked face');
    const pixel = async (image) => {
      const bitmap = await createImageBitmap(image);
      const ctx = new OffscreenCanvas(1, 1).getContext('2d');
      ctx.drawImage(bitmap, x + inside[0], y + inside[1], 1, 1, 0, 0, 1, 1);
      bitmap.close();
      return ctx.getImageData(0, 0, 1, 1).data.join(',');
    };
    if (
      preview.legend[1].id !== crossings[1].id ||
      (await pixel(preview.image)) === (await pixel(frame.image))
    )
      throw new Error('Preview did not tint the face beyond the pick marker');
    frame.pick(x, y, { radius: 3 });
    frame.pickBox(x - 1, y - 1, x + 2, y + 2);
    frame.pick(0, 0);
    frame.pick(x, y, { record: false });
    frame.pickBox(x, y, x + 1, y + 1, { record: false });
    const selected = model.resolveSelection(hit.selection);
    viewer.select(hit);
    if (selected.ids[0] !== hit.id || viewer.selection[0].ids[0] !== hit.id)
      throw new Error('Selection mismatch');
    await viewer.inspect(hit);
    const first = await window.golf.flush();
    if ((await window.golf.flush()).progress_id !== first.progress_id)
      throw new Error('Duplicate flush');
    const denied = await fetch('./exploration', { method: 'POST', body: '{}' });
    if (denied.ok) throw new Error('Accepted an unauthenticated explorer');
    const snapshot = await (await fetch('./state')).json();
    if (snapshot.exploration.filter((event) => event.kind === 'pick').length !== 5)
      throw new Error('Lost a batched pick');
    if (
      !snapshot.exploration.some(
        (event) => event.kind === 'pick' && event.hits[0].selection.id === hit.id,
      )
    )
      throw new Error('Missing explorer pick in history');
    // Selecting a face changed the displayed style and invalidated the first frame.
    try {
      frame.pick(x, y);
      throw new Error('Stale frame survived selection');
    } catch (error) {
      if (!error.message.includes('selection or style')) throw error;
    }
    const fresh = await viewer.captureFrame();
    const baseline = await window.golf.flush();
    const original = window.fetch;
    window.fetch = async (...args) => {
      window.fetch = original;
      return new Response(null, { status: 503 });
    };
    fresh.pick(x, y);
    fresh.pick(x, y);
    if (
      await window.golf.flush().then(
        () => true,
        () => false,
      )
    )
      throw new Error('A successful pick hid the preceding failure');
    fresh.pick(x, y);
    const recovered = await window.golf.flush();
    if (recovered.progress_id !== baseline.progress_id + 2)
      throw new Error('Picks did not recover after a failed POST');
    window.fetch = async (url) =>
      String(url).includes('project.json') ? new Response(null, { status: 503 }) : original(url);
    try {
      const failed = await model.refresh().then(
        () => false,
        () => true,
      );
      if (!failed || !viewer.selectionFromHit(hit)) throw new Error('Refresh did not roll back');
    } finally {
      window.fetch = original;
    }
    for (let i = 0; i < 540; i++) fresh.pick(i, 0);
    const burst = await window.golf.flush();
    if (burst.skippedPicks !== 531 || burst.progress_id !== recovered.progress_id + 9)
      throw new Error('Unbounded pick burst');
    const next = await model.refresh();
    next.resolveSelection(hit.selection);
    let invalid = 0;
    try {
      viewer.selectionFromHit(hit);
    } catch {
      invalid++;
    }
    try {
      frame.pick(x, y);
    } catch {
      invalid++;
    }
    if (invalid !== 2) throw new Error('Refresh kept a stale frame or hit');
  });
  await page.waitForFunction(() => window.explored.some((hits) => hits.length === 2), null, {
    timeout: 5000,
  });
  await page.waitForFunction(
    () => {
      const rows = document.querySelectorAll('#history .golf-history-exploration');
      return (
        rows[0]?.textContent.includes('Browser refresh') &&
        [...rows].some(
          (row) => row.textContent.includes('Browser pick') && row.textContent.includes('2 picked'),
        )
      );
    },
    null,
    { timeout: 5000 },
  );
  const finalView = await page.evaluate(() => JSON.stringify(window.stageViewer.getView()));
  if (initialView !== finalView) throw new Error('Explorer moved the user camera');
  // Reusing a consumed link and reloading without its fragment give the same recovery advice.
  await explorer.goto('about:blank');
  await explorer.goto(process.env.GOLF_EXPLORER_URL);
  for (let attempt = 0; attempt < 2; attempt++) {
    if (attempt) await explorer.reload();
    const advice = await explorer.evaluate(() =>
      window.golf.ready.then(
        () => '',
        (e) => e.message,
      ),
    );
    if (!advice.includes('Run golf explore again'))
      throw new Error('Missing single-tab recovery advice');
  }
  await explorer.close();
  const sectionButton = page
    .locator('#stage .golf-view-cube')
    .last()
    .getByRole('button', { name: 'Section', exact: true });
  const sectionResponse = (matches) =>
    page.waitForResponse((response) => {
      if (new URL(response.url()).pathname !== '/event' || response.request().method() !== 'POST')
        return false;
      const event = response.request().postDataJSON();
      return (
        event?.action === 'selection' &&
        event.value?.format === 6 &&
        matches(event.value.sections[0])
      );
    });
  const adding = sectionResponse((section) => section?.on === true);
  await sectionButton.click();
  const added = await adding;
  if (!added.ok()) throw new Error(`server refused section-only record: ${await added.text()}`);
  const initial = added.request().postDataJSON().value;
  if (
    initial.groups.length ||
    initial.tree.selected ||
    initial.tree.hidden.length ||
    initial.revisions
  )
    throw new Error(`expected section-only record: ${JSON.stringify(initial)}`);
  // The section handle sits at the model centre in the initial fitted view.
  const canvas = await page.locator('#stage canvas').boundingBox();
  if (!canvas) throw new Error('built model has no canvas');
  const x = canvas.x + canvas.width / 2;
  const y = canvas.y + canvas.height / 2;
  const moving = sectionResponse(
    (section) =>
      section?.on && JSON.stringify(section.plane) !== JSON.stringify(initial.sections[0].plane),
  );
  await page.mouse.move(x, y);
  await page.mouse.down();
  await page.mouse.move(x + 25, y + 15, { steps: 6 });
  await page.mouse.up();
  const moved = await moving;
  if (!moved.ok()) throw new Error('server refused moved section');
  const plane = moved.request().postDataJSON().value.sections[0].plane;
  const turningOff = sectionResponse((section) => section?.on === false);
  await sectionButton.click();
  const off = await turningOff;
  if (
    !off.ok() ||
    JSON.stringify(off.request().postDataJSON().value.sections[0].plane) !== JSON.stringify(plane)
  )
    throw new Error('off section did not retain its plane');
  await page.mouse.click(x, y);
  for (
    let attempt = 0;
    attempt < 50 &&
    !posts.some((value) => value?.groups?.some((group) => group.entities.length === 1));
    attempt++
  )
    await page.waitForTimeout(100);
  if (!posts.some((value) => value?.groups?.some((group) => group.entities.length === 1)))
    throw new Error(`face selection not posted: ${JSON.stringify(posts)}; ${errors.join('; ')}`);
  const reference = page
    .locator('#stage .golf-view-cube')
    .last()
    .getByRole('button', { name: 'References' });
  await reference.click();
  await page.mouse.click(x, y);
  for (
    let attempt = 0;
    attempt < 50 &&
    !posts.some((value) =>
      value?.groups?.some(
        (group) =>
          group.entities.length === 1 && group.references.some((ref) => ref.kind === 'point'),
      ),
    );
    attempt++
  )
    await page.waitForTimeout(100);
  const selected = posts.findLast((value) =>
    value?.groups?.some(
      (group) =>
        group.entities.length === 1 && group.references.some((ref) => ref.kind === 'point'),
    ),
  );
  if (!selected)
    throw new Error(`point was not posted: ${JSON.stringify(posts)}; ${errors.join('; ')}`);
  for (let attempt = 0; attempt < 50 && replies.length < posts.length; attempt++)
    await page.waitForTimeout(100);
  if (!replies.includes(200))
    throw new Error(`server refused selection: ${JSON.stringify(replies)}`);
  if (
    selected.format !== 6 ||
    selected.sections[0]?.name !== 'user' ||
    selected.sections[0]?.on !== false ||
    JSON.stringify(selected.sections[0].plane) !== JSON.stringify(plane)
  )
    throw new Error(`picked selection lost the off section: ${JSON.stringify(selected)}`);
  console.log(JSON.stringify(selected));
}
