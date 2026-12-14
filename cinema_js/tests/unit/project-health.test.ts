// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// biome-ignore-all lint/suspicious/noExplicitAny: these are deliberately small browser fakes.
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { test } from 'node:test';

const source = (
  await readFile(new URL('../../examples/components/viewer.js', import.meta.url), 'utf8')
)
  .replace(
    /import .* from '\.\.\/cinema.js';/,
    'const createViewer = () => { throw Error("unexpected create"); }; const createPresenter = () => {};',
  )
  .replace(
    /import .* from '\.\/selection.js';/,
    'const boundedRendererReason = e => String(e?.message ?? e); const rendererFailureMessage = e => `Renderer stage failed: ${' +
      'e}`; const runtimeAcknowledgement = () => () => {}; const shareSelection = () => ({dispose(){}});',
  )
  .replace(/import .* from '\.\/revisions.js';/, 'const createRevisions = () => {};');
const { openProjectViewer } = await import(
  `data:text/javascript;base64,${Buffer.from(source).toString('base64')}`
);
const tick = async () => {
  for (let i = 0; i < 5; i++) await new Promise(setImmediate);
};
function deferred() {
  let resolve!: (value: any) => void;
  let reject!: (error: Error) => void;
  const promise = new Promise<any>((a, b) => {
    resolve = a;
    reject = b;
  });
  return { promise, resolve, reject };
}
function fixture(host = 'artifact', catalog: any = { models: {}, reports: {} }) {
  const listeners = new Set<any>();
  const events: Record<string, (event: any) => void> = {};
  const writes: any[] = [];
  const stage: any = { id: 'stage', dataset: {}, removeAttribute() {}, after() {} };
  const feed: any = {
    host,
    resourceBase: 'https://example.invalid/',
    status: { kind: 'live' },
    state: { generation: 'g1', catalog_id: 'c1', catalog },
    subscribe(listener: any) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    url: (path: string) => `https://example.invalid/${path}`,
    projectGeometry: async (path: string) => path,
  };
  const viewer: any = {
    models: [],
    on(name: string, listener: any) {
      events[name] = listener;
    },
    camera: { fit() {} },
    redraw() {
      setImmediate(() => events.draw({ error: null }));
    },
    async load(path: string) {
      const model = {
        name: path,
        remove: async () => {
          viewer.models = viewer.models.filter((item: any) => item !== model);
        },
      };
      viewer.models.push(model);
      return model;
    },
  };
  const oldWindow = (globalThis as any).window;
  (globalThis as any).window = globalThis;
  const stop = openProjectViewer(stage, feed, {
    viewer,
    revisions: false,
    selection: () => ({ refresh() {}, dispose() {} }),
    acknowledge: (
      _version: any,
      catalogId: string,
      models: any,
      _count: any,
      renderer: any,
      generation: string,
    ) => writes.push({ catalogId, models, renderer, generation }),
  });
  return {
    stage,
    feed,
    viewer,
    events,
    writes,
    stop: () => {
      stop();
      (globalThis as any).window = oldWindow;
    },
    notify: (change: any) => {
      for (const listener of listeners) listener(feed, change);
    },
  };
}

test('ready requires a successful frame, and failed frames report failure', async () => {
  const f = fixture();
  try {
    await tick();
    assert.equal(f.writes.at(-1)?.renderer.status, 'ready');
    f.events.draw({ error: Error('GPU draw failed') });
    assert.equal(f.writes.at(-1)?.renderer.status, 'failed');
    f.events.draw({ error: null });
    assert.equal(f.writes.at(-1)?.renderer.status, 'ready');
  } finally {
    f.stop();
  }
});

test('hosted catalog failure is not hidden by a cached catalog', async () => {
  const f = fixture();
  try {
    await tick();
    f.notify({ type: 'error', source: 'catalog', error: Error('catalog checksum mismatch') });
    await tick();
    assert.equal(f.writes.at(-1)?.renderer.status, 'failed');
    f.notify({ type: 'snapshot' });
    await tick();
    assert.equal(f.writes.at(-1)?.renderer.status, 'failed');
  } finally {
    f.stop();
  }
});

