// Copyright (C) 2026 Admix Pty. Ltd.
// SPDX-License-Identifier: MIT OR Apache-2.0

// biome-ignore-all lint/suspicious/noExplicitAny: the hosted-page DOM and VM globals are partial test fakes.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { runInNewContext } from 'node:vm';
import { hasPresentationView } from '../../src/present/measurement.ts';

const source = readFileSync(new URL('../../examples/live.js', import.meta.url), 'utf8')
  .replace(/^import \{[^}]*\} from '\.\/cinema\.js';\n/m, '')
  .replace(
    /^import \{[^}]*\} from '\.\/golf-feed\.js';\n/m,
    'class FeedUnavailableSiteAsset extends Error {}\n',
  )
  .replace(/^import [^;]* from '\.\/version-list\.js';\n/m, '')
  .replace(/^import [^;]* from '\.\/render-capture\.js';\n/m, '')
  .replace(/^import [^;]* from '\.\/selection\.js';\n/m, '');

test('hosted presentation failures clear a selection on every attempt without a version change', async () => {
  let cleared = 0;
  const element = {
    textContent: '',
    dataset: {} as Record<string, string>,
    classList: { remove() {}, add() {} },
  };
  const presenter = {
    version: 7,
    model: { children: [] },
    reset() {},
    async present() {
      throw Error('Model unavailable');
    },
  };
  const context = {
    createViewer: () => ({}),
    createPresenter: () => presenter,
    hasPresentationView,
    document: {
      documentElement: { dataset: { liveMode: 'artifact' } },
      querySelector: (selector: string) => (selector === '#view-caption' ? null : element),
    },
    location: { pathname: '/hosted/' },
    getComputedStyle: () => ({ getPropertyValue: () => '#ffffff' }),
  };
  await runInNewContext(
    source.split("/** The render tool's views, captured here")[0] +
      `\nsharedSelection = { clear() { cleared(); } }; syncGeometryButtons = () => {};
       (async () => {
         enqueue('note:0', 7, {}); await pending;
         enqueue('note:0', 7, {}); await pending;
       })();`,
    {
      ...context,
      cleared: () => {
        cleared++;
      },
    },
  );
  assert.equal(cleared, 2);
  assert.equal(presenter.version, 7);
  assert.equal(element.textContent, 'Model unavailable');
});

test('live capture uses resolved planes, part highlights and views', async () => {
  const requests: unknown[] = [];
  const cameras: unknown[] = [];
  const element = { classList: { remove() {}, add() {} } };
  const context = {
    createViewer: () => ({ camera: { copy: (camera: unknown) => cameras.push(camera) } }),
    createPresenter: () => ({ reset() {}, async present() {} }),
    applyRender: (_viewer: unknown, _model: unknown, request: unknown, highlights: unknown) => {
      requests.push({ request, highlights });
      return { camera: (view: unknown) => view, clear() {} };
    },
    document: {
      querySelector: (selector: string) => (selector === '#view-caption' ? null : element),
    },
    location: { pathname: '/local/' },
  };
  const original = { show_features: [{ part: 'plate', id: 'Wall(1v1)' }] };
  const resolved = {
    parts: ['plate'],
    section: [[0, 0, -1, 3]],
    frame: ['plate'],
    highlight: { plate: ['Face(2v1)'] },
    views: [[0, 0, -1]],
    size: [800, 600],
  };
  await runInNewContext(
    source.split('function renderTitle(')[0] +
      `\nmodel = {}; capture('activity:0:0', { arguments: ${JSON.stringify(original)}, result: { resolved_render: ${JSON.stringify(resolved)} } }, generation, true);`,
    context,
  );
  // Cinema JS's applyRender takes the highlights by part as the request gives them.
  assert.deepEqual(JSON.parse(JSON.stringify(requests)), [{ request: resolved }]);
  assert.deepEqual(JSON.parse(JSON.stringify(cameras)), [[0, 0, -1]]);
});

