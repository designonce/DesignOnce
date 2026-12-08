// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The live page captures a render of a saved model it does not show (`golf render --model`) in a
// second viewer out of sight, and keeps showing its own model, styles and camera. Many renders in a
// row leave the page's own viewer drawing.

const check = (ok, what) => {
  if (!ok) throw new Error(what);
};
const until = async (test, what, ms = 30000) => {
  const start = performance.now();
  while (!test()) {
    if (performance.now() - start > ms) throw new Error(`timed out: ${what}`);
    await new Promise((r) => setTimeout(r, 50));
  }
};

const posted = [];
let progressId = 0;
const streams = [];
class FakeEventSource {
  static OPEN = 1;
  constructor(url) {
    this.url = url;
    this.readyState = 0;
    this.listeners = new Map();
    streams.push(this);
    setTimeout(() => {
      this.readyState = FakeEventSource.OPEN;
      this.onopen?.();
    }, 0);
  }
  addEventListener(name, listener) {
    this.listeners.set(name, listener);
  }
  close() {
    this.readyState = 2;
  }
}
window.EventSource = FakeEventSource;
const state = {
  threads: [
    {
      id: 0,
      title: 'Another model',
      message: 'Renders a saved model',
      links: {},
      closing_links: {},
      started: Date.now() / 1000 - 30,
      closed: null,
      version: null,
      presentation: {},
      closing_version: null,
      summary: null,
      questions: [],
      activity: [],
    },
  ],
  current_version: 1,
  user_answers: [],
  agent_waiting: false,
  progress_id: 0,
};
const publishThread = () => {
  const record = { schema: 1, id: ++progressId, type: 'thread_closed', data: state.threads[0] };
  state.progress_id = progressId;
  for (const stream of streams)
    if (stream.readyState === FakeEventSource.OPEN)
      stream.listeners.get('progress')?.({ data: JSON.stringify(structuredClone(record)) });
};

const fixture = await (await fetch('/assembly.golf-transfer')).arrayBuffer();
const modelRequests = [];
const realFetch = window.fetch.bind(window);
window.fetch = async (input, init) => {
  const url = new URL(String(input), location.href);
  const name = url.pathname.split('/').pop();
  if (name === 'state')
    return new Response(JSON.stringify(state), { headers: { 'Content-Type': 'application/json' } });
  if (name === 'event') {
    posted.push(JSON.parse(init.body));
    return new Response('{}', { headers: { 'Content-Type': 'application/json' } });
  }
  if (url.pathname.includes('/render-models/')) {
    modelRequests.push(name);
    return new Response(fixture);
  }
  if (name === '1.golf-transfer') return new Response(fixture);
  if (name.endsWith('.golf-transfer'))
    return new Response('Version is not recorded', { status: 404 });
  return realFetch(input, init);
};

const SIZE = [200, 150];
const captures = () => posted.filter((e) => e.action === 'capture');
const pixels = async (image) => {
  const bitmap = await createImageBitmap(await (await fetch(image)).blob());
  const canvas = new OffscreenCanvas(bitmap.width, bitmap.height).getContext('2d');
  canvas.drawImage(bitmap, 0, 0);
  return canvas.getImageData(0, 0, bitmap.width, bitmap.height);
};
/** Pixels that differ from the corner pixel, the background. */
const drawn = (image) => {
  const corner = image.data.slice(0, 3);
  let n = 0;
  for (let i = 0; i < image.data.length; i += 4)
    if (corner.some((v, k) => Math.abs(v - image.data[i + k]) > 12)) n += 1;
  return n;
};
const activity = (fields) => {
  const id = state.threads[0].activity.length;
  state.threads[0].activity.push({
    id,
    started: Date.now() / 1000 - 2,
    finished: Date.now() / 1000 - 1,
    arguments: {},
    presentation: {},
    error: false,
    ...fields,
  });
  publishThread();
  return id;
};

