// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

const check = (condition, message) => {
  if (!condition) throw new Error(message);
};
const until = async (condition, message) => {
  for (let attempt = 0; attempt < 200; attempt++) {
    if (condition()) return;
    await new Promise((resolve) => setTimeout(resolve, 50));
  }
  throw new Error(`Timed out: ${message}`);
};
/** Drive a deployed, live Site with one model and no revision report. No endpoint is mocked. */
export async function realSiteSelection(page, { url, writeKey }) {
  await page.goto(url);
  await page.waitForFunction(() => document.querySelector('#stage canvas, #viewport canvas'));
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
  await page.waitForFunction(
    () => document.querySelector('#stage, #viewport')?.dataset.models === '1' || window.live?.model,
  );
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
// PLAYWRIGHT_MODULE. The default browser target below exercises the saved, offline Site.
if (typeof window === 'undefined' && process.env.GOLF_TEST_SITE_URL) {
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

if (typeof window !== 'undefined')
  try {
    const realFetch = window.fetch.bind(window);
    const posts = [];
    const copied = [];
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: {
        writeText: async (text) => {
          copied.push(text);
        },
      },
    });
    const transfer = await (await realFetch('/assembly.golf-transfer')).arrayBuffer();
    const digest = [...new Uint8Array(await crypto.subtle.digest('SHA-256', transfer))]
      .map((byte) => byte.toString(16).padStart(2, '0'))
      .join('');
    window.fetch = async (input, init) => {
      const path = new URL(String(input), location.href).pathname;
      if (path.endsWith(`/api/blobs/${digest}`)) return new Response(transfer);
      if (path.endsWith('/state.json'))
        return new Response(
          JSON.stringify({
            generation: 'site-test',
            current_version: 1,
            progress_id: 1,
            blobs: { models: { 1: digest } },
            threads: [
              {
                id: 1,
                title: 'Bracket findings',
                message: 'Geometry notes',
                links: {},
                version: 1,
                closing_version: 1,
                started: Date.now() / 1000,
                closed: Date.now() / 1000,
                summary: 'Check this face in the main chat',
                questions: [
                  { text: 'Which face?', options: ['Front', 'Back'], answer: null, links: {} },
                ],
                activity: [
                  {
                    id: 0,
                    tool: 'note',
                    version: null,
                    arguments: {
                      message: 'Look here and reply in chat',
                      ask_in_chat: true,
                      links: {},
                    },
                    presentation: {},
                    finished: Date.now() / 1000,
                  },
                ],
              },
            ],
          }),
          { headers: { 'Content-Type': 'application/json' } },
        );
      if (path.endsWith('/api/events'))
        return new Response(JSON.stringify({ events: [] }), {
          headers: { 'Content-Type': 'application/json' },
        });
      if (path.endsWith('/event') || path.endsWith('/api/selection')) {
        posts.push({ path, init });
        throw new Error(`Site page posted ${path}`);
      }
      return realFetch(input, init);
    };
    const html = await (await realFetch('/live.html')).text();
    const page = new DOMParser().parseFromString(html, 'text/html');
    page.body.querySelector('script').remove();
    document.documentElement.dataset.liveMode = 'site';
    document.body.replaceChildren(...page.body.children);
    await import('/live.js');
    await until(
      () => document.body.textContent.includes('Bracket findings'),
      'Site findings render',
    );
    check(
      !document.querySelector('#selection-controls').hidden,
      'selection controls appear near the viewer',
    );
    await until(() => window.live.model, 'Site model loads');
    await until(
      () => document.querySelector('aside pre')?.textContent.includes('golf_runtime'),
      'static page has a copyable runtime record',
    );
    const renderer = window.live.viewer.three.renderer;
    const draw = renderer.render.bind(renderer);
    renderer.render = () => {
      throw new Error('Static page frame failed');
    };
    window.live.viewer.redraw();
    await until(
      () => document.querySelector('aside pre')?.textContent.includes('Static page frame failed'),
      'static page reports a failed frame',
    );
    check(
      document.querySelector('aside pre').textContent.includes('Renderer stage failed:'),
      'static page failure has the renderer instructions',
    );
    renderer.render = draw;
    window.live.viewer.redraw();
    const part = window.live.model.children.find((item) => item.faceIds?.length);
    const face = part?.faceIds.find((id) => id.startsWith('Face('));
    check(face, 'Site model has a real face');
    window.live.viewer.select(part.faces(face));
    await until(
      () =>
        document
          .querySelector('.golf-controls-hint')
          ?.textContent.includes('Ctrl + C: Copy selection'),
      'copy hint appears',
    );
    check(
      document.querySelector('#selection-status').textContent.includes('copy and paste into chat'),
      'Site selection status names the paste route',
    );
    document.dispatchEvent(
      new KeyboardEvent('keydown', { key: 'c', ctrlKey: true, bubbles: true, cancelable: true }),
    );
    await until(() => copied.length > 0, 'Site selection copies a line');
    check(copied[0].includes(`${part.part.name} ${face}`), 'Site line contains the picked face');
    check(
      document.querySelector('#viewport .golf-section-panel').getClientRects().length === 0,
      'the Section dialog stays closed while hosted findings appear',
    );
    check(
      !document
        .querySelector('#live-cards')
        .querySelector('.question, .choices, textarea, input, #questions-label'),
      'unanswered questions have no card, choice or text input',
    );
    check(
      !document.body.textContent.includes('YOUR INPUT NEEDED') &&
        !document.body.textContent.includes('Awaiting answer'),
      'no answer history prompts',
    );
    check(!document.querySelector('.send-answer') && posts.length === 0, 'no answer post');
    check(
      document.body.textContent.includes('Reply in the main chat.'),
      'chat geometry note stays',
    );
    window.live.viewer.select(null);
    const sectionButton = document.querySelector('button[aria-label="Section"]');
    sectionButton.click();
    const offset = document.querySelector('[aria-label="Section offset"]');
    offset.value = String((Number(offset.min) + Number(offset.max)) / 3);
    offset.dispatchEvent(new Event('input', { bubbles: true }));
    offset.dispatchEvent(new Event('change', { bubbles: true }));
    const plane = window.live.viewer.userSectionState.plane;
    sectionButton.click();
    await until(
      () => document.querySelector('#selection-status').textContent.startsWith('1 section:'),
      'static Site offers the section-only copy',
    );
    const beforeCopy = copied.length;
    document.dispatchEvent(
      new KeyboardEvent('keydown', { key: 'c', ctrlKey: true, bubbles: true, cancelable: true }),
    );
    await until(() => copied.length > beforeCopy, 'static Site copies the off section');
    const value = JSON.parse(copied.at(-1).split('\n').at(-1)).golf_selection;
    check(
      value.format === 5 &&
        value.groups.length === 0 &&
        value.sections[0].on === false &&
        JSON.stringify(value.sections[0].plane) === JSON.stringify(plane),
      'static Site copy retains the off plane',
    );
    check(
      copied.at(-1).includes('Section "user" (user, off):'),
      'section has a readable copy line',
    );
    check(posts.length === 0, 'static Site does not post section state');
    window.__result = { ok: true };
  } catch (error) {
    window.__result = { ok: false, error: String(error?.stack ?? error) };
  }