test('live presentation passes the resolved section, face and view to the presenter', async () => {
  const presentations: unknown[] = [];
  const cameras: unknown[] = [];
  const events: unknown[] = [];
  const element = { dataset: {} as Record<string, string>, classList: { remove() {}, add() {} } };
  const model = {
    children: [
      {
        name: 'plate',
        faceIds: ['Face(2v1)'],
        faces() {},
        style() {},
        bounds: () => ({ min: [0, 0, 0], max: [1, 1, 1] }),
      },
    ],
  };
  const viewer = {
    load: async () => model,
    camera: {
      copy: (camera: unknown) => cameras.push(camera),
      fit() {},
    },
  };
  const context = {
    createViewer: () => viewer,
    hasPresentationView,
    createPresenter: () => {
      let version: number | undefined;
      return {
        get version() {
          return version;
        },
        get model() {
          return model;
        },
        reset() {},
        async present(p: unknown, number: number, options: unknown) {
          presentations.push({ p, number, options });
          version = number;
        },
      };
    },
    applyModelDisplay: () => null,
    document: {
      querySelector: (selector: string) => (selector === '#view-caption' ? null : element),
      documentElement: element,
    },
    location: { pathname: '/local/' },
    getComputedStyle: () => ({ getPropertyValue: () => '#ffffff' }),
    fetch: async (_url: string, options: { body: string }) => {
      events.push(JSON.parse(options.body));
      return { ok: true };
    },
  };
  const presentation = {
    version: 1,
    parts: ['plate'],
    show_features: [{ part: 'plate', id: 'Wall(1v1)' }],
    feature_section: { planes: [[0, 0, -1, 3]], ghost: false },
    frame_box: [-2, -2, -4, 2, 2, 0],
    highlights: { plate: ['Face(2v1)'] },
    resolved_view: [0, 0, -1],
  };
  await runInNewContext(
    source.split("/** The render tool's views, captured here")[0] +
      `\nsyncGeometryButtons = () => {}; enqueue('note:0', 1, ${JSON.stringify(presentation)}, undefined); pending;`,
    context,
  );
  assert.deepEqual(JSON.parse(JSON.stringify(presentations[0])), {
    p: presentation,
    number: 1,
    options: { skipFaces: false, skipCamera: false, faceColor: '#5650ed', title: 'Agent note' },
  });
  assert.deepEqual(cameras, []);
  assert.deepEqual(events, [{ action: 'ack', key: 'note:0', status: 'applied' }]);
});

test('capture restores the named presentation without changing the PNG section request', async () => {
  const requests: unknown[] = [];
  const presentations: Array<{ p: unknown; options: unknown }> = [];
  const cameras: unknown[] = [];
  const captures: unknown[] = [];
  const events: unknown[] = [];
  let cleared = 0;
  const element = { dataset: {} as Record<string, string>, classList: { remove() {}, add() {} } };
  const part = {
    name: 'plate',
    faces() {},
    style() {},
    bounds: () => ({ min: [0, 0, 0], max: [100, 1, 1] }),
  };
  const viewer = {
    load: async () => ({ children: [part] }),
    camera: { copy: (camera: unknown) => cameras.push(camera) },
  };
  const context = {
    createViewer: () => viewer,
    hasPresentationView,
    createPresenter: () => {
      let version: number | undefined;
      return {
        get version() {
          return version;
        },
        get model() {
          return { children: [part] };
        },
        reset: () => {
          cleared += 1;
        },
        async present(p: unknown, number: number, options: unknown) {
          presentations.push({ p, options });
          version = number;
        },
      };
    },
    captureRender: async (_viewer: unknown, _rendered: unknown, request: unknown) => {
      captures.push(request);
      return ['png'];
    },
    dataUrl: async (image: string) => image,
    page: 'live',
    headless: false,
    applyRender: (_viewer: unknown, _model: unknown, request: unknown) => {
      requests.push(request);
      return {
        camera: (view: unknown) => view,
        clipped: [],
        clear: () => {
          cleared += 1;
        },
      };
    },
    document: {
      querySelector: (selector: string) => (selector === '#view-caption' ? null : element),
      documentElement: element,
    },
    location: { pathname: '/local/' },
    getComputedStyle: () => ({ getPropertyValue: () => '#ffffff' }),
    fetch: async (_url: string, options: { body: string }) => {
      events.push(JSON.parse(options.body));
      return { ok: true };
    },
  };
  await runInNewContext(
    source.split('function renderTitle(')[0] +
      `\nsyncGeometryButtons = () => {}; (async () => { const presentation = { version: 1, view: 'top', frame_box: [-1,-1,-1,1,1,1], sections: [{ name: 'cut', plane: [1,0,0,0] }] }; await present(1, presentation, undefined, generation, false);\n` +
      `const activity = { id: 0, arguments: { section: [[0,1,0,0]], views: ['top'] } }; await capture('activity:0:0', activity, generation, true, presentation); await capture('activity:0:0', activity, generation, false, presentation); })();`,
    context,
  );
  assert.deepEqual(cameras, ['top']);
  assert.equal(cleared, 4);
  assert.deepEqual(JSON.parse(JSON.stringify(presentations[0].p)), {
    version: 1,
    view: 'top',
    frame_box: [-1, -1, -1, 1, 1, 1],
    sections: [{ name: 'cut', plane: [1, 0, 0, 0] }],
  });
  for (const restored of presentations.slice(1)) {
    assert.deepEqual(
      JSON.parse(JSON.stringify(restored.p)),
      JSON.parse(JSON.stringify(presentations[0].p)),
    );
    assert.deepEqual(JSON.parse(JSON.stringify(restored.options)), {
      skipCamera: true,
      skipFaces: true,
    });
  }
  for (const request of [...requests, ...captures])
    assert.deepEqual(JSON.parse(JSON.stringify(request)), {
      section: [[0, 1, 0, 0]],
      views: ['top'],
    });
  assert.deepEqual(
    events.map((event: any) => event.images),
    [['png']],
  );
});

