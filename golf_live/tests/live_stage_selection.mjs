// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

import { createRequire } from 'node:module';
import { resolve } from 'node:path';

const require = createRequire(import.meta.url);
const { chromium } = require(resolve(process.env.PLAYWRIGHT_MODULE));
const browser = await chromium.launch({ headless: true });
try {
  const page = await browser.newPage({ viewport: { width: 800, height: 600 } });
  const errors = [];
  page.on('pageerror', (error) => errors.push(error.message));
  const posts = [];
  const replies = [];
  page.on('response', (response) => {
    if (new URL(response.url()).pathname === '/event' &&
        response.request().postDataJSON()?.action === 'selection')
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
  await page.goto(process.argv[2]);
  await page.waitForFunction(() => document.querySelector('#stage')?.dataset.models === '1', null, {
    timeout: 30000,
  });
  const canvas = await page.locator('#stage canvas').boundingBox();
  if (!canvas) throw new Error('built model has no canvas');
  const x = canvas.x + canvas.width / 2;
  const y = canvas.y + canvas.height / 2;
  await page.mouse.click(x, y);
  for (let attempt = 0; attempt < 50 && !posts.some((value) =>
    value?.groups?.some((group) => group.faces.length === 1)); attempt++)
    await page.waitForTimeout(100);
  if (!posts.some((value) => value?.groups?.some((group) => group.faces.length === 1)))
    throw new Error(`face selection not posted: ${JSON.stringify(posts)}; ${errors.join('; ')}`);
  const reference = page.locator('#stage .golf-view-cube').last().getByRole('button', { name: 'References' });
  await reference.click();
  await page.mouse.click(x, y);
  for (let attempt = 0; attempt < 50 && !posts.some((value) =>
    value?.groups?.some((group) => group.faces.length === 1 &&
      group.references.some((ref) => ref.kind === 'point'))); attempt++)
    await page.waitForTimeout(100);
  const selected = posts.findLast((value) => value?.groups?.some((group) =>
    group.faces.length === 1 && group.references.some((ref) => ref.kind === 'point')));
  if (!selected) throw new Error(`point was not posted: ${JSON.stringify(posts)}; ${errors.join('; ')}`);
  for (let attempt = 0; attempt < 50 && replies.length < posts.length; attempt++)
    await page.waitForTimeout(100);
  if (!replies.includes(200)) throw new Error(`server refused selection: ${JSON.stringify(replies)}`);
  console.log(JSON.stringify(selected));
} finally {
  await browser.close();
}
