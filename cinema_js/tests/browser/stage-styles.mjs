// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// The stage captures renders whose request golf-live resolved from the script's display record and
// its parts' styles: faint, hidden and opaque parts, highlights by part, a display view and a section
// view with its ghost, hidden edges, and a sheet of two views.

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
  activities: [],
  progress_id: 0,
};
/** Sends the newest render as golf-live does when it finishes. */
const publishRender = () => {
  const record = {
    schema: 1,
    id: ++progressId,
    type: 'activity_finished',
    data: { activity: state.activities.at(-1) },
  };
  state.progress_id = progressId;
  for (const stream of streams)
    if (stream.readyState === FakeEventSource.OPEN)
      stream.listeners.get('progress')?.({ data: JSON.stringify(structuredClone(record)) });
};

const fixture = await (await fetch('/assembly.golf-transfer')).arrayBuffer();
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
  if (url.pathname.startsWith('/render-models/')) return new Response(fixture);
  if (url.pathname === '/golf/project.json')
    return new Response(JSON.stringify({ models: {}, reports: {} }), {
      headers: { 'Content-Type': 'application/json' },
    });
  return realFetch(input, init);
};

const SIZE = [200, 150];
const captures = () => posted.filter((e) => e.action === 'capture');
/** Adds a finished render whose result is `resolved`, and gives the page's capture as pixels. */
async function render(resolved) {
  const id = state.activities.length;
  state.activities.push({
    id,
    tool: 'render',
    started: Date.now() / 1000 - 2,
    finished: Date.now() / 1000 - 1,
    arguments: {},
    result: {
      artifact: 'build/stand',
      model_fingerprint: 'f'.repeat(64),
      resolved_render: { size: SIZE, ...resolved },
    },
    presentation: {},
    error: false,
    awaits_capture: true,
    // The test's browser is headless: golf-live gives it renders no user's page drew.
    headless_capture: true,
  });
  const before = captures().length;
  publishRender();
  await until(() => captures().length > before, `render ${id} is captured`);
  const sent = captures().at(-1);
  check(!sent.error, `render ${id} is captured without error: ${sent.error}`);
  check(sent.activity === id, `the capture is for render ${id}`);
  return Promise.all(
    sent.images.map(async (image) => {
      const bitmap = await createImageBitmap(await (await fetch(image)).blob());
      const canvas = new OffscreenCanvas(bitmap.width, bitmap.height).getContext('2d');
      canvas.drawImage(bitmap, 0, 0);
      return canvas.getImageData(0, 0, bitmap.width, bitmap.height);
    }),
  );
}
const pixel = (image, x, y) => [
  ...image.data.slice((y * image.width + x) * 4, (y * image.width + x) * 4 + 3),
];
const differs = (a, b) => a.some((v, i) => Math.abs(v - b[i]) > 12);
const changed = (a, b) => {
  let count = 0;
  for (let i = 0; i < a.data.length; i += 4)
    if (differs([...a.data.slice(i, i + 3)], [...b.data.slice(i, i + 3)])) count += 1;
  return count;
};
const count = (image, test) => {
  let n = 0;
  for (let i = 0; i < image.data.length; i += 4) if (test(...image.data.slice(i, i + 3))) n += 1;
  return n;
};
const orange = (r, g, b) => r > 100 && r > g * 1.4 && g > b * 1.3;
const sand = (r, _g, b) => r > 100 && b / r > 0.8 && b / r < 0.95;