for (const display of [null, { view: 'top' }]) {
  test(`live present completes and acknowledges a model ${display ? 'with' : 'without'} display`, async () => {
    const events: unknown[] = [];
    const fits: unknown[] = [];
    const element = { dataset: {} as Record<string, string>, classList: { remove() {}, add() {} } };
    const model = {
      display,
      remove: async () => {},
      children: [{ name: 'cube', faces() {}, bounds: () => ({ min: [0, 0, 0], max: [1, 1, 1] }) }],
    };
    const viewer = {
      load: async () => model,
      setSection() {},
      camera: { fit: (target: unknown) => fits.push(target) },
    };
    let applied = 0;
    const context = {
      createViewer: () => viewer,
      hasPresentationView,
      createPresenter: () => {
        let loaded: typeof model | undefined;
        let version: number | undefined;
        return {
          get version() {
            return version;
          },
          reset() {},
          async present(_presentation: unknown, number: number) {
            loaded = await viewer.load();
            version = number;
          },
          get model() {
            return loaded;
          },
        };
      },
      applyModelDisplay: (_viewer: unknown, loaded: typeof model) => {
        assert.equal(loaded, model);
        if (!loaded.display) return null;
        applied += 1;
        return { clear() {} };
      },
      document: {
        querySelector: (selector: string) => (selector === '#view-caption' ? null : element),
        documentElement: element,
      },
      location: { pathname: '/local/' },
      getComputedStyle: () => ({ getPropertyValue: () => '#ffffff' }),
      fetch: async (_url: string, options: { body: string }) => {
        events.push(JSON.parse(options.body));
        return { ok: true };
      },
    };
    // Run the page's real queue, load, reset and present functions without opening its event stream.
    await runInNewContext(
      source.split("/** The render tool's views, captured here")[0] +
        '\nsyncGeometryButtons = () => {}; enqueue("version:1", 1, {}, undefined); pending;',
      context,
    );
    assert.deepEqual(events, [{ action: 'ack', key: 'version:1', status: 'applied' }]);
    assert.equal(applied, display ? 1 : 0);
    assert.equal(fits.length, display ? 0 : 1);
  });
}

test('run views and cut-stock captions use active named or feature cuts, not removals', async () => {
  for (const [presentation, cut] of [
    [{ sections: [{ name: 'cut', plane: [0, 0, 1, 0] }] }, true],
    [{ feature_section: { planes: [[0, 0, 1, 0]], ghost: false } }, true],
    [{ sections: [{ name: 'cut', remove: true }] }, false],
  ] as const) {
    let displays = 0;
    const children: any[] = [];
    const element = { dataset: {}, classList: { remove() {}, add() {} } };
    const caption = {
      hidden: true,
      replaceChildren() {
        children.length = 0;
      },
      append(child: any) {
        children.push(child);
      },
      get childElementCount() {
        return children.length;
      },
    };
    const model = { children: [{ name: 'part', faces() {} }] };
    await runInNewContext(
      source.split("/** The render tool's views, captured here")[0] +
        `\n(async () => { await present(1, ${JSON.stringify(presentation)}, { tool: 'run' }, generation, false); })();`,
      {
        createViewer: () => ({ camera: { fit() {} } }),
        createPresenter: () => ({ version: 1, model, async present() {}, reset() {} }),
        hasPresentationView,
        applyModelDisplay: () => {
          displays++;
          return null;
        },
        document: {
          documentElement: element,
          querySelector: (selector: string) => (selector === '#view-caption' ? caption : element),
          createElement: () => ({}),
        },
        location: { pathname: '/local/' },
        getComputedStyle: () => ({ getPropertyValue: () => '#ffffff' }),
      },
    );
    assert.equal(displays, cut ? 0 : 1);
    assert.deepEqual(
      children.map((child) => child.textContent),
      cut ? ['Hatched faces · cut stock'] : [],
    );
    assert.equal(caption.hidden, !cut);
  }
});

