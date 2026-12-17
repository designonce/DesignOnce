// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// biome-ignore-all lint/suspicious/noExplicitAny: these are deliberately small browser fakes.
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { mock, test } from 'node:test';
import { FakeRenderer } from '../../src/api/fake-renderer.ts';
import type { InstanceStyle } from '../../src/api/port.ts';
import type { RevisionController } from '../../src/api/revisions.ts';
import { Session } from '../../src/api/session.ts';
import { createViewer } from '../../src/api/viewer.ts';
import { directTransport } from '../../src/kernel/client.ts';
import { createKernel } from '../../src/kernel/kernel.ts';
import { dataModuleLoader } from '../../src/kernel/module-loader.ts';
import { golf } from './golf.ts';
import { moduleUrl } from './module-url.ts';

const source = (
  await readFile(new URL('../../examples/components/viewer.js', import.meta.url), 'utf8')
)
  .replace(
    /import .* from '\.\.\/cinema.js';/,
    'const createViewer = () => { throw Error("unexpected create"); }; const createPresenter = () => {};',
  )
  .replace(
    /import .* from '\.\/selection.js';/,
    'const boundedRendererReason = e => String(e?.message ?? e); const rendererFailureMessage = (e, host, phase) => phase === "context_lost" ? "The 3D view lost its WebGL context." : "The 3D view failed."; const runtimeAcknowledgement = () => () => {}; const shareSelection = () => ({dispose(){}});',
  )
  .replace(
    /from '\.\/revisions.js'/,
    `from '${new URL('../../examples/components/revisions.js', import.meta.url).href}'`,
  )
  .replace(
    /from '\.\/assembly-comparison.js'/,
    `from '${new URL('../../examples/components/assembly-comparison.js', import.meta.url).href}'`,
  );
