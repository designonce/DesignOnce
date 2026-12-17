// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// biome-ignore-all lint/suspicious/noExplicitAny: fake viewer and feed exercise the browser component.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { moduleUrl } from './module-url.ts';

const source = readFileSync(new URL('../../examples/system-playback.js', import.meta.url), 'utf8');
const api = `
  export const createSystemDiagram = (...args) => globalThis.__playbackTestApi.createSystemDiagram(...args);
  export const createSystemEvents = (...args) => globalThis.__playbackTestApi.createSystemEvents(...args);
  export const createSystemInspector = (...args) => globalThis.__playbackTestApi.createSystemInspector(...args);
  export const createSystemMeasures = (...args) => globalThis.__playbackTestApi.createSystemMeasures(...args);
  export const createSystemScopes = (...args) => globalThis.__playbackTestApi.createSystemScopes(...args);
  export const loadSystemRecording = (...args) => globalThis.__playbackTestApi.loadSystemRecording(...args);
  export const readSystemRecording = (...args) => globalThis.__playbackTestApi.readSystemRecording(...args);`;
const playbackUrl = moduleUrl(
  source.replace(
    "import(import.meta.url.includes('/components/') ? '../cinema.js' : './cinema.js')",
    `import('${moduleUrl(api, 'cinema.js')}')`,
  ),
  'system-playback.js',
);

assert.match(source, /\.\.\/cinema\.js/, 'components/ imports the parent runtime');
assert.match(source, /'\.\/cinema\.js'/, 'the built-in root copy imports its sibling runtime');

const element = () => ({
  childNodes: [] as any[],
  replaceChildren(...children: any[]) {
    this.childNodes = children;
  },
  append(...children: any[]) {
    this.childNodes.push(...children);
  },
  remove() {},
  addEventListener() {},
  set textContent(_value: string) {
    this.childNodes = [];
  },
});
(globalThis as any).document = { createElement: element };

function need<T>(value: T | undefined): T {
  if (value === undefined) throw new Error('missing test value');
  return value;
}