test('hosted views retry their missing assets while selected, even without new events', async () => {
  const digest = 'a'.repeat(64);
  const blob = `./api/blobs/${digest}`;
  const attempts: string[] = [];
  const timers = new Map<number, () => void>();
  const delays: number[] = [];
  let failures = 0;
  let timerId = 0;
  let version: number | undefined;
  const model = { children: [] };
  const element = {
    dataset: {} as Record<string, string>,
    textContent: '',
    classList: { add() {}, remove() {} },
  };
  const context = {
    clock: {
      setTimeout(callback: () => void, delay: number) {
        delays.push(delay);
        timers.set(++timerId, callback);
        return timerId;
      },
      clearTimeout(id: number) {
        timers.delete(id);
      },
    },
    document: {
      querySelector: (selector: string) => (selector === '#view-caption' ? null : element),
      documentElement: { dataset: { liveMode: 'site' } },
    },
    location: { pathname: '/' },
    getComputedStyle: () => ({ getPropertyValue: () => '#ffffff' }),
    createViewer: () => ({ camera: { fit() {} } }),
    createPresenter: (
      _: unknown,
      options: { model(n: number): Promise<unknown>; extras(s: string): Promise<unknown> },
    ) => ({
      model,
      get version() {
        return version;
      },
      async present(p: { compare_version?: number; extras?: string }, number: number) {
        if (number !== version) {
          await options.model(number);
          version = number;
        }
        if (p.compare_version) await options.model(p.compare_version);
        if (p.extras) await options.extras(p.extras);
      },
    }),
    applyModelDisplay: () => null,
    hasPresentationView,
    attempt: (key: string | number) => {
      const url = key === 2 ? 'unregistered' : blob;
      attempts.push(url);
      return url === blob && failures-- > 0;
    },
    siteStatusText: 'Live',
  };
  const page = runInNewContext(
    source.split("/** The render tool's views, captured here")[0] +
      `
    syncGeometryButtons = () => {};
    const loadAsset = async (key) => {
      if (attempt(key)) throw new FeedUnavailableSiteAsset('Model asset returned HTTP 503.');
      return new Uint8Array([1]);
    };
    feed = { model: loadAsset, extras: loadAsset };
    ({ missing(n) {state = {unavailable_models:[n]};}, show(number, p) { enqueue('activity:0:' + number, number, p); return pending; },
       get pending() { return pending; } });
  `,
    context,
  ) as {
    missing(n: number): void;
    show(n: number, p: object): Promise<void>;
    pending: Promise<void>;
  };
  const retry = async () => {
    const [[id, callback]] = timers;
    timers.delete(id);
    callback();
    await page.pending;
  };
  for (const [number, presentation] of [
    [1, {}],
    [2, { compare_version: 3 }],
    [2, { extras: 'analysis' }],
  ] as const) {
    failures = 1;
    const before = attempts.filter((a) => a === blob).length;
    await page.show(number, presentation);
    assert.match(element.textContent, /503/);
    assert.equal(timers.size, 1);
    await retry();
    assert.equal(element.dataset.loadError, 'true', 'a loaded asset still awaits a drawn frame');
    assert.equal(timers.size, 0);
    assert.equal(attempts.filter((a) => a === blob).length, before + 2);
  }
  failures = Infinity;
  await page.show(1, {});
  for (let i = 0; i < 5; i++) await retry();
  assert.deepEqual(delays.slice(-5), [1000, 2000, 4000, 8000, 16000]);
  assert.equal(timers.size, 0);
  await page.show(1, {});
  const staleRetry = [...timers.values()][0];
  await page.show(2, {});
  assert.equal(timers.size, 0);
  const afterSwitch = attempts.length;
  staleRetry();
  await page.pending;
  assert.equal(attempts.length, afterSwitch);
  page.missing(7);
  await page.show(7, {});
  assert.match(element.textContent, /Version 7 has no published native model/);
  assert.equal(timers.size, 0);
  assert.equal(version, 2);
});

test('on golf live, an answer says whether its event reached the agent or the user must write', () => {
  const start = source.indexOf('/** Where the agent is');
  const end = source.indexOf('function question(');
  assert.ok(start > 0 && end > start);
  const answer = (extra: object) => ({
    kind: 'answer',
    thread: 0,
    question: 0,
    text: 'Yes',
    ...extra,
  });
  const hook = { attached: true, route: 'claude-hook', waiting: true };
  const cases = [
    [
      { agent: hook, events: [answer({})] },
      'The agent is waiting: what you send here reaches it now.',
      false,
    ],
    [
      { agent: { ...hook, waiting: false }, events: [answer({})] },
      'No agent is waiting for this page now.',
      true,
    ],
    [
      { agent: { ...hook, route: 'codex-daemon', waiting: true }, events: [answer({})] },
      'What you send here starts the agent’s next turn.',
      false,
    ],
    [
      {
        agent: hook,
        events: [answer({})],
        threads: [{ id: 0, questions: [{ answer: 'Yes' }, { answer: null }] }],
      },
      'Kept until you answer the other questions',
      false,
    ],
    [{ agent: { ...hook, route: null }, events: [answer({})] }, 'This page cannot start', true],
    [{ agent: hook, events: [answer({ delivered: 1 })] }, 'Sent to the agent', false],
    [
      { agent: hook, events: [answer({ error: 'owner changed' })] },
      'Not sent to the agent: owner changed',
      true,
    ],
  ] as const;
  for (const [state, text, waiting] of cases) {
    const context: { result?: { text: string; waiting: boolean } } = {};
    runInNewContext(
      `const state = ${JSON.stringify(state)};\n${source.slice(start, end)}\nresult = answerStatus(0, 0);`,
      context,
    );
    assert.ok(
      context.result?.text.startsWith(text),
      `${JSON.stringify(state)}: ${context.result?.text}`,
    );
    assert.equal(context.result?.waiting, waiting, JSON.stringify(state));
  }
  const replied: { result?: unknown } = {};
  runInNewContext(
    `const state = ${JSON.stringify({ agent: hook, events: [answer({ delivered: 1, reply: { text: 'Ok' } })] })};\n${source.slice(start, end)}\nresult = answerStatus(0, 0);`,
    replied,
  );
  assert.equal(replied.result, undefined);
});

