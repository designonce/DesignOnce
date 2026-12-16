// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

const check = (condition, message) => {
  if (!condition) throw new Error(message);
};
/** Drive a deployed, live Site with one model and no revision report. No endpoint is mocked. */
export async function realSiteSelection(page, { url, writeKey }) {
  await page.goto(url);
  await page.waitForFunction(() => document.querySelector('#stage canvas'));
  const sectionButton = page.getByRole('button', { name: 'Section', exact: true }).last();
  const waitForSection = (matches) =>
    page.waitForResponse((response) => {
      if (
        new URL(response.url()).pathname !== '/api/selection' ||
        response.request().method() !== 'POST'
      )
        return false;
      const value = response.request().postDataJSON();
      return value?.format === 5 && matches(value.sections[0]);
    });
  const readPosted = async (response) => {
    check(response.ok(), `Site refused section: HTTP ${response.status()}`);
    const expected = response.request().postDataJSON();
    const read = await page.request.get(new URL('/api/selection', url).href, {
      headers: { 'X-Golf-Write-Key': writeKey },
    });
    check(read.ok(), `Site selection read: HTTP ${read.status()}`);
    const stored = (await read.json()).golf_selection;
    check(
      JSON.stringify(stored) === JSON.stringify(expected),
      'real Site reads back the posted section',
    );
    check(
      stored.groups.length === 0 &&
        stored.tree.selected === null &&
        stored.tree.hidden.length === 0 &&
        stored.revisions === null,
      'real Site stores a section-only record',
    );
    return stored.sections[0];
  };
  // A visible canvas can precede usable bounds, so wait for the model acknowledgement first.
  await page.waitForFunction(() => document.querySelector('#stage')?.dataset.models === '1');
  const added = waitForSection((section) => section?.name === 'user' && section.on === true);
  await sectionButton.click();
  const initial = await readPosted(await added);
  const slider = page.getByRole('slider', { name: 'Section offset', exact: true }).last();
  const box = await slider.boundingBox();
  check(box, 'Site section offset slider is visible');
  const changed = waitForSection(
    (section) => section?.on && JSON.stringify(section.plane) !== JSON.stringify(initial.plane),
  );
  await page.mouse.move(box.x + box.width * 0.5, box.y + box.height / 2);
  await page.mouse.down();
  await page.mouse.move(box.x + box.width * 0.7, box.y + box.height / 2, { steps: 6 });
  await page.mouse.up();
  const moved = await readPosted(await changed);
  const off = waitForSection((section) => section?.on === false);
  await sectionButton.click();
  const remembered = await readPosted(await off);
  check(
    JSON.stringify(remembered.plane) === JSON.stringify(moved.plane),
    'real Site keeps the off plane',
  );
  return remembered;
}

// Run against an approved deployed Site with GOLF_TEST_SITE_URL, GOLF_TEST_SITE_WRITE_KEY and
// PLAYWRIGHT_MODULE. site-stage.mjs tests the saved, offline Site.
if (process.env.GOLF_TEST_SITE_URL) {
  const { createRequire } = await import('node:module');
  const { resolve } = await import('node:path');
  const { chromium } = createRequire(import.meta.url)(resolve(process.env.PLAYWRIGHT_MODULE));
  const browser = await chromium.launch({ headless: true });
  try {
    const page = await browser.newPage({ viewport: { width: 800, height: 600 } });
    const section = await realSiteSelection(page, {
      url: process.env.GOLF_TEST_SITE_URL,
      writeKey: process.env.GOLF_TEST_SITE_WRITE_KEY,
    });
    console.log(JSON.stringify(section));
  } finally {
    await browser.close();
  }
}