try {
  const html = await (await realFetch('/stage.html')).text();
  const page = new DOMParser().parseFromString(html, 'text/html');
  page.body.querySelector('script').remove();
  document.body.replaceChildren(...page.body.children);
  await import('/stage.js');
  await until(() => posted.some((e) => e.action === 'ready'), 'the page says it is ready');
  await until(() => streams.at(-1)?.readyState === FakeEventSource.OPEN, 'event stream opens');

  // The block (60 × 40 × 20) has a hole the pin (radius 8) stands in; both are centred on z.
  const parts = ['block', 'pin'];
  const frame_box = [-35, -25, -30, 35, 25, 40];
  // From the display record's top view: the pin in the middle, the block at (40, 75).
  const [plain] = await render({ parts, views: ['top'], frame_box, highlight: {} });
  // The block's face ids, from the same model in a viewer of the test's own.
  const { createViewer } = await import('/dist/cinema.js');
  const holder = document.createElement('div');
  holder.style.cssText = 'position:fixed;left:-400px;top:0;width:200px;height:150px';
  document.body.append(holder);
  const reader = createViewer(holder, { kernel: 'worker', preloadKernel: false });
  const loaded = await reader.load(new Uint8Array(fixture));
  const block = loaded.children.find((instance) => instance.name === 'block');
  check(block?.faceIds.length > 0, 'the block has CAD face ids');
  const top = [...block.faceIds];
  reader.dispose();
  holder.remove();

  // A part the script showed faint.
  const [faint] = await render({
    parts,
    views: ['top'],
    frame_box,
    faint: ['block'],
    highlight: {},
  });
  check(
    differs(pixel(faint, 40, 75), pixel(plain, 40, 75)),
    `the faint block is drawn see-through: ${pixel(faint, 40, 75)} against ${pixel(plain, 40, 75)}`,
  );

  // A part the script hid: the block's hole shows the background behind it.
  const [hidden] = await render({
    parts,
    views: ['top'],
    frame_box,
    hidden: ['pin'],
    highlight: {},
  });
  check(
    differs(pixel(hidden, 100, 75), pixel(plain, 100, 75)) &&
      !differs(pixel(hidden, 40, 75), pixel(plain, 40, 75)),
    `the hidden pin is not drawn, and the block is: ${pixel(hidden, 100, 75)}`,
  );

  // Highlights the script set on a part, which golf-live sends with that part faint.
  const [marked] = await render({
    parts,
    views: ['iso'],
    frame_box,
    faint: ['block'],
    highlight: { block: top },
  });
  check(
    count(marked, orange) > 10,
    `the part's highlighted faces are drawn: ${count(marked, orange)}`,
  );
  // The same highlights on a part the script showed opaque.
  const [solid] = await render({
    parts,
    views: ['iso'],
    frame_box,
    opaque: ['block'],
    highlight: { block: top },
  });
  check(
    count(solid, orange) > 10,
    `the opaque part's highlights are drawn: ${count(solid, orange)}`,
  );
  // With one face highlighted, the block's other faces are faint, or solid when it is opaque.
  const one = { block: [top[0]] };
  const [oneFaint] = await render({
    parts,
    views: ['iso'],
    frame_box,
    faint: ['block'],
    highlight: one,
  });
  const [oneSolid] = await render({
    parts,
    views: ['iso'],
    frame_box,
    opaque: ['block'],
    highlight: one,
  });
  check(changed(oneSolid, oneFaint) > 100, 'the opaque part is drawn solid, not faint');

  // The display record's section view and its ghost, with the edges behind faces.
  const section = [[0, 0, -1, 0]];
  const [cut] = await render({ parts, views: ['iso'], frame_box, section, highlight: {} });
  check(count(cut, sand) > 10, `the section view is capped: ${count(cut, sand)}`);
  const [ghost] = await render({
    parts,
    views: ['iso'],
    frame_box,
    section,
    section_ghost: true,
    highlight: {},
  });
  check(changed(ghost, cut) > 100, 'the section ghost draws what the section leaves out');
  const [plainIso] = await render({ parts, views: ['iso'], frame_box, highlight: {} });
  const [edges] = await render({
    parts,
    views: ['iso'],
    frame_box,
    show_hidden_edges: true,
    highlight: {},
  });
  check(changed(edges, plainIso) > 20, 'the edges behind faces are drawn');

  // A sheet of the two section views golf-live resolved.
  const sheet = await render({
    parts,
    views: [
      [0, 0, 1],
      [0.5, 0.5, 1],
    ],
    frame_box,
    section,
    sheet: true,
    highlight: {},
  });
  check(
    sheet.length === 1 && sheet[0].width === SIZE[0] * 2 && sheet[0].height === SIZE[1],
    `the sheet tiles both views: ${sheet.map((image) => [image.width, image.height])}`,
  );
  window.__result = { ok: true };
} catch (error) {
  window.__result = { ok: false, error: String(error?.stack ?? error) };
}