test('project selection reads sections from the current page presenter', async () => {
  const start = source.indexOf('async function displayProject()');
  const end = source.indexOf('// Readiness and capture stay on the page', start);
  assert.ok(start > 0 && end > start);
  const page = runInNewContext(
    `let projectMode = false, viewer = {}, viewport = {}, feed = {};
     let presenter = { sections: [{ name: 'first' }], dispose() {} };
     let sharedSelection, selectionIdentity, stopProject, suspendProjectRevision, setProjectHidden, projectPresentation;
     let model, simulationVisible = false, closed = false, acknowledgeFullRenderer;
     const document = { querySelector: () => ({ hidden: false }) };
     function runtimeAcknowledgement() {}
     function shareSelection({ presenter: identity }) { selectionIdentity = identity; return identity; }
     function projectViewerStub(_viewport, _feed, { selection }) {
       selection(viewer, { version: null, model: null });
       return () => {};
     }
     ${source.slice(start, end).replace("await import('./components/viewer.js')", 'await Promise.resolve({ openProjectViewer: projectViewerStub })')}
     ({ displayProject, get sections() { return selectionIdentity.sections; },
       replace(next) { presenter = next; } });`,
  ) as {
    displayProject(): Promise<void>;
    sections: { name: string }[];
    replace(next: { sections: { name: string }[] }): void;
  };
  await page.displayProject();
  assert.equal(page.sections[0]?.name, 'first');
  page.replace({ sections: [{ name: 'second' }] });
  assert.equal(page.sections[0]?.name, 'second');
});

test('changing feed generations disposes the previous presenter', () => {
  const start = source.indexOf('function resetArtifactGeneration()');
  const end = source.indexOf('function setTheme(', start);
  assert.ok(start > 0 && end > start);
  const page = runInNewContext(
    `let generation = 0, state, version = 2, model = {}, retryRegistered, retryTimer,
         selectedThread = 1, replayKey = 'old', lastKey = 'old', signature = 'old',
         activeGeometry, renderedThread, renderedLatest, scrollFrame;
     let cardAnimations = [], presenterEpoch = 0, disposed = 0, versionList, sharedSelection, suspendProjectRevision;
     const seenActivities = new Set(['activity:1:1']), drawn = new Set(['1:2']),
           renderCapture = { reset: () => drawn.clear() },
           historyCards = new Map(),
           historyExpanded = new Map(), expanded = new Map();
     const clock = {clearTimeout() {}};
     function cancelAnimationFrame() {} function reset() {}
     function applyState() {};
     let presenter = newPresenter();
     function newPresenter() { return {dispose() {disposed++;}}; }
     ${source.slice(start, end)}
     ({reset: resetArtifactGeneration, get disposed() {return disposed;},
       get version() {return version;},
       get seen() {return seenActivities.size + drawn.size;}});`,
  ) as { reset(): void; disposed: number; version: number | undefined; seen: number };
  page.reset();
  page.reset();
  assert.equal(page.disposed, 2);
  assert.equal(page.version, undefined);
  assert.equal(page.seen, 0);
});

test('Site pages.json filters unsafe and duplicate page links', () => {
  const start = source.indexOf('const SITE_PAGE_ID =');
  const end = source.indexOf('/** Populates the responsive', start);
  assert.ok(start > 0 && end > start);
  const page = runInNewContext(`${source.slice(start, end)}; validSitePages`, {}) as (
    pages: object[],
  ) => object[];
  assert.deepEqual(
    JSON.parse(
      JSON.stringify(
        page([
          { id: '2026-11-26-review', title: 'Bracket review', added: '2026-11-26T10:00:00Z' },
          { id: '../escape', title: 'Bad' },
          { id: 'javascript:alert(1)', title: 'Bad' },
          { id: '2026-11-26-review', title: 'Duplicate' },
          { id: 'spin-1', title: '' },
        ]),
      ),
    ),
    [
      { id: '2026-11-26-review', title: 'Bracket review', added: '2026-11-26' },
      { id: 'spin-1', title: 'spin-1', added: '' },
    ],
  );
});