test('artifact storage errors do not change renderer health or send failure instructions', async () => {
  const f = fixture();
  try {
    await tick();
    const before = f.writes.length;
    f.notify({ type: 'error', source: 'storage', error: Error('subscription permission denied') });
    await tick();
    assert.equal(f.writes.length, before);
    assert.equal(f.stage.dataset.renderer, 'ready');
    assert.equal(f.stage.dataset.rendererMessage, undefined);
  } finally {
    f.stop();
  }
});

test('an obsolete generation cannot acknowledge its failed load', async () => {
  const f = fixture('artifact', {
    models: { old: { geometry: 'old.transfer', fingerprint: 'a'.repeat(64) } },
    reports: {},
  });
  const load = deferred();
  f.viewer.load = () => load.promise;
  try {
    await tick();
    f.feed.state = { generation: 'g2', catalog_id: 'c2', catalog: { models: {}, reports: {} } };
    f.notify({ type: 'generation' });
    load.reject(Error('obsolete load'));
    await tick();
    assert.ok(
      !f.writes.some(
        (entry: any) => entry.generation === 'g2' && entry.renderer.error === 'obsolete load',
      ),
    );
  } finally {
    f.stop();
  }
});

test('an obsolete successful load is removed and cannot acknowledge the next catalog', async () => {
  const f = fixture('artifact', {
    models: { old: { geometry: 'old.transfer', fingerprint: 'a'.repeat(64) } },
    reports: {},
  });
  const load = deferred();
  let removed = 0;
  f.viewer.load = () => load.promise;
  try {
    await tick();
    f.feed.state = { generation: 'g2', catalog_id: 'c2', catalog: { models: {}, reports: {} } };
    f.notify({ type: 'generation' });
    load.resolve({
      name: 'old',
      remove: async () => {
        removed++;
      },
    });
    await tick();
    assert.equal(removed, 1);
    assert.ok(!f.writes.some((entry: any) => entry.generation === 'g2' && entry.models.old));
  } finally {
    f.stop();
  }
});

test('local health retries failed POSTs and never delivers a queued value after disposal', async () => {
  const oldFetch = globalThis.fetch;
  const posts: any[] = [];
  let fail = true;
  (globalThis as any).fetch = async (_url: any, options: any) => {
    if (!options?.body) return { ok: true, json: async () => ({ models: {}, reports: {} }) };
    posts.push(JSON.parse(options.body));
    if (posts.at(-1).renderer.status === 'failed' && fail) {
      fail = false;
      return { ok: false, status: 503 };
    }
    return { ok: true };
  };
  const f = fixture('local');
  try {
    await tick();
    f.events.contextchange({ lost: true });
    await new Promise((resolve) => setTimeout(resolve, 220));
    assert.equal(posts.filter((p) => p.renderer.status === 'failed').length, 2);
    f.events.contextchange({ lost: false });
    await tick();
    assert.equal(posts.at(-1).renderer.status, 'ready');
    f.stop();
    const count = posts.length;
    await new Promise((resolve) => setTimeout(resolve, 220));
    assert.equal(posts.length, count);
  } finally {
    (globalThis as any).fetch = oldFetch;
  }
});

test('teardown cancels a queued failure while a ready POST is pending', async () => {
  const oldFetch = globalThis.fetch;
  const first = deferred();
  const posts: any[] = [];
  (globalThis as any).fetch = async (_url: any, options: any) => {
    if (!options?.body) return { ok: true, json: async () => ({ models: {}, reports: {} }) };
    posts.push(JSON.parse(options.body));
    return posts.length === 1 ? first.promise : { ok: true };
  };
  const f = fixture('local');
  try {
    await tick();
    assert.equal(posts[0].renderer.status, 'ready');
    f.events.contextchange({ lost: true });
    f.stop();
    first.resolve({ ok: true });
    await tick();
    assert.equal(posts.length, 1);
  } finally {
    (globalThis as any).fetch = oldFetch;
  }
});

