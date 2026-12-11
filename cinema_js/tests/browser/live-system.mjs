// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

const check = (ok, message) => {
  if (!ok) throw new Error(message);
};
const until = async (predicate, label) => {
  for (let i = 0; i < 240; i++) {
    if (predicate()) return;
    await new Promise((resolve) => setTimeout(resolve, 50));
  }
  throw new Error(`Timed out: ${label}`);
};
const realFetch = fetch.bind(window);
const recording = await (await realFetch('/system_recording_v1.json')).json();
// The file post is small; the recording itself can be larger than 200 KB.
recording.padding = 'a'.repeat(220000);
const bytes = new TextEncoder().encode(JSON.stringify(recording));
check(bytes.length > 200000, 'large recording fixture');
const digest = async (value) =>
  [...new Uint8Array(await crypto.subtle.digest('SHA-256', value))]
    .map((byte) => byte.toString(16).padStart(2, '0'))
    .join('');
const sha = await digest(bytes);
const file = { sha256: sha, bytes: bytes.length, format: 'golf-system-recording' };
const state = {
  threads: [],
  events: [],
  current_version: 1,
  progress_id: 0,
  generation: 'first',
  versions: [{ version: 1 }, { version: 2 }],
  posts: [{ name: 'simulation', version: 1, value: { file } }],
};
const posted = [];
const streams = [];
class FakeEventSource {
  static OPEN = 1;
  constructor() {
    this.listeners = new Map();
    streams.push(this);
    setTimeout(() => {
      this.readyState = FakeEventSource.OPEN;
      this.onopen?.();
    }, 0);
  }
  addEventListener(name, callback) {
    this.listeners.set(name, callback);
  }
  emit(name, data) {
    this.listeners.get(name)?.({ data: JSON.stringify(data) });
  }
  close() {
    this.readyState = 2;
  }
}
window.EventSource = FakeEventSource;
const transfer = await (await realFetch('/assembly.golf-transfer')).arrayBuffer();
window.fetch = async (input, init) => {
  const url = new URL(String(input), location.href);
  if (url.pathname === '/golf/project.json' && state.catalog)
    return new Response(JSON.stringify(state.catalog));
  if (url.pathname.startsWith('/golf/geometry/') || url.pathname.startsWith('/golf/overlays/'))
    return new Response(transfer);
  if (url.pathname.endsWith('/state')) return new Response(JSON.stringify(state));
  if (url.pathname.endsWith('/event')) {
    posted.push(JSON.parse(init.body));
    return new Response('{}');
  }
  if (url.pathname.endsWith(`/files/${sha}`)) return new Response(bytes);
  if (/\/\d+\.golf-transfer$/.test(url.pathname)) return new Response(transfer);
  return realFetch(input, init);
};
const html = await (await realFetch('/live.html')).text();
const page = new DOMParser().parseFromString(html, 'text/html');
page.body.querySelector('script').remove();
document.body.replaceChildren(...page.body.children);
await import('/live.js');
await until(() => window.live?.model, 'CAD version loads');
const cad = window.live.model;
const canvasCount = document.querySelectorAll('#viewport canvas').length;
await until(() => !document.querySelector('#simulation').hidden, 'simulation section appears');
await until(() => window.live.simulation, 'simulation component is ready');
check(window.live.simulation.playback === undefined, 'no automatic playback');
document.querySelector('#simulation-list button').click();
await until(() => window.live.simulation.playback, 'recording loads');
check(
  document.querySelectorAll('#viewport canvas').length === canvasCount,
  'simulation uses the existing viewer',
);
check(cad.hidden, 'CAD model hidden during simulation');
check(window.live.simulation.playback.models.size > 0, 'inline parts loaded');
check(
  document.querySelector('#simulation-status').textContent === recording.metadata.name,
  'recording title rendered as text',
);
const simulation = window.live.simulation.playback;
simulation.seek(simulation.endTime / 2);
check(simulation.currentTime > 0, 'can seek the recorded motion');
document.querySelector('#version-list button[data-version="2"]').click();
await until(() => window.live.version === 2, 'CAD choice loads');
check(!simulation.playing, 'CAD choice pauses playback');
check(
  [...simulation.models.values()].every((part) => part.hidden),
  'CAD choice hides playback',
);
check(!window.live.model.hidden, 'CAD choice shows the model');
// A capture must finish with the CAD model visible even if the user chooses a simulation.
const captureOriginal = window.live.viewer.capture.bind(window.live.viewer);
let finishCapture;
let captureStarted = false;
window.live.viewer.capture = async (options) => {
  captureStarted = true;
  const image = await captureOriginal(options);
  await new Promise((resolve) => {
    finishCapture = resolve;
  });
  return image;
};
const activity = {
  id: 1,
  tool: 'render',
  version: 2,
  started: Date.now() / 1000 - 1,
  finished: Date.now() / 1000,
  error: false,
  arguments: { views: ['iso'], size: [100, 80] },
  presentation: {},
};
streams.at(-1).emit('progress', {
  schema: 1,
  id: ++state.progress_id,
  type: 'thread_opened',
  data: { id: 1, message: 'Capture', version: 2, activity: [activity], questions: [] },
});
document.querySelector('#follow-versions').click();
await until(() => captureStarted && finishCapture, 'CAD capture starts');
document.querySelector('#simulation-list button').click();
check(!window.live.model.hidden, 'CAD stays visible during capture');
finishCapture();
window.live.viewer.capture = captureOriginal;
await until(() => window.live.model.hidden, 'simulation starts after capture');
check(
  posted.some((entry) => entry.action === 'capture' && entry.images?.length),
  'CAD capture sent',
);
await until(() => window.live.model.hidden, 'simulation can be shown again');
check(window.live.simulation.playback === simulation, 'returning does not reload the recording');
document.querySelector('#version-list button[data-version="2"]').click();
await until(() => !window.live.model.hidden, 'CAD shows again');
const bad = { ...file, sha256: 'f'.repeat(64) };
state.posts.push({ name: 'simulation', version: 2, value: { file: bad } });
streams.at(-1).emit('progress', {
  schema: 1,
  id: ++state.progress_id,
  type: 'content_posted',
  data: { name: 'simulation', version: 2, value: { file: bad } },
});
await until(() => document.querySelectorAll('#simulation-list button').length === 2, 'new post');
document.querySelector('#simulation-list button:last-child').click();
await until(
  () => /Simulation:/.test(document.querySelector('#simulation-status').textContent),
  'failed load is reported',
);
check(window.live.simulation.playback === simulation, 'failure keeps old playback');
streams.at(-1).emit('progress', {
  schema: 1,
  id: ++state.progress_id,
  type: 'content_posted',
  data: { name: 'alternate', value: { file: bad } },
});
await until(
  () => document.querySelectorAll('#simulation-list button').length === 3,
  'recordings under another post name appear',
);
document.querySelector('#simulation-list button:first-child').click();
await until(() => window.live.model.hidden, 'working playback is visible');
const working = window.live.simulation.playback;
document.querySelector('#simulation-list button:last-child').click();
await until(
  () => /Simulation:/.test(document.querySelector('#simulation-status').textContent),
  'alternate failure is reported',
);
check(window.live.simulation.playback === working, 'switching names keeps the working playback');
check(![...working.models.values()].every((part) => part.hidden), 'working parts remain visible');
// Local reset refreshes state through the same SSE reset path, without a new page publish.
state.generation = 'second';
state.posts = [];
streams.at(-1).emit('reset', {});
await until(
  () => document.querySelector('#simulation').hidden,
  'new generation clears the section',
);
check(window.live.simulation.playback === undefined, 'old generation playback removed');
check(
  posted.some((entry) => entry.action === 'ready'),
  'readiness unchanged',
);
check(
  posted.some((entry) => entry.action === 'ack'),
  'CAD acknowledgement unchanged',
);