test('hosted live page renders findings and chat notes without question cards or inputs', () => {
  const begin = source.indexOf('function renderThreads()');
  const end = source.indexOf('function compact(', begin);
  const latestBegin = source.indexOf('function latest()');
  const latestEnd = source.indexOf('/** Where the agent is', latestBegin);
  assert.ok(begin >= 0 && end > begin && latestBegin >= 0 && latestEnd > latestBegin);
  for (const mode of ['artifact', 'site']) {
    const created: string[] = [];
    const elements = new Map<string, any>();
    const element = (tag = 'div') => ({
      tag,
      children: [] as any[],
      dataset: {} as Record<string, unknown>,
      classList: { toggle() {} },
      parentElement: undefined as any,
      append(...children: any[]) {
        this.children.push(...children);
        for (const child of children) child.parentElement = this;
      },
      replaceChildren(...children: any[]) {
        this.children = [];
        this.append(...children);
      },
      insertBefore(child: any) {
        this.append(child);
      },
      remove() {},
      removeAttribute() {},
      getBoundingClientRect: () => ({}),
      get firstElementChild() {
        return this.children[0];
      },
      get nextElementSibling() {
        return undefined;
      },
    });
    const get = (key: string) => {
      if (!elements.has(key)) elements.set(key, element());
      return elements.get(key);
    };
    const context = {
      isHosted: true,
      state: {
        current_version: 1,
        threads: [
          {
            id: 1,
            title: 'Bracket',
            message: 'Finding',
            started: 1,
            closed: 2,
            closing_version: 1,
            closing_presentation: {},
            activity: [],
            questions: [{ text: 'Which?', options: ['A', 'B'], answer: null }],
          },
        ],
      },
      selectedThread: undefined,
      signature: undefined,
      renderedLatest: undefined,
      renderedThread: undefined,
      cardAnimations: [] as any[],
      scrollFrame: undefined,
      historyCards: new Map(),
      cards: get('#threads'),
      activeCard: get('#active-card'),
      document: {
        querySelector: (key: string) => get(key),
        createElement: (tag: string) => {
          created.push(tag);
          return element(tag);
        },
      },
      node: (_tag: string, _text?: string, className?: string) => {
        if (className === 'question') throw Error('question card rendered');
        return element();
      },
      threadBody: () => element(),
      threadTitle: () => 'Bracket',
      button: () => element('button'),
      historyQuestion: () => {
        throw Error('answer history rendered');
      },
      question: () => {
        throw Error('question rendered');
      },
      answerStatus: () => {
        throw Error('answer status rendered');
      },
      compact: () => 'Finding',
      cancelAnimationFrame() {},
      syncRenderButtons() {},
      syncGeometryButtons() {},
      matchMedia: () => ({ matches: true }),
      latest: () => null,
    };
    runInNewContext(`${source.slice(begin, end)}\nrenderThreads();`, context);
    assert.deepEqual([...context.historyCards.keys()], ['thread:1'], mode);
    assert.equal(get('#active-card').children.length, 1, mode);
    const chosen = runInNewContext(
      `const isHosted = true, state = ${JSON.stringify(context.state)}; ${source.slice(latestBegin, latestEnd)}\nlatest();`,
    ) as { key: string };
    assert.equal(chosen.key, 'closed:1', `${mode} does not navigate to a question`);
    assert.ok(!created.includes('textarea'), mode);
  }
});

test('signed-out artifact never posts an answer', async () => {
  await runInNewContext(
    `const isHosted = true; ${source.slice(source.indexOf('async function event('), source.indexOf('const accentColor'))}; event({action:'answer'});`,
    {
      fetch: () => {
        throw Error('posted event');
      },
    },
  );
});

/** render-capture.js as a script, for the same context as the live page's code. */
const renderCaptureSource = readFileSync(
  new URL('../../examples/render-capture.js', import.meta.url),
  'utf8',
)
  .replace(/^import .* from '\.\/cinema\.js';\n/m, '')
  .replace(/^export /gm, '');

/** Events without the page's name, after checking that each names the same page. */
function named(events: any[]) {
  const names = new Set(events.map((event) => event.page));
  assert.equal(names.size, events.length ? 1 : 0, 'one page sends the events');
  assert.ok(
    [...names].every((name) => typeof name === 'string' && name),
    'the page has a name',
  );
  const captures = events.filter((event) => event.action === 'capture');
  for (const capture of captures) {
    const said = events.findIndex(
      (event) =>
        event.action === 'drawing' &&
        event.thread === capture.thread &&
        event.activity === capture.activity,
    );
    assert.ok(
      said >= 0 && said < events.indexOf(capture),
      'the page says it draws a render before it sends the capture',
    );
  }
  return captures.map(({ page: _, ...event }) => event);
}

/** The live page's code for renders of saved models, with fakes for its viewers and server. */
/** A model the fake viewer loads: removing it is all the page does with it. */
type LoadedModel = { remove(): Promise<void> };