test('static Site gives a copyable structured health record without posting', async () => {
  const oldDocument = (globalThis as any).document;
  const oldFetch = globalThis.fetch;
  const posts: any[] = [];
  (globalThis as any).document = {
    createElement: () => ({
      children: [] as unknown[],
      append(...children: any[]) {
        this.children.push(...children);
      },
      remove() {},
    }),
  };
  (globalThis as any).fetch = async (...args: any[]) => {
    posts.push(args);
    throw Error('no runtime endpoint');
  };
  const f = fixture('site');
  let output: any;
  f.stage.after = (node: any) => {
    output = node;
  };
  f.feed.status = { kind: 'not-live' };
  try {
    await tick();
    assert.equal(posts.length, 0);
    assert.equal(JSON.parse(output.children[0].textContent).golf_runtime.renderer.status, 'ready');
    f.events.contextchange({ lost: true });
    assert.match(
      JSON.parse(output.children[0].textContent).golf_runtime.renderer_message,
      /WebGL context lost/,
    );
    assert.equal(posts.length, 0);
  } finally {
    f.stop();
    (globalThis as any).document = oldDocument;
    (globalThis as any).fetch = oldFetch;
  }
});

test('an unchanged catalog reloads a model removed by the kernel', async () => {
  const f = fixture('artifact', {
    models: { stand: { geometry: 'stand.transfer', fingerprint: 'a'.repeat(64) } },
    reports: {},
  });
  try {
    await tick();
    assert.equal(f.viewer.models.length, 1);
    f.viewer.models = [];
    f.notify({ type: 'snapshot' });
    await tick();
    assert.equal(f.viewer.models.length, 1);
  } finally {
    f.stop();
  }
});

test('kernel recovery needs both a working request and a frame', async () => {
  const f = fixture();
  try {
    await tick();
    f.events.error({
      message: 'the kernel stopped; saved transfer models reload at the next request',
    });
    f.notify({ type: 'snapshot' });
    await tick();
    assert.equal(f.writes.at(-1)?.renderer.status, 'failed');
    f.events.kernelchange({ recovered: true });
    await tick();
    assert.equal(f.writes.at(-1)?.renderer.status, 'ready');
  } finally {
    f.stop();
  }
});

test('the tree leaves out revision slider overlays but lists other report overlays', async () => {
  const overlay = (geometry: string) => ({ geometry, fingerprint: 'b'.repeat(64) });
  const f = fixture('artifact', {
    models: { stand: { geometry: 'stand.transfer', fingerprint: 'a'.repeat(64) } },
    reports: {
      history: {
        summary: { revision_slider: { schema: 1, stops: [], pairs: [] } },
        stale_inputs: [],
        overlays: { 'revision-0/original': overlay('r0'), 'pair-0/added': overlay('added') },
      },
      clearance: { summary: {}, stale_inputs: [], overlays: { gap: overlay('gap') } },
    },
  });
  const infos = new Map<string, any>();
  f.viewer.tree = { setModelInfo: (model: string, info: any) => infos.set(model, info) };
  const oldDocument = (globalThis as any).document;
  (globalThis as any).document = { createElement: () => ({ append() {}, remove() {} }) };
  try {
    await tick();
    assert.deepEqual(Object.fromEntries(infos), {
      'stand.transfer': { label: 'stand' },
      r0: { label: 'revision-0/original', report: 'history', listed: false },
      added: { label: 'pair-0/added', report: 'history', listed: false },
      gap: { label: 'gap', report: 'clearance' },
    });
  } finally {
    (globalThis as any).document = oldDocument;
    f.stop();
  }
});