const { openProjectViewer } = await import(moduleUrl(source, 'viewer.js'));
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
function fixture(host = 'artifact', catalog: any = { models: {}, reports: {} }, options: any = {}) {
  const listeners = new Set<any>();
  const events: Record<string, (event: any) => void> = {};
  const writes: any[] = [];
  const added: any[] = [];
  const stage: any = {
    id: 'stage',
    dataset: {},
    removeAttribute() {},
    after(node: any) {
      added.push(node);
    },
    append() {},
  };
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
  const viewer: any = options.viewer ?? {
    models: [],
    on(name: string, listener: any) {
      events[name] = listener;
      return () => {
        if (events[name] === listener) delete events[name];
      };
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
    revisions: options.revisions ?? false,
    timing: options.timing,
    selection: () => ({ refresh() {}, dispose() {} }),
    acknowledge: (
      _version: any,
      catalogId: string,
      models: any,
      _count: any,
      renderer: any,
      generation: string,
      phase: string,
    ) => writes.push({ catalogId, models, renderer, generation, phase }),
  });
  return {
    stage,
    added,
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

function fakeClock() {
  let now = 0;
  let next = 0;
  const tasks = new Map<number, { at: number; fn: () => void }>();
  return {
    setTimeout(fn: () => void, ms: number) {
      const id = ++next;
      tasks.set(id, { at: now + ms, fn });
      return id;
    },
    clearTimeout(id: number) {
      tasks.delete(id);
    },
    advance(ms: number) {
      now += ms;
      for (const [id, task] of [...tasks])
        if (task.at <= now) {
          tasks.delete(id);
          task.fn();
        }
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

test('artifact failures stay in records and never create a page alert or request stills', async () => {
  const oldFetch = globalThis.fetch;
  const requests: string[] = [];
  (globalThis as any).fetch = async (url: URL | string) => {
    requests.push(String(url));
    throw Error('unexpected fetch');
  };
  const f = fixture();
  try {
    await tick();
    f.events.contextchange({ lost: true });
    assert.equal(f.writes.at(-1)?.phase, 'context_lost');
    assert.equal(f.stage.dataset.renderer, 'failed');
    assert.match(f.stage.dataset.rendererMessage, /lost its WebGL context/);
    assert.deepEqual(f.added, []);
    assert.deepEqual(requests, []);
    f.events.contextchange({ lost: false });
    await tick();
    assert.equal(f.stage.dataset.renderer, 'ready');
    assert.equal(f.stage.dataset.rendererMessage, undefined);
    assert.deepEqual(f.added, []);
  } finally {
    f.stop();
    (globalThis as any).fetch = oldFetch;
  }
});

test('hosted catalog failure is not hidden by a cached catalog', async () => {
  const f = fixture();
  try {
    await tick();
    f.notify({ type: 'error', source: 'catalog', error: Error('catalog checksum mismatch') });
    await tick();
    assert.equal(f.writes.at(-1)?.renderer.status, 'failed');
    assert.deepEqual(f.added, []);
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

test('stopping a project detaches listeners from an externally owned viewer', async () => {
  const f = fixture();
  await tick();
  assert.equal(Object.keys(f.events).length, 4);
  f.stop();
  assert.deepEqual(Object.keys(f.events), []);
});

test('piece progress permits a load longer than the stall limit', async () => {
  const clock = fakeClock();
  const f = fixture(
    'artifact',
    {
      models: {
        stand: {
          geometry: 'stand.transfer',
          fingerprint: 'a'.repeat(64),
        },
      },
      reports: {},
    },
    { timing: { clock, stallMs: 20, drawMs: 20 } },
  );
  const pieces = deferred();
  let progress!: () => void;
  f.feed.projectGeometry = async (_path: string, _signal: AbortSignal, onProgress: () => void) => {
    progress = onProgress;
    return pieces.promise;
  };
  try {
    await tick();
    for (let i = 0; i < 4; i++) {
      clock.advance(15);
      progress();
    }
    pieces.resolve('stand.transfer');
    await tick();
    assert.equal(f.writes.at(-1)?.renderer.status, 'ready');
    assert.equal(f.viewer.models.length, 1);
  } finally {
    f.stop();
  }
});

test('a stalled load reports timeout, then a later refresh recovers', async () => {
  const clock = fakeClock();
  const f = fixture(
    'artifact',
    {
      models: {
        stand: {
          geometry: 'stand.transfer',
          fingerprint: 'a'.repeat(64),
        },
      },
      reports: {},
    },
    { timing: { clock, stallMs: 20, drawMs: 20 } },
  );
  const pending = deferred();
  f.feed.projectGeometry = () => pending.promise;
  try {
    await tick();
    clock.advance(21);
    await tick();
    assert.equal(f.writes.at(-1)?.renderer.status, 'failed');
    assert.match(f.writes.at(-1)?.renderer.error, /timed out/);
    assert.doesNotMatch(f.writes.at(-1)?.renderer.error, /superseded/);
    f.feed.projectGeometry = async () => 'stand.transfer';
    f.notify({ type: 'snapshot' });
    await tick();
    assert.equal(f.writes.at(-1)?.renderer.status, 'ready');
  } finally {
    f.stop();
  }
});

test('a draw timeout releases refresh so a new catalog can draw', async () => {
  const clock = fakeClock();
  const f = fixture(
    'artifact',
    { models: {}, reports: {} },
    { timing: { clock, stallMs: 20, drawMs: 20 } },
  );
  f.viewer.redraw = () => {};
  try {
    await tick();
    clock.advance(21);
    await tick();
    assert.match(f.writes.at(-1)?.renderer.error, /Final draw timed out/);
    f.viewer.redraw = () => setImmediate(() => f.events.draw({ error: null }));
    f.notify({ type: 'snapshot' });
    await tick();
    assert.equal(f.writes.at(-1)?.renderer.status, 'ready');
  } finally {
    f.stop();
  }
});

test('a slow frame is reported as slow, and its later completion reports the view ready', async () => {
  const clock = fakeClock();
  const f = fixture(
    'artifact',
    { models: {}, reports: {} },
    { timing: { clock, stallMs: 20, drawMs: 20 } },
  );
  f.viewer.redraw = () => {};
  try {
    await tick();
    clock.advance(21);
    await tick();
    assert.equal(f.writes.at(-1)?.renderer.status, 'failed');
    assert.equal(f.writes.at(-1)?.phase, 'draw_timeout');
    assert.deepEqual(f.added, []);
    // The frame finishes without a new refresh.
    f.events.draw({ error: null });
    await tick();
    assert.equal(f.writes.at(-1)?.renderer.status, 'ready');
  } finally {
    f.stop();
  }
});

test('the wait for a frame counts only while the page is visible', async () => {
  const clock = fakeClock();
  const oldDocument = (globalThis as any).document;
  const page = Object.assign(new EventTarget(), { hidden: true });
  (globalThis as any).document = page;
  const f = fixture(
    'artifact',
    { models: {}, reports: {} },
    { timing: { clock, stallMs: 20, drawMs: 20 } },
  );
  f.viewer.redraw = () => {};
  try {
    await tick();
    clock.advance(100);
    await tick();
    assert.ok(
      !f.writes.some((entry: any) => entry.renderer?.status === 'failed'),
      'a hidden page does not time out',
    );
    page.hidden = false;
    page.dispatchEvent(new Event('visibilitychange'));
    clock.advance(19);
    await tick();
    assert.ok(!f.writes.some((entry: any) => entry.renderer?.status === 'failed'));
    clock.advance(2);
    await tick();
    assert.equal(f.writes.at(-1)?.phase, 'draw_timeout', 'the wait starts when the page is shown');
  } finally {
    f.stop();
    (globalThis as any).document = oldDocument;
  }
});

test('a late successful viewer load after timeout is removed', async () => {
  const clock = fakeClock();
  const f = fixture(
    'artifact',
    {
      models: {
        stand: {
          geometry: 'stand.transfer',
          fingerprint: 'a'.repeat(64),
        },
      },
      reports: {},
    },
    { timing: { clock, stallMs: 20, drawMs: 20 } },
  );
  const pending = deferred();
  let removed = 0;
  f.viewer.load = () => pending.promise;
  try {
    await tick();
    clock.advance(21);
    await tick();
    pending.resolve({
      name: 'late',
      remove: async () => {
        removed++;
      },
    });
    await tick();
    assert.equal(removed, 1);
    assert.equal(f.writes.at(-1)?.renderer.status, 'failed');
  } finally {
    f.stop();
  }
});

test('generation changes abort a pending piece load without presenting stale geometry', async () => {
  const f = fixture('artifact', {
    models: {
      old: {
        geometry: 'old.transfer',
        fingerprint: 'a'.repeat(64),
      },
    },
    reports: {},
  });
  const pending = deferred();
  let signal!: AbortSignal;
  f.feed.projectGeometry = (_path: string, given: AbortSignal) => {
    signal = given;
    return pending.promise;
  };
  try {
    await tick();
    f.feed.state = { generation: 'g2', catalog_id: 'c2', catalog: { models: {}, reports: {} } };
    f.notify({ type: 'generation' });
    assert.equal(signal.aborted, true);
    pending.resolve('old.transfer');
    // The queued refresh starts on a zero-delay timer and then awaits its loads, so a busy machine
    // needs more turns than a fixed count: wait for its acknowledgement, with a limit.
    const limit = Date.now() + 5000;
    while (f.writes.at(-1)?.catalogId !== 'c2' && Date.now() < limit)
      await new Promise((resolve) => setTimeout(resolve, 1));
    await tick();
    assert.equal(f.viewer.models.length, 0);
    assert.ok(
      !f.writes.some((entry: any) => entry.catalogId === 'c1' && entry.renderer.status === 'ready'),
    );
    assert.equal(f.writes.at(-1)?.catalogId, 'c2');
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
    assert.deepEqual(Object.keys(posts.at(-1).renderer).sort(), ['error', 'status']);
    assert.equal('phase' in posts.at(-1), false);
    assert.equal('webgl2' in posts.at(-1), false);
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
    assert.equal(output.children[1].textContent, 'Copy renderer status');
    f.events.contextchange({ lost: true });
    assert.match(
      JSON.parse(output.children[0].textContent).golf_runtime.renderer_message,
      /lost its WebGL context/,
    );
    assert.equal(posts.length, 0);
    assert.equal(output.children.length, 2, 'only the static Site status box is added');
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

test('project revision regions draw and toggle without changing authored visibility', async () => {
  const port = new FakeRenderer();
  let draw = (_error: unknown | null) => {};
  Object.assign(port, {
    onDraw: (handler: typeof draw) => {
      draw = handler;
    },
  });
  port.redraw = () => setImmediate(() => draw(null));
  const session = new Session(async (s) => {
    s.host = createKernel(golf, 'page', dataModuleLoader);
    return directTransport(s.host);
  }, 'page');
  const viewer = createViewer({} as HTMLElement, { kernel: 'page' }, { session, port: () => port });
  const calls = mock.method(viewer, 'revisions');
  const bytes = golf.export_transfer(
    new golf.Group('root').with_part(golf.Part.cuboid(10, 10, 10)),
    0.1,
    15,
  );
  const overlay = (geometry: string) => ({ geometry, fingerprint: 'a'.repeat(64) });
  const catalog = {
    models: { before: overlay('before') },
    reports: {
      history: {
        status: 'complete',
        error: null,
        stale_inputs: [],
        overlays: Object.fromEntries(
          ['original-a', 'original-b', 'common', 'removed', 'added'].map((name) => [
            name,
            overlay(name),
          ]),
        ),
        summary: {
          revision_slider: {
            schema: 1,
            created_at: 1,
            stops: [
              {
                key: 'a',
                label: 'A',
                input: 'before',
                source: { artifact: 'before' },
                original: 'original-a',
              },
              // The later source is absent, so its stop uses the standby overlay.
              { key: 'b', label: 'B', input: 'after', original: 'original-b' },
            ],
            pairs: [
              {
                from: 'a',
                to: 'b',
                common: 'common',
                removed: 'removed',
                added: 'added',
                method: 'exact',
                fallback: null,
                deviation: null,
                ignored: 0,
                totals: { common: 1, removed: 1, added: 1, net: 0 },
              },
            ],
          },
        },
      },
    },
  };
  const oldDocument = globalThis.document;
  const oldOption = globalThis.Option;
  (globalThis as any).document = {
    createElement: () => ({
      style: {},
      setAttribute() {},
      addEventListener() {},
      replaceChildren() {},
      remove() {},
    }),
  };
  (globalThis as any).Option = class {};
  const f = fixture('artifact', catalog, { viewer, revisions: true });
  f.feed.projectGeometry = async () => bytes;
  const flush = async () => {
    await tick();
    port.tick(0);
    await tick();
  };
  try {
    await flush();
    assert.equal(calls.mock.calls.length, 1, 'the project installs a revision controller');
    const controller = calls.mock.calls[0].result as RevisionController;
    const options = calls.mock.calls[0].arguments[0];
    assert.ok(options);
    const source = options.stops[0].objects[0];
    const fallback = options.stops[1].objects[0];
    const pair = options.pairs[0];
    const row = (model: string) =>
      (
        port
          .of('setStyles')
          .filter((call) => call[0] === model)
          .at(-1)?.[2] as InstanceStyle[]
      )[0];
    assert.equal(row(fallback.name).face.visible, true, 'the fallback stop is drawn');
    controller.setPosition(0.5);
    await flush();
    for (const region of ['common', 'removed', 'added'] as const) {
      const model = pair[region][0];
      assert.equal(row(model.name).face.visible, true, `${region} surfaces are drawn`);
      assert.equal(row(model.name).edge.visible, false, `${region} has no edges`);
      viewer.setRevisionRegion(region, false);
      await flush();
      assert.equal(row(model.name).face.visible, false, `${region} turns off`);
      viewer.setRevisionRegion(region, true);
      await flush();
      assert.equal(row(model.name).face.visible, true, `${region} turns back on`);
      assert.equal(model.hidden, false, 'region masks leave authored visibility unchanged');
    }
    assert.equal(row(pair.removed[0].name).face.color, '#db2924');
    assert.equal(row(pair.added[0].name).face.color, '#2eb842');
    source.hidden = true;
    controller.setPosition(0);
    await flush();
    assert.equal(row(source.name).face.visible, false, 'a source keeps the user hide');
    source.hidden = false;
    await flush();
    assert.equal(row(source.name).face.visible, true);
    for (const region of ['common', 'removed', 'added'] as const)
      assert.equal(row(pair[region][0].name).face.visible, false, 'regions hide at a stop');
  } finally {
    f.stop();
    viewer.dispose();
    calls.mock.restore();
    (globalThis as any).document = oldDocument;
    (globalThis as any).Option = oldOption;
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
    assert.equal(
      f.viewer.models.find((model: any) => model.name === 'added').hidden,
      true,
      'opting out keeps revision helpers hidden',
    );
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
