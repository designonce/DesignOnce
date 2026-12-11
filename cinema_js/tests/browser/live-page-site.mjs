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
  await until(() => document.body.textContent.includes('Bracket findings'), 'Site findings render');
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
    !document.querySelector('.question, .choices, textarea, input, #questions-label'),
    'unanswered questions have no card, choice or text input',
  );
  check(
    !document.body.textContent.includes('YOUR INPUT NEEDED') &&
      !document.body.textContent.includes('Awaiting answer'),
    'no answer history prompts',
  );
  check(!document.querySelector('.send-answer') && posts.length === 0, 'no answer post');
  check(document.body.textContent.includes('Reply in the main chat.'), 'chat geometry note stays');
  window.__result = { ok: true };
} catch (error) {
  window.__result = { ok: false, error: String(error?.stack ?? error) };
}