const beforeCatalog = new Set(window.live.viewer.models.map((model) => model.name));
const identity = 'a'.repeat(64);
state.catalog = {
  default: 'stand',
  models: { stand: { fingerprint: identity, geometry: '/golf/geometry/stand.golf-transfer' } },
  reports: {
    sight: {
      status: 'complete',
      stale_inputs: [],
      summary: {},
      overlays: {
        marker: {
          model: 'stand',
          fingerprint: identity,
          geometry: '/golf/overlays/marker.golf-transfer',
        },
      },
    },
  },
};
state.generation = 'catalog';
state.posts = [{ name: 'catalog-simulation', value: { file } }];
streams.at(-1).emit('reset', {});
await until(
  () => window.live.viewer.models.filter((model) => !beforeCatalog.has(model.name)).length === 2,
  'catalog model and overlay load',
);
const catalogModels = window.live.viewer.models.filter((model) => !beforeCatalog.has(model.name));
check(window.live.model === undefined, 'project mode releases the old CAD model');
await until(() => document.querySelector('#simulation-list button'), 'catalog recording appears');
document.querySelector('#simulation-list button').click();
await until(
  () => window.live.simulation?.playback && catalogModels.every((model) => model.hidden),
  'playback hides catalog geometry',
);
window.live.simulation.hide();
await until(
  () => catalogModels.every((model) => !model.hidden),
  'closing playback restores the model and overlay',
);
window.__result = { ok: true };