function savedModelPage({ load }: { load?: () => Promise<LoadedModel> | undefined } = {}) {
  const calls: string[] = [];
  const events: any[] = [];
  const timers: Array<{ run: () => void; ms: number }> = [];
  const signals: AbortSignal[] = [];
  const element = {
    dataset: {} as Record<string, string>,
    classList: { remove() {}, add() {}, contains: () => false },
  };
  const page = {
    camera: {
      copy: () => calls.push('page camera moved'),
    },
  };
  const offscreen = {
    set: ({ theme }: { theme: string }) => calls.push(`theme ${theme}`),
    async load(bytes: Uint8Array) {
      calls.push(`load ${bytes.length} bytes`);
      const loaded = load?.();
      if (loaded) return loaded;
      return {
        async remove() {
          calls.push('model removed');
        },
      };
    },
    async capture({ camera, width, height }: { camera: string; width: number; height: number }) {
      return `${camera} ${width}x${height}`;
    },
    dispose: () => calls.push('viewer disposed'),
  };
  const viewers: unknown[] = [page];
  const stage = {
    style: {} as Record<string, string>,
    setAttribute() {},
    remove: () => calls.push('stage removed'),
  };
  const context = {
    AbortController,
    clock: {
      setTimeout: (run: () => void, ms: number) => timers.push({ run, ms }),
      clearTimeout() {},
    },
    createViewer: (_stage: unknown, options: object) => {
      if (viewers.length) return viewers.shift();
      calls.push(`viewer made ${JSON.stringify(options)}`);
      return offscreen;
    },
    createPresenter: () => ({ reset() {} }),
    // Cinema JS's drawRender, reduced to its calls on the viewer.
    drawRender: async (
      viewer: typeof offscreen,
      bytes: Uint8Array,
      request: any,
      { theme, signal }: { theme: string; signal: AbortSignal },
    ) => {
      viewer.set({ theme });
      const drawn = await viewer.load(bytes);
      try {
        signal.throwIfAborted();
        calls.push(
          `${viewer === offscreen ? 'second' : 'page'} viewer draws ${request.parts} ${JSON.stringify(request.highlight)}`,
        );
        const [width, height] = request.size;
        return Promise.all(
          request.views.map((camera: string) => viewer.capture({ camera, width, height })),
        );
      } finally {
        await drawn.remove();
      }
    },
    FileReader: class {
      result = '';
      onload = () => {};
      readAsDataURL(blob: string) {
        this.result = `data:${blob}`;
        this.onload();
      }
    },
    document: {
      documentElement: { dataset: { theme: 'dark' } },
      querySelector: (selector: string) => (selector === '#view-caption' ? null : element),
      querySelectorAll: () => [],
      createElement: () => stage,
      body: { append: () => calls.push('stage added') },
    },
    location: { pathname: '/local/' },
    fetch: async (url: string, options?: { body?: string; signal?: AbortSignal }) => {
      if (url === './event') {
        events.push(JSON.parse(options?.body ?? '{}'));
        return { ok: true };
      }
      calls.push(`fetch ${url}`);
      if (options?.signal) signals.push(options.signal);
      return { ok: true, arrayBuffer: async () => new ArrayBuffer(4) };
    },
  };
  const render = (id: number, awaits: boolean) => ({
    id,
    tool: 'render',
    arguments: {},
    result: {
      artifact: 'build/other',
      model_fingerprint: 'f'.repeat(64),
      resolved_render: {
        parts: ['pin'],
        views: ['top', 'iso'],
        size: [200, 150],
        highlight: { pin: ['Face(1v1)'] },
      },
    },
    presentation: { artifact: 'build/other', fingerprint: 'f'.repeat(64) },
    ...(awaits ? { awaits_capture: true } : {}),
  });
  /** Runs the page's code, then `script`, and gives the value of its last statement. */
  const run = (script: string) =>
    runInNewContext(
      `${source.split('function renderTitle(')[0]}\n${renderCaptureSource}
       const renderCapture = createRenderCapture({
         event, theme: () => document.documentElement.dataset.theme, clock });
       ${script}`,
      context,
    );
  return { calls, events, timers, signals, render, run };
}

test('renders of saved models golf-live waits for are drawn by one kept viewer in the page theme', async () => {
  const page = savedModelPage();
  const [first, second] = [page.render(3, true), page.render(4, true)];
  await page.run(
    `enqueue('activity:2:3', undefined, ${JSON.stringify(first.presentation)}, ${JSON.stringify(first)});
     // A second update of the same render draws nothing more.
     enqueue('activity:2:3', undefined, ${JSON.stringify(first.presentation)}, ${JSON.stringify(first)});
     enqueue('activity:2:4', undefined, ${JSON.stringify(second.presentation)}, ${JSON.stringify(second)});
     pending;`,
  );
  const drawing = [
    'fetch ./render-models/2-%.golf-transfer',
    'theme dark',
    'load 4 bytes',
    'second viewer draws pin {"pin":["Face(1v1)"]}',
    'model removed',
  ];
  assert.deepEqual(page.calls, [
    'stage added',
    // The second viewer leaves loading a saved model into the kernel to the renders that need it.
    'viewer made {"kernel":"worker","preloadKernel":false}',
    drawing[0].replace('%', '3'),
    ...drawing.slice(1),
    drawing[0].replace('%', '4'),
    ...drawing.slice(1),
  ]);
  assert.deepEqual(
    named(page.events),
    [3, 4].map((activity) => ({
      action: 'capture',
      thread: 2,
      activity,
      images: ['data:top 200x150', 'data:iso 200x150'],
      headless: false,
    })),
  );
});