try {
  const html = await (await fetch('/live.html')).text();
  const page = new DOMParser().parseFromString(html, 'text/html');
  page.body.querySelector('script').remove();
  document.body.replaceChildren(...page.body.children);
  await import('/live.js');
  await until(() => posted.some((e) => e.action === 'ready'), 'the page says it is ready');
  await until(() => streams.at(-1)?.readyState === FakeEventSource.OPEN, 'event stream opens');

  // The page shows version 1 of the user's model, with a part faint, from a camera the user set.
  activity({ tool: 'build', version: 1, result: {} });
  await until(() => window.live.model, 'the page shows its model');
  await window.live.pending;
  const { viewer, model } = window.live;
  const block = model.children.find((instance) => instance.name === 'block');
  block.style({ opacity: 0.4 });
  viewer.camera.set({ position: [200, -150, 120], target: [5, 0, 0], up: [0, 0, 1] });
  const pose = () =>
    JSON.stringify([
      viewer.camera.position.toArray(),
      viewer.camera.target.toArray(),
      viewer.camera.height,
      viewer.camera.zoom,
    ]);
  const camera = pose();
  const status = document.querySelector('#model-status').textContent;
  const canvases = document.querySelectorAll('canvas').length;
  const before = await viewer.capture({ width: SIZE[0], height: SIZE[1] });

  // `golf render --model build/other`: only the pin, from two views.
  const fingerprint = 'f'.repeat(64);
  const id = activity({
    tool: 'render',
    awaits_capture: true,
    // Playwright's browser is headless: golf-live gives it renders no user's page drew.
    headless_capture: true,
    result: {
      artifact: 'build/other',
      model_fingerprint: fingerprint,
      resolved_render: { parts: ['pin'], views: ['top', 'iso'], size: SIZE, highlight: {} },
    },
    presentation: { artifact: 'build/other', fingerprint, parts: ['pin'] },
  });
  await until(() => captures().length > 0, 'the saved model is captured');
  const sent = captures().at(-1);
  check(!sent.error, `the saved model is captured without error: ${sent.error}`);
  check(sent.thread === 0 && sent.activity === id, 'the capture is for the render');
  check(
    JSON.stringify(modelRequests) === JSON.stringify([`0-${id}.golf-transfer`]),
    `the page asks golf-live once for the render's model: ${modelRequests}`,
  );
  check(sent.images.length === 2, `one image a view: ${sent.images.length}`);
  for (const image of sent.images) {
    const picture = await pixels(image);
    check(
      picture.width === SIZE[0] && picture.height === SIZE[1],
      `each image is the size asked for: ${picture.width} × ${picture.height}`,
    );
    check(drawn(picture) > 50, `the pin is drawn: ${drawn(picture)} pixels`);
  }
  await window.live.pending;

  // The page shows what it showed before.
  check(window.live.model === model, 'the page keeps its model');
  check(window.live.version === 1, `the page keeps version 1: ${window.live.version}`);
  check(block.style()?.opacity === 0.4, 'the faint part the user set stays faint');
  check(pose() === camera, 'the camera stays where the user put it');
  check(
    document.querySelector('#model-status').textContent === status,
    `the status is unchanged: ${document.querySelector('#model-status').textContent}`,
  );
  // The second viewer is kept for the next render.
  const kept = document.querySelectorAll('canvas').length;
  check(kept > canvases, 'the page keeps its second viewer');
  const after = await viewer.capture({ width: SIZE[0], height: SIZE[1] });
  const [a, b] = [
    await pixels(URL.createObjectURL(before)),
    await pixels(URL.createObjectURL(after)),
  ];
  let changed = 0;
  for (let i = 0; i < a.data.length; i += 4)
    if ([0, 1, 2].some((k) => Math.abs(a.data[i + k] - b.data[i + k]) > 12)) changed += 1;
  check(changed === 0, `the page's view is drawn as before: ${changed} pixels differ`);

  // Twenty renders more, as an agent makes them one after another: each is drawn, and the page's
  // viewer keeps its WebGL context and draws its model as before.
  const lost = [];
  for (const canvas of document.querySelectorAll('canvas'))
    canvas.addEventListener('webglcontextlost', () => lost.push(canvas));
  for (let n = 0; n < 20; n += 1) {
    const before = captures().length;
    const next = activity({
      tool: 'render',
      awaits_capture: true,
      // Playwright's browser is headless: golf-live gives it renders no user's page drew.
      headless_capture: true,
      result: {
        artifact: 'build/other',
        model_fingerprint: fingerprint,
        resolved_render: { parts: ['pin'], views: ['iso'], size: SIZE, highlight: {} },
      },
      presentation: { artifact: 'build/other', fingerprint, parts: ['pin'] },
    });
    await until(() => captures().length > before, `render ${n + 1} is captured`);
    const capture = captures().at(-1);
    check(capture.activity === next && !capture.error, `render ${n + 1}: ${capture.error}`);
    check(drawn(await pixels(capture.images[0])) > 50, `render ${n + 1} draws the pin`);
  }
  await window.live.pending;
  check(lost.length === 0, `no viewer lost its WebGL context: ${lost.length}`);
  check(document.querySelectorAll('canvas').length === kept, 'the renders share one second viewer');
  const last = await pixels(
    URL.createObjectURL(await viewer.capture({ width: SIZE[0], height: SIZE[1] })),
  );
  let moved = 0;
  for (let i = 0; i < a.data.length; i += 4)
    if ([0, 1, 2].some((k) => Math.abs(a.data[i + k] - last.data[i + k]) > 12)) moved += 1;
  check(moved === 0, `the page's view is drawn as before the renders: ${moved} pixels differ`);
  window.__result = { ok: true };
} catch (error) {
  window.__result = { ok: false, error: String(error?.stack ?? error) };
}