function deferred() {
  let resolve!: (value: Uint8Array) => void;
  let reject!: (error: Error) => void;
  const promise = new Promise<Uint8Array>((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { promise, resolve, reject };
}

function setup() {
  const calls: any[] = [];
  const viewer = {
    async load(bytes: Uint8Array) {
      const model = {
        hidden: false,
        bytes,
        removed: false,
        async remove() {
          this.removed = true;
        },
      };
      calls.push(model);
      return model;
    },
  };
  const panels = (name: string) => (host: any, playback: any) => {
    calls.push([name, playback]);
    host.append({ name });
    return {
      dispose() {
        calls.push(['disposed', name]);
      },
    };
  };
  (globalThis as any).__playbackTestApi = {
    readSystemRecording: (rec: any) => rec,
    async loadSystemRecording(view: any, rec: any, options: any) {
      const models = new Map();
      for (const part of rec.parts ?? [])
        models.set(part.name, await view.load(await options.partSource(part)));
      const playback = {
        models,
        recording: rec,
        playing: false,
        startTime: 0,
        endTime: 1,
        currentTime: 0,
        traces: false,
        pause() {
          this.playing = false;
        },
        play() {
          this.playing = true;
        },
        seek(time: number) {
          this.currentTime = time;
        },
        value() {
          return 1;
        },
        get poses() {
          return new Map();
        },
        onChange() {
          return () => {};
        },
        async dispose() {
          calls.push(['disposed', rec.metadata.name]);
          for (const m of models.values()) await m.remove();
        },
      };
      calls.push(['loaded', rec.metadata.name]);
      return playback;
    },
    createSystemDiagram: panels('diagram'),
    createSystemEvents: panels('events'),
    createSystemInspector: panels('inspector'),
    createSystemMeasures: panels('measures'),
    createSystemScopes: panels('scopes'),
  };
  const posts = new Map<string, any>();
  const files = new Map<string, ReturnType<typeof deferred>>();
  const feed = {
    state: { generation: 'one', posts },
    file: (_name: string, version?: number) => need(files.get(String(version))).promise,
    model: async (version: number) => {
      calls.push(['model', version]);
      return new Uint8Array([version]);
    },
  };
  const container = { textContent: '' };
  const post = (version: number, sha = String(version)) =>
    posts.set(`simulation:${version}`, {
      version,
      value: { file: { sha256: sha, format: 'golf-system-recording' } },
    });
  const bytes = (name: string, parts: any[] = []) =>
    new TextEncoder().encode(
      JSON.stringify({
        metadata: { name },
        parts,
      }),
    );
  return { calls, viewer, feed, files, container, post, bytes };
}

test('candidate replaces old only after load; a failure leaves it visible', async () => {
  const env = setup();
  const { createSystemPlayback } = await import(playbackUrl);
  let shown = 0,
    hidden = 0;
  const component = createSystemPlayback({ ...env, onShow: () => shown++, onHide: () => hidden++ });
  env.post(1);
  env.files.set('1', deferred());
  const first = component.select(1);
  need(env.files.get('1')).resolve(env.bytes('first', [{ name: 'a', transfer: btoa('abc') }]));
  await first;
  const old = component.playback;
  assert.equal(old.models.get('a').hidden, false);
  assert.equal(shown, 1);
  env.post(2);
  env.files.set('2', deferred());
  const second = component.select(2);
  assert.equal(old.models.get('a').removed, false);
  need(env.files.get('2')).reject(new Error('missing update'));
  await second;
  assert.equal(component.playback, old);
  assert.match(env.container.textContent, /missing update/);
  env.files.set('2', deferred());
  const replacement = component.select(2);
  need(env.files.get('2')).resolve(env.bytes('second', [{ name: 'b', transfer: btoa('xyz') }]));
  await replacement;
  assert.equal(old.models.get('a').removed, true);
  assert.equal(component.playback.models.get('b').hidden, false);
  component.hide();
  assert.equal(hidden, 1);
  assert.equal(component.playback.models.get('b').hidden, true);
  await component.dispose();
  assert.equal(component.playback, undefined);
});

test('stale selection and generation do not replace the current view', async () => {
  const env = setup();
  const { createSystemPlayback } = await import(playbackUrl);
  const component = createSystemPlayback(env);
  env.post(1);
  env.post(2);
  env.files.set('1', deferred());
  env.files.set('2', deferred());
  const stale = component.select(1);
  const latest = component.select(2);
  need(env.files.get('2')).resolve(env.bytes('new'));
  await latest;
  need(env.files.get('1')).resolve(env.bytes('old'));
  await stale;
  assert.equal(component.playback.recording.metadata.name, 'new');
  env.feed.state.generation = 'two';
  component.render();
  assert.equal(component.playback, undefined);
  await component.dispose();
});

test('a candidate finishing after a newer choice is disposed', async () => {
  const env = setup();
  const { createSystemPlayback } = await import(playbackUrl);
  const component = createSystemPlayback(env);
  env.post(1);
  env.post(2);
  env.files.set('1', deferred());
  env.files.set('2', deferred());
  let finishLoad!: (model: any) => void;
  const normalLoad = env.viewer.load.bind(env.viewer);
  env.viewer.load = async (source: Uint8Array) =>
    source[0] === 1
      ? new Promise((resolve) => {
          finishLoad = resolve;
        })
      : normalLoad(source);
  const old = component.select(1);
  need(env.files.get('1')).resolve(
    env.bytes('old', [{ name: 'part', transfer: btoa(String.fromCharCode(1)) }]),
  );
  await until(() => finishLoad !== undefined);
  const newer = component.select(2);
  need(env.files.get('2')).resolve(env.bytes('new'));
  await newer;
  const model = {
    hidden: true,
    removed: false,
    async remove() {
      this.removed = true;
    },
  };
  finishLoad(model);
  await old;
  assert.equal(model.removed, true);
  assert.equal(component.playback.recording.metadata.name, 'new');
  await component.dispose();
});

const until = async (condition: () => boolean) => {
  for (let i = 0; i < 100 && !condition(); i++)
    await new Promise((resolve) => setTimeout(resolve, 1));
  assert.ok(condition(), 'candidate model loading began');
};

test('panel hosts use the PR components and dispose them with playback', async () => {
  const env = setup();
  const { createSystemPlayback } = await import(playbackUrl);
  const component = createSystemPlayback({
    ...env,
    panels: {
      inspector: element(),
      diagram: element(),
      scopes: element(),
      events: element(),
      measures: element(),
    },
  });
  env.post(1);
  env.files.set('1', deferred());
  const loaded = component.select(1);
  need(env.files.get('1')).resolve(env.bytes('<b>text only</b>'));
  await loaded;
  assert.equal(env.container.textContent, '<b>text only</b>');
  assert.deepEqual(
    env.calls
      .filter(
        (call) =>
          Array.isArray(call) &&
          ['inspector', 'diagram', 'scopes', 'events', 'measures'].includes(call[0]),
      )
      .map((call) => call[0])
      .sort(),
    ['diagram', 'events', 'inspector', 'measures', 'scopes'],
  );
  await component.dispose();
  assert.equal(env.calls.filter((call) => Array.isArray(call) && call[0] === 'disposed').length, 6);
});

test('a panel error does not replace the working controls or playback', async () => {
  const env = setup();
  const { createSystemPlayback } = await import(playbackUrl);
  const controls = element();
  const diagram = element();
  const component = createSystemPlayback({ ...env, controls, panels: { diagram } });
  env.post(1);
  env.files.set('1', deferred());
  const first = component.select(1);
  need(env.files.get('1')).resolve(env.bytes('first'));
  await first;
  const old = component.playback;
  const oldControl = controls.childNodes[0];
  const oldPanel = diagram.childNodes[0];
  (globalThis as any).__playbackTestApi.createSystemDiagram = () => {
    throw new Error('panel failed');
  };
  env.post(2);
  env.files.set('2', deferred());
  const second = component.select(2);
  need(env.files.get('2')).resolve(env.bytes('second'));
  await second;
  assert.equal(component.playback, old);
  assert.equal(controls.childNodes[0], oldControl);
  assert.equal(diagram.childNodes[0], oldPanel);
  assert.match(env.container.textContent, /panel failed/);
  await component.dispose();
});

test('hide during prior disposal discards the candidate after the await', async () => {
  const env = setup();
  const { createSystemPlayback } = await import(playbackUrl);
  const component = createSystemPlayback(env);
  env.post(1);
  env.files.set('1', deferred());
  const first = component.select(1);
  need(env.files.get('1')).resolve(env.bytes('first'));
  await first;
  let finish!: () => void;
  let delay = true;
  component.playback.dispose = () =>
    delay
      ? new Promise<void>((resolve) => {
          finish = () => {
            delay = false;
            resolve();
          };
        })
      : Promise.resolve();
  env.post(2);
  env.files.set('2', deferred());
  const second = component.select(2);
  need(env.files.get('2')).resolve(env.bytes('second'));
  await until(() => finish !== undefined);
  component.hide();
  finish();
  await second;
  assert.notEqual(component.playback?.recording.metadata.name, 'second');
  await component.dispose();
});

test('render reuses a recording load through repeated feed checkpoints', async () => {
  const env = setup();
  const { createSystemPlayback } = await import(playbackUrl);
  const component = createSystemPlayback(env);
  env.post(1);
  env.files.set('1', deferred());
  const first = component.select(1);
  need(env.files.get('1')).resolve(env.bytes('first'));
  await first;
  env.post(1, 'changed');
  env.files.set('1', deferred());
  let loads = 0;
  env.feed.file = () => {
    loads++;
    return need(env.files.get('1')).promise;
  };
  component.render();
  component.render();
  component.render();
  assert.equal(loads, 1);
  need(env.files.get('1')).resolve(env.bytes('second'));
  await until(() => component.playback?.recording.metadata.name === 'second');
  await component.dispose();
});

test('partModels resolves mapped parts, decodes inline parts and rejects unmapped URLs', async () => {
  const env = setup();
  const { createSystemPlayback } = await import(playbackUrl);
  const component = createSystemPlayback({ ...env, partModels: { reused: 4 } });
  env.post(1);
  env.files.set('1', deferred());
  const load = component.select(1);
  need(env.files.get('1')).resolve(
    env.bytes('parts', [
      { name: 'reused', transfer_url: 'https://example.invalid/part' },
      { name: 'inline', transfer: btoa('inline') },
    ]),
  );
  await load;
  assert.deepEqual(
    env.calls.find((call) => Array.isArray(call) && call[0] === 'model'),
    ['model', 4],
  );
  assert.deepEqual(
    [...component.playback.models.get('inline').bytes],
    [...new TextEncoder().encode('inline')],
  );
  env.post(2);
  env.files.set('2', deferred());
  const rejected = component.select(2);
  need(env.files.get('2')).resolve(
    env.bytes('bad', [{ name: 'missing', transfer_url: 'https://example.invalid/' }]),
  );
  await rejected;
  assert.match(env.container.textContent, /transfer_url is not fetched/);
  assert.equal(component.playback.recording.metadata.name, 'parts');
  await component.dispose();
});