test('the page says it draws a render before the work queued ahead of it ends', async () => {
  const page = savedModelPage();
  const saved = page.render(3, true);
  const shown = { id: 4, tool: 'render', arguments: { views: ['iso'] }, awaits_capture: true };
  await page.run(
    `// A large model or earlier renders keep the queue busy for longer than golf-live waits.
     pending = new Promise(() => {});
     syncGeometryButtons = () => {};
     enqueue('activity:2:3', undefined, ${JSON.stringify(saved.presentation)}, ${JSON.stringify(saved)});
     enqueue('activity:2:4', 1, {}, ${JSON.stringify(shown)});`,
  );
  assert.deepEqual(
    page.events.map(({ page: _, ...event }) => event),
    [3, 4].map((activity) => ({ action: 'drawing', thread: 2, activity })),
  );
  assert.deepEqual(page.calls, []);
});

test('a render of a saved model that golf-live no longer waits for is not drawn', async () => {
  const page = savedModelPage();
  const done = page.render(3, false);
  await page.run(
    `enqueue('activity:2:3', undefined, ${JSON.stringify(done.presentation)}, ${JSON.stringify(done)});
     pending;`,
  );
  assert.deepEqual(page.calls, []);
  assert.deepEqual(page.events, []);
});

test('a headless page draws only the renders golf-live gives to headless pages', async () => {
  const page = savedModelPage();
  const render = page.render(3, true);
  await page.run(
    `const headlessCapture = createRenderCapture({
       event, theme: () => 'light', clock, page: 'golf-own', headless: true });
     // golf-live waits for the user's page first, so the headless page leaves the render.
     if (headlessCapture.next(2, ${JSON.stringify(render)})) throw new Error('drawn too soon');
     headlessCapture.next(2, ${JSON.stringify({ ...render, headless_capture: true })})();`,
  );
  while (!page.events.some((event) => event.action === 'capture'))
    await new Promise((r) => setImmediate(r));
  assert.deepEqual(page.events, [
    { action: 'drawing', page: 'golf-own', thread: 2, activity: 3 },
    {
      action: 'capture',
      page: 'golf-own',
      thread: 2,
      activity: 3,
      images: ['data:top 200x150', 'data:iso 200x150'],
      headless: true,
    },
  ]);
});

test('a saved model the page does not draw in time leaves the kernel before its viewer is released', async () => {
  // The first model loads only after the page's limit; later ones load at once.
  let finish = () => {};
  let loads = 0;
  const page = savedModelPage({
    load: () =>
      loads++
        ? undefined
        : new Promise<LoadedModel>((resolve) => {
            finish = () =>
              resolve({
                async remove() {
                  page.calls.push('late model removed');
                },
              });
          }),
  });
  const [late, next] = [page.render(3, true), page.render(4, true)];
  const live = await page.run(
    `enqueue('activity:2:3', undefined, ${JSON.stringify(late.presentation)}, ${JSON.stringify(late)});
     ({ pending: () => pending,
        next: () => enqueue('activity:2:4', undefined, ${JSON.stringify(next.presentation)}, ${JSON.stringify(next)}) });`,
  );
  while (!page.calls.includes('load 4 bytes')) await new Promise((r) => setImmediate(r));
  // golf-live waits 25 seconds from the render's end, so the page gives up first with its reason.
  assert.deepEqual(
    page.timers.map((timer) => timer.ms),
    [20000],
  );
  page.timers[0].run();
  await live.pending();
  assert.deepEqual(named(page.events), [
    {
      action: 'capture',
      thread: 2,
      activity: 3,
      error: 'the page did not draw the saved model within 20 seconds',
    },
  ]);
  assert.ok(!page.calls.includes('viewer disposed'), 'the drawing still uses its viewer');
  // The next render draws with a viewer of its own.
  live.next();
  await live.pending();
  assert.equal(page.calls.filter((call) => call.startsWith('viewer made')).length, 2);
  assert.equal(page.events.at(-1).images.length, 2);
  // The late model leaves the kernel, then its viewer is released.
  const before = page.calls.length;
  finish();
  while (!page.calls.includes('stage removed')) await new Promise((r) => setImmediate(r));
  assert.deepEqual(page.calls.slice(before), [
    'late model removed',
    'viewer disposed',
    'stage removed',
  ]);
  assert.deepEqual(
    page.signals.map((signal) => signal.aborted),
    [true, false],
  );
});

test('the page draws renders golf-live waits for in closed threads and old versions', async () => {
  const page = savedModelPage();
  const render = page.render(3, true);
  const start = source.indexOf('function applyState()');
  const end = source.indexOf('async function renderSimulation(', start);
  assert.ok(start > 0 && end > start);
  await page.run(
    `const siteStatusText = '', artifactStatusText = '';
     function latest() {} function renderThreads() {} function duration() {}
     async function renderSimulation() {}
     ${source.slice(start, end)}
     // The user looks at an older version, and the render's thread is closed.
     versionList = { following: false, render() {} };
     state = { events: [], agent: {}, threads: [{ id: 2, closed: true, activity: [${JSON.stringify({ ...render, finished: 1 })}] }] };
     applyState();
     pending;`,
  );
  assert.deepEqual(named(page.events), [
    {
      action: 'capture',
      thread: 2,
      activity: 3,
      images: ['data:top 200x150', 'data:iso 200x150'],
      headless: false,
    },
  ]);
  assert.ok(!page.calls.includes('page camera moved'));
});
